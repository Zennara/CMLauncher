use crate::{Game, LaunchSettings};
use anyhow::{bail, ensure, Context, Result};
use fs2::FileExt;
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    path::{Component, Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Metadata {
    #[serde(default, deserialize_with = "nullable_string")]
    pub version: String,
    #[serde(default, deserialize_with = "nullable_string")]
    pub manifest: String,
    #[serde(default)]
    pub timestamp: Option<String>,
    #[serde(default)]
    pub icon: Option<String>,
    /// Preserve fields written by newer or older launcher versions.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

fn nullable_string<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<String, D::Error> {
    Ok(Option::<String>::deserialize(deserializer)?.unwrap_or_default())
}

#[derive(Debug, Clone)]
pub struct Installation {
    pub game: Game,
    pub name: String,
    pub root: PathBuf,
    pub metadata: Metadata,
}

#[derive(Debug, Clone)]
pub struct ArchivedInstallation {
    pub game: Game,
    pub name: String,
    pub root: PathBuf,
    pub metadata: Metadata,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ArchiveRecord {
    protocol: u32,
    game: Game,
    name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ReplacementJournal {
    protocol: u32,
    game: Game,
    name: String,
    transaction: String,
    staging: String,
    backup: String,
    original_metadata: Option<serde_json::Value>,
    committed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct TransactionOwner {
    protocol: u32,
    game: Game,
    name: String,
    transaction: String,
}
impl Installation {
    pub fn game_path(&self) -> PathBuf {
        self.root.join("Game")
    }
    pub fn data_path(&self) -> PathBuf {
        self.root.join("Data")
    }
}

#[derive(Clone)]
pub struct LauncherStore {
    root: PathBuf,
    progress: Option<Arc<dyn Fn(StoreProgress) + Send + Sync>>,
}

#[derive(Debug, Clone)]
pub struct StoreProgress {
    pub phase: &'static str,
    pub completed: u64,
    pub total: u64,
    pub item: String,
}

impl std::fmt::Debug for LauncherStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LauncherStore")
            .field("root", &self.root)
            .finish_non_exhaustive()
    }
}

struct FileProgress<'a> {
    callback: &'a Option<Arc<dyn Fn(StoreProgress) + Send + Sync>>,
    phase: &'static str,
    total: u64,
    completed: u64,
    last_emit: Instant,
}
impl<'a> FileProgress<'a> {
    fn new(store: &'a LauncherStore, root: &Path, phase: &'static str) -> Result<Self> {
        let mut entries = Vec::new();
        enumerate_entries(root, &mut entries)?;
        let result = Self {
            callback: &store.progress,
            phase,
            total: entries.len() as u64,
            completed: 0,
            last_emit: Instant::now(),
        };
        result.emit("");
        Ok(result)
    }
    fn emit(&self, item: &str) {
        if let Some(callback) = self.callback {
            callback(StoreProgress {
                phase: self.phase,
                completed: self.completed,
                total: self.total,
                item: item.to_owned(),
            });
        }
    }
    fn advance(&mut self, path: &Path) {
        self.completed += 1;
        if self.completed == self.total || self.last_emit.elapsed() >= Duration::from_millis(50) {
            self.emit(&path.file_name().unwrap_or_default().to_string_lossy());
            self.last_emit = Instant::now();
        }
    }
}

// Enumerate children in post-order without following symlinks. Callers validate
// their permitted link policy before using this list for any mutation.
fn enumerate_entries(root: &Path, entries: &mut Vec<PathBuf>) -> Result<()> {
    ensure_no_links(root)?;
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            enumerate_entries(&entry.path(), entries)?;
        }
        entries.push(entry.path());
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadStage {
    pub game: Game,
    pub manifest: String,
    pub destination: PathBuf,
    owner: PathBuf,
}

pub fn default_data_root() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".castleminer")
}

/// Names remain portable across Windows and Linux, even when created on Linux.
pub fn validate_name(name: &str) -> Result<()> {
    ensure!(
        !name.is_empty() && name.len() <= 120,
        "Use a name between 1 and 120 bytes"
    );
    ensure!(
        name.trim() == name && !name.ends_with('.'),
        "Names cannot start or end with spaces or end with a period"
    );
    ensure!(
        !name.starts_with('.')
            && !name
                .chars()
                .any(|c| c.is_control() || "<>:\"/\\|?*".contains(c)),
        "Name contains a reserved character"
    );
    let base = name.split('.').next().unwrap_or("").to_ascii_uppercase();
    ensure!(
        ![
            "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7",
            "COM8", "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9"
        ]
        .contains(&base.as_str()),
        "Name is reserved on Windows"
    );
    Ok(())
}

pub fn validate_manifest(manifest: &str) -> Result<u64> {
    ensure!(
        !manifest.is_empty() && manifest.bytes().all(|b| b.is_ascii_digit()),
        "Manifest must be an unsigned decimal Steam manifest ID"
    );
    let value: u64 = manifest
        .parse()
        .context("Manifest ID is outside the 64-bit range")?;
    ensure!(value != 0, "Manifest ID must be nonzero");
    Ok(value)
}

impl LauncherStore {
    /// Construction leaves storage untouched. Discovery recovers only recorded,
    /// interrupted replacement transactions; healthy libraries remain read-only.
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            progress: None,
        }
    }

    pub fn with_progress(
        mut self,
        callback: impl Fn(StoreProgress) + Send + Sync + 'static,
    ) -> Self {
        self.progress = Some(Arc::new(callback));
        self
    }
    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn game_root(&self, game: Game) -> PathBuf {
        self.root.join(game.folder())
    }
    pub fn installations_path(&self, game: Game) -> PathBuf {
        self.game_root(game).join("installations")
    }
    pub fn versions_path(&self, game: Game) -> PathBuf {
        self.game_root(game).join("versions")
    }
    pub fn archived_path(&self, game: Game) -> PathBuf {
        self.game_root(game).join("archived")
    }
    pub fn settings_path(&self) -> PathBuf {
        self.root.join("native-launcher-settings.json")
    }

    pub fn load_settings(&self) -> Result<LaunchSettings> {
        let path = self.settings_path();
        ensure_no_links(&path)?;
        if !path.exists() {
            return Ok(LaunchSettings::default());
        }
        Ok(serde_json::from_slice(&fs::read(path)?)?)
    }
    pub fn save_settings(&self, settings: &LaunchSettings) -> Result<()> {
        let _lock = self.lock()?;
        atomic_json(&self.settings_path(), settings)
    }

    pub fn list_installations(&self, game: Game) -> Result<Vec<Installation>> {
        let path = self.installations_path(game);
        ensure_no_links(&path)?;
        if !path.exists() {
            return Ok(vec![]);
        }
        let mut installations = vec![];
        for entry in fs::read_dir(&path)? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            ensure_no_links(&entry.path())?;
            if !entry.file_type()?.is_dir() {
                continue;
            }
            let journal = entry.path().join(".native-replacement.json");
            ensure_no_links(&journal)?;
            if journal.exists() {
                self.recover_replacement(&Installation {
                    game,
                    name: name.clone(),
                    root: entry.path(),
                    metadata: Metadata::default(),
                })?;
            }
            let info = entry.path().join("installation-info.json");
            ensure_no_links(&info)?;
            let metadata = if info.exists() {
                serde_json::from_slice(&fs::read(&info)?)
                    .with_context(|| format!("Invalid metadata in {}", info.display()))?
            } else {
                Metadata::default()
            };
            installations.push(Installation {
                game,
                name,
                root: entry.path(),
                metadata,
            });
        }
        installations.sort_by_key(|i| i.name.to_lowercase());
        Ok(installations)
    }

    pub fn list_versions(&self, game: Game) -> Result<Vec<String>> {
        let path = self.versions_path(game);
        ensure_no_links(&path)?;
        if !path.exists() {
            return Ok(vec![]);
        }
        let mut versions = vec![];
        for entry in fs::read_dir(path)? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            ensure_no_links(&entry.path())?;
            if entry.file_type()?.is_dir() && entry.path().join(game.executable()).is_file() {
                versions.push(name);
            }
        }
        versions.sort();
        Ok(versions)
    }

    pub fn import_installation(
        &self,
        game: Game,
        name: &str,
        source_game_dir: &Path,
        metadata: Metadata,
    ) -> Result<Installation> {
        let _lock = self.lock()?;
        self.import_inner(game, name, source_game_dir, metadata)
    }

    fn import_inner(
        &self,
        game: Game,
        name: &str,
        source_game_dir: &Path,
        metadata: Metadata,
    ) -> Result<Installation> {
        validate_name(name)?;
        validate_game_tree(source_game_dir, game)?;
        let parent = self.installations_path(game);
        create_safe_dir(&parent)?;
        let destination = self.available_name(&parent, name)?;
        let stage = unique_directory(&parent, "new")?;
        copy_tree(
            source_game_dir,
            &stage.join("Game"),
            &mut FileProgress::new(self, source_game_dir, "Copying game files")?,
        )
        .with_context(|| {
            format!(
                "Import failed; partial files retained at {}",
                stage.display()
            )
        })?;
        fs::create_dir(stage.join("Data"))?;
        atomic_json(&stage.join("installation-info.json"), &metadata)?;
        fs::rename(&stage, &destination).with_context(|| {
            format!(
                "Could not finalize installation; staged files retained at {}",
                stage.display()
            )
        })?;
        Ok(Installation {
            game,
            name: name.to_owned(),
            root: destination,
            metadata,
        })
    }

    pub fn create_from_version(
        &self,
        game: Game,
        name: &str,
        manifest: &str,
        metadata: Metadata,
    ) -> Result<Installation> {
        validate_name(manifest)?;
        let mut metadata = metadata;
        metadata.manifest = manifest.to_owned();
        self.import_installation(
            game,
            name,
            &self.versions_path(game).join(manifest),
            metadata,
        )
    }

    pub fn clone_installation(
        &self,
        installation: &Installation,
        name: &str,
    ) -> Result<Installation> {
        let _lock = self.lock()?;
        self.check_installation(installation)?;
        self.recover_replacement_inner(installation)?;
        validate_name(name)?;
        validate_game_tree(&installation.game_path(), installation.game)?;
        let parent = self.installations_path(installation.game);
        let destination = self.available_name(&parent, name)?;
        let stage = unique_directory(&parent, "clone")?;
        validate_installation_move(&installation.root)?;
        copy_installation_contents(
            &installation.root,
            &stage,
            &mut FileProgress::new(self, &installation.root, "Copying installation")?,
        )?;
        let info = installation.root.join("installation-info.json");
        ensure_no_links(&info)?;
        let mut metadata: Metadata = if info.exists() {
            serde_json::from_slice(&fs::read(info)?)?
        } else {
            Metadata::default()
        };
        metadata.timestamp = None;
        atomic_json(&stage.join("installation-info.json"), &metadata)?;
        fs::rename(stage, &destination)?;
        Ok(Installation {
            game: installation.game,
            name: name.to_owned(),
            root: destination,
            metadata,
        })
    }

    /// Permanently removes this installation, including saves, mods and backups.
    pub fn delete_installation(&self, installation: &Installation) -> Result<()> {
        let _lock = self.lock()?;
        self.check_installation(installation)?;
        self.recover_replacement_inner(installation)?;
        // Reject junctions and linked roots before deleting any files. Unix links
        // inside Data are normal Proton prefix entries and are unlinked only.
        validate_installation_move(&installation.root)?;
        let mut entries = Vec::new();
        enumerate_entries(&installation.root, &mut entries)?;
        let mut progress = FileProgress::new(self, &installation.root, "Deleting installation")?;
        for path in entries {
            // Recheck ancestors at the point of use; never recurse through a
            // directory replaced by a link after validation.
            ensure_no_links(path.parent().context("Missing parent")?)?;
            let kind = fs::symlink_metadata(&path)?.file_type();
            #[cfg(windows)]
            ensure_no_links(&path)?;
            if kind.is_dir() {
                fs::remove_dir(&path)?;
            } else {
                fs::remove_file(&path)?;
            }
            progress.advance(&path);
        }
        ensure_no_links(&installation.root)?;
        fs::remove_dir(&installation.root).context("Could not delete installation")
    }

    /// Moves the entire installation, including saves, mods and backups. Nothing is deleted.
    pub fn archive_installation(&self, installation: &Installation) -> Result<PathBuf> {
        let _lock = self.lock()?;
        self.check_installation(installation)?;
        self.recover_replacement_inner(installation)?;
        validate_installation_move(&installation.root)?;
        let parent = self.archived_path(installation.game);
        create_safe_dir(&parent)?;
        let container = unique_directory(&parent, "archive")?;
        let record = ArchiveRecord {
            protocol: 1,
            game: installation.game,
            name: installation.name.clone(),
        };
        atomic_json(&container.join("archive.json"), &record)?;
        let destination = container.join("installation");
        fs::rename(&installation.root, &destination)?;
        Ok(destination)
    }

    pub fn list_archived(&self, game: Game) -> Result<Vec<ArchivedInstallation>> {
        let parent = self.archived_path(game);
        ensure_no_links(&parent)?;
        if !parent.exists() {
            return Ok(vec![]);
        }
        let mut archived = vec![];
        for entry in fs::read_dir(parent)? {
            let entry = entry?;
            ensure_no_links(&entry.path())?;
            if !entry.file_type()?.is_dir() {
                continue;
            }
            let installation = entry.path().join("installation");
            ensure_no_links(&installation)?;
            if !installation.is_dir() {
                continue;
            }
            let record_path = entry.path().join("archive.json");
            ensure_no_links(&record_path)?;
            if !record_path.is_file() {
                continue;
            }
            let record: ArchiveRecord = serde_json::from_slice(&fs::read(record_path)?)?;
            ensure!(
                record.protocol == 1 && record.game == game,
                "Archive metadata does not match its game"
            );
            validate_name(&record.name)?;
            let info = installation.join("installation-info.json");
            ensure_no_links(&info)?;
            let metadata = if info.exists() {
                serde_json::from_slice(&fs::read(info)?)?
            } else {
                Metadata::default()
            };
            archived.push(ArchivedInstallation {
                game,
                name: record.name,
                root: installation,
                metadata,
            });
        }
        archived.sort_by_key(|i| i.name.to_lowercase());
        Ok(archived)
    }

    pub fn restore_archived(
        &self,
        game: Game,
        archive_path: &Path,
        name: &str,
    ) -> Result<Installation> {
        let _lock = self.lock()?;
        validate_name(name)?;
        let container = archive_path.parent().context("Archive has no container")?;
        ensure!(
            archive_path.file_name() == Some(std::ffi::OsStr::new("installation"))
                && container.parent() == Some(self.archived_path(game).as_path()),
            "Archive is outside this store"
        );
        ensure_no_links(archive_path)?;
        let record_path = container.join("archive.json");
        ensure_no_links(&record_path)?;
        let record: ArchiveRecord = serde_json::from_slice(&fs::read(record_path)?)?;
        ensure!(
            record.protocol == 1 && record.game == game,
            "Archive metadata does not match its game"
        );
        validate_installation_move(archive_path)?;
        let info = archive_path.join("installation-info.json");
        ensure_no_links(&info)?;
        let metadata = if info.exists() {
            serde_json::from_slice(&fs::read(info)?)?
        } else {
            Metadata::default()
        };
        let parent = self.installations_path(game);
        create_safe_dir(&parent)?;
        let destination = self.available_name(&parent, name)?;
        fs::rename(archive_path, &destination)?;
        Ok(Installation {
            game,
            name: name.to_owned(),
            root: destination,
            metadata,
        })
    }

    pub fn rename_installation(
        &self,
        installation: &Installation,
        name: &str,
    ) -> Result<Installation> {
        let _lock = self.lock()?;
        self.check_installation(installation)?;
        self.recover_replacement_inner(installation)?;
        validate_name(name)?;
        if name == installation.name {
            return Ok(installation.clone());
        }
        let destination = self.available_name(&self.installations_path(installation.game), name)?;
        fs::rename(&installation.root, &destination)?;
        Ok(Installation {
            name: name.to_owned(),
            root: destination,
            ..installation.clone()
        })
    }

    /// Update only the play time. The installation snapshot can predate an
    /// edit made by another launcher while the game process was starting.
    pub fn record_last_played(&self, installation: &Installation, timestamp: &str) -> Result<()> {
        let _lock = self.lock()?;
        self.check_installation(installation)?;
        // Never move a running game's directory to recover a pending replacement.
        Self::require_complete_installation(installation)?;
        let info = installation.root.join("installation-info.json");
        ensure_no_links(&info)?;
        let mut fields: serde_json::Map<String, serde_json::Value> = if info.try_exists()? {
            serde_json::from_slice(&fs::read(&info)?)?
        } else {
            serde_json::Map::new()
        };
        fields.insert("timestamp".into(), timestamp.into());
        atomic_json(&info, &fields)
    }

    pub fn update_metadata(
        &self,
        installation: &Installation,
        metadata: Metadata,
    ) -> Result<Installation> {
        let _lock = self.lock()?;
        self.check_installation(installation)?;
        self.recover_replacement_inner(installation)?;
        atomic_json(&installation.root.join("installation-info.json"), &metadata)?;
        Ok(Installation {
            metadata,
            ..installation.clone()
        })
    }

    /// Replaces only Game. The old game and mods remain in the returned backup directory.
    /// Data is never copied or renamed, so saves stay at the same path.
    pub fn replace_from_version(
        &self,
        installation: &Installation,
        manifest: &str,
        mut metadata: Metadata,
    ) -> Result<PathBuf> {
        let _lock = self.lock()?;
        self.check_installation(installation)?;
        self.recover_replacement_inner(installation)?;
        validate_name(manifest)?;
        let source = self.versions_path(installation.game).join(manifest);
        validate_game_tree(&source, installation.game)?;
        ensure_no_links(&installation.game_path())?;
        let staging = unique_directory(&installation.root, "replacement")?;
        copy_tree(
            &source,
            &staging.join("Game"),
            &mut FileProgress::new(self, &source, "Copying replacement files")?,
        )?;
        metadata.manifest = manifest.to_owned();
        atomic_json(&staging.join("installation-info.json"), &metadata)?;
        let backup = unique_directory(&installation.root, "backup")?;
        let info = installation.root.join("installation-info.json");
        ensure_no_links(&info)?;
        if info.exists() {
            fs::copy(&info, backup.join("installation-info.json"))?;
        }
        let transaction = staging.file_name().unwrap().to_string_lossy().into_owned();
        let owner = TransactionOwner {
            protocol: 1,
            game: installation.game,
            name: installation.name.clone(),
            transaction: transaction.clone(),
        };
        atomic_json(&staging.join(".native-transaction.json"), &owner)?;
        atomic_json(&backup.join(".native-transaction.json"), &owner)?;
        let mut journal = ReplacementJournal {
            protocol: 1,
            game: installation.game,
            name: installation.name.clone(),
            transaction,
            staging: staging.file_name().unwrap().to_string_lossy().into_owned(),
            backup: backup.file_name().unwrap().to_string_lossy().into_owned(),
            original_metadata: if info.exists() {
                Some(serde_json::from_slice(&fs::read(&info)?)?)
            } else {
                None
            },
            committed: false,
        };
        let journal_path = installation.root.join(".native-replacement.json");
        atomic_json(&journal_path, &journal)?;
        let game_path = installation.game_path();
        let replaced = (|| -> Result<()> {
            rename_durable(&game_path, &backup.join("Game"))?;
            rename_durable(&staging.join("Game"), &game_path)?;
            atomic_json(&info, &metadata)?;
            journal.committed = true;
            atomic_json(&journal_path, &journal)?;
            Ok(())
        })();
        if let Err(error) = replaced {
            self.recover_replacement_inner(installation).context("Replacement failed and automatic recovery could not finish; retain the journal and backup")?;
            return Err(error);
        }
        fs::remove_file(&journal_path)?;
        sync_directory(&installation.root)?;
        Ok(backup)
    }

    /// Replays only an explicitly recorded launcher transaction. Unknown backup folders
    /// are never inferred to be recovery candidates. Interrupted changes roll back;
    /// a committed journal keeps the new game and only clears the journal.
    pub fn recover_replacement(&self, installation: &Installation) -> Result<bool> {
        let _lock = self.lock()?;
        self.check_installation(installation)?;
        self.recover_replacement_inner(installation)
    }

    fn recover_replacement_inner(&self, installation: &Installation) -> Result<bool> {
        let journal_path = installation.root.join(".native-replacement.json");
        ensure_no_links(&journal_path)?;
        if !journal_path.exists() {
            return Ok(false);
        }
        let journal: ReplacementJournal = serde_json::from_slice(&fs::read(&journal_path)?)?;
        ensure!(
            journal.protocol == 1
                && journal.game == installation.game
                && journal.name == installation.name,
            "Replacement journal belongs to another installation"
        );
        for (name, prefix) in [
            (&journal.staging, ".replacement-"),
            (&journal.backup, ".backup-"),
        ] {
            ensure!(
                name.starts_with(prefix)
                    && Path::new(name).components().count() == 1
                    && !name.contains(['/', '\\']),
                "Replacement journal contains an unsafe directory"
            );
        }
        ensure!(
            !journal.transaction.is_empty() && journal.transaction == journal.staging,
            "Replacement transaction identity is invalid"
        );
        let staging = installation.root.join(&journal.staging);
        let backup = installation.root.join(&journal.backup);
        let expected = TransactionOwner {
            protocol: 1,
            game: installation.game,
            name: installation.name.clone(),
            transaction: journal.transaction.clone(),
        };
        for directory in [&staging, &backup] {
            let marker = directory.join(".native-transaction.json");
            ensure_no_links(&marker)?;
            let actual: TransactionOwner = serde_json::from_slice(
                &fs::read(&marker).context("Replacement transaction owner marker is missing")?,
            )?;
            ensure!(
                actual == expected,
                "Replacement directory is not owned by this transaction"
            );
        }
        let game = installation.game_path();
        let staged_game = staging.join("Game");
        let old_game = backup.join("Game");
        for path in [&game, &staged_game, &old_game] {
            ensure_no_links(path)?;
        }
        if journal.committed {
            validate_game_tree(&game, installation.game)?;
        } else {
            if old_game.exists() {
                if game.exists() {
                    ensure!(
                        !staged_game.exists(),
                        "Recovery found both active and staged games; no files were overwritten"
                    );
                    rename_durable(&game, &staged_game)?;
                }
                rename_durable(&old_game, &game)?;
            } else {
                ensure!(
                    game.exists() && staged_game.exists(),
                    "Recovery cannot identify the original game; no files were overwritten"
                );
            }
            let info = installation.root.join("installation-info.json");
            ensure_no_links(&info)?;
            if let Some(original) = &journal.original_metadata {
                atomic_json(&info, original)?;
            } else if info.exists() {
                fs::remove_file(&info)?;
            }
        }
        fs::remove_file(&journal_path)?;
        sync_directory(&installation.root)?;
        Ok(true)
    }

    pub fn prepare_download(&self, game: Game, manifest: &str) -> Result<DownloadStage> {
        validate_manifest(manifest)?;
        let _lock = self.lock()?;
        let parent = self.game_root(game).join(".downloads");
        create_safe_dir(&parent)?;
        let owner = unique_directory(&parent, "download")?;
        let destination = owner.join("content");
        fs::create_dir(&destination)?;
        let stage = DownloadStage {
            game,
            manifest: manifest.to_owned(),
            destination,
            owner,
        };
        atomic_json(&stage.owner.join("stage.json"), &stage)?;
        Ok(stage)
    }

    pub fn finish_download(&self, stage: &DownloadStage) -> Result<PathBuf> {
        let _lock = self.lock()?;
        validate_manifest(&stage.manifest)?;
        let parent = self.game_root(stage.game).join(".downloads");
        ensure!(
            stage.owner.parent() == Some(parent.as_path())
                && stage.destination == stage.owner.join("content"),
            "Download stage is outside this store"
        );
        ensure_no_links(&stage.owner)?;
        let recorded: DownloadStage = {
            let marker = stage.owner.join("stage.json");
            ensure_no_links(&marker)?;
            serde_json::from_slice(&fs::read(marker)?)?
        };
        ensure!(
            recorded.destination == stage.destination
                && recorded.owner == stage.owner
                && recorded.game == stage.game
                && recorded.manifest == stage.manifest,
            "Download stage metadata mismatch"
        );
        let marker_path = stage.destination.join(".cm-launcher-download.json");
        ensure_no_links(&marker_path)?;
        let marker: serde_json::Value = serde_json::from_slice(
            &fs::read(&marker_path).context("Download has no completion marker")?,
        )?;
        ensure!(
            marker["protocol"].as_u64() == Some(1)
                && marker["app_id"].as_u64() == Some(stage.game.app_id() as u64)
                && marker["depot_id"].as_u64() == Some(stage.game.depot_id() as u64)
                && marker["manifest_id"].as_str() == Some(stage.manifest.as_str())
                && marker["complete"].as_bool() == Some(true),
            "Download is incomplete or belongs to another build"
        );
        let parts = stage.destination.join(".cm-launcher-parts");
        ensure_no_links(&parts)?;
        if parts.exists() {
            ensure!(
                fs::read_dir(&parts)?.next().is_none(),
                "Download still contains unfinished files"
            );
        }
        validate_game_tree(&stage.destination, stage.game)?;
        let versions = self.versions_path(stage.game);
        create_safe_dir(&versions)?;
        let destination = self.available_name(&versions, &stage.manifest)?;
        fs::rename(&stage.destination, &destination)?;
        Ok(destination)
    }

    fn available_name(&self, parent: &Path, name: &str) -> Result<PathBuf> {
        let destination = parent.join(name);
        ensure_no_links(&destination)?;
        for entry in fs::read_dir(parent)? {
            ensure!(
                !entry?
                    .file_name()
                    .to_string_lossy()
                    .eq_ignore_ascii_case(name),
                "An installation or version named {name} already exists"
            );
        }
        Ok(destination)
    }

    pub fn check_installation(&self, installation: &Installation) -> Result<()> {
        validate_name(&installation.name)?;
        ensure!(
            installation.root
                == self
                    .installations_path(installation.game)
                    .join(&installation.name),
            "Installation is outside this store"
        );
        ensure_no_links(&installation.root)?;
        ensure!(installation.root.is_dir(), "Installation no longer exists");
        Ok(())
    }

    fn require_complete_installation(installation: &Installation) -> Result<()> {
        let journal = installation.root.join(".native-replacement.json");
        ensure_no_links(&journal)?;
        ensure!(!journal.try_exists()?, "Refresh the library to finish a pending version change");
        Ok(())
    }

    pub fn verify_installation(&self, installation: &Installation) -> Result<()> {
        self.check_installation(installation)?;
        Self::require_complete_installation(installation)?;
        validate_game_tree(&installation.game_path(), installation.game)?;
        ensure_no_links(&installation.data_path())
    }

    fn lock(&self) -> Result<File> {
        create_safe_dir(&self.root)?;
        let path = self.root.join(".native-launcher.lock");
        ensure_no_links(&path)?;
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)?;
        lock.try_lock_exclusive()
            .context("Another launcher operation is changing this library")?;
        Ok(lock)
    }
}

pub fn atomic_json(path: &Path, value: &impl Serialize) -> Result<()> {
    ensure_no_links(path)?;
    let parent = path.parent().context("File has no parent directory")?;
    create_safe_dir(parent)?;
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    serde_json::to_writer_pretty(&mut temp, value)?;
    temp.write_all(b"\n")?;
    temp.as_file().sync_all()?;
    temp.persist(path).map_err(|e| e.error)?;
    sync_directory(parent)?;
    Ok(())
}

fn sync_directory(path: &Path) -> Result<()> {
    #[cfg(unix)]
    File::open(path)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

fn rename_durable(source: &Path, destination: &Path) -> Result<()> {
    fs::rename(source, destination)?;
    if let Some(parent) = source.parent() {
        sync_directory(parent)?;
    }
    if destination.parent() != source.parent() {
        if let Some(parent) = destination.parent() {
            sync_directory(parent)?;
        }
    }
    Ok(())
}

fn unique_directory(parent: &Path, prefix: &str) -> Result<PathBuf> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    for _ in 0..100 {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos();
        let path = parent.join(format!(
            ".{prefix}-{}-{nanos}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        match fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
    }
    bail!("Could not allocate a unique staging directory")
}

pub fn create_safe_dir(path: &Path) -> Result<()> {
    ensure_no_links(path)?;
    fs::create_dir_all(path)?;
    ensure_no_links(path)
}

/// Reject all symlinks and Windows junction/reparse points, including ancestors.
pub fn ensure_no_links(path: &Path) -> Result<()> {
    let mut current = PathBuf::new();
    for component in path.components() {
        ensure!(
            !matches!(component, Component::ParentDir),
            "Parent traversal is not allowed: {}",
            path.display()
        );
        current.push(component.as_os_str());
        if !matches!(component, Component::Normal(_)) {
            continue;
        }
        match fs::symlink_metadata(&current) {
            Ok(metadata) => {
                ensure!(
                    !metadata.file_type().is_symlink(),
                    "Symbolic link is not allowed: {}",
                    current.display()
                );
                #[cfg(windows)]
                {
                    use std::os::windows::fs::MetadataExt;
                    ensure!(
                        metadata.file_attributes() & 0x400 == 0,
                        "Reparse point is not allowed: {}",
                        current.display()
                    );
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

pub fn validate_game_tree(path: &Path, game: Game) -> Result<()> {
    ensure_no_links(path)?;
    ensure!(
        path.is_dir(),
        "Game directory does not exist: {}",
        path.display()
    );
    ensure_no_links(&path.join(game.executable()))?;
    ensure!(
        path.join(game.executable()).is_file(),
        "{} is missing",
        game.executable()
    );
    ensure_plain_tree(path)
}

/// Check a candidate folder before reusing files, even if the game is incomplete.
pub fn ensure_plain_tree(path: &Path) -> Result<()> {
    ensure_no_links(path)?;
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        ensure_no_links(&entry.path())?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            ensure_plain_tree(&entry.path())?;
        } else {
            ensure!(
                kind.is_file(),
                "Special file is not allowed: {}",
                entry.path().display()
            );
        }
    }
    Ok(())
}

fn copy_tree(source: &Path, destination: &Path, progress: &mut FileProgress<'_>) -> Result<()> {
    ensure_no_links(source)?;
    ensure_no_links(destination)?;
    let source_absolute = fs::canonicalize(source)?;
    let destination_parent =
        fs::canonicalize(destination.parent().context("Missing destination parent")?)?;
    ensure!(
        !destination_parent.starts_with(&source_absolute),
        "Cannot copy a directory into itself"
    );
    fs::create_dir(destination)?;
    copy_contents_mode(source, destination, false, progress)
}

fn copy_installation_contents(
    source: &Path,
    destination: &Path,
    progress: &mut FileProgress<'_>,
) -> Result<()> {
    ensure_no_links(source)?;
    ensure_no_links(destination)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        // Only descendants of Data may contain Unix prefix symlinks. The Data
        // directory itself must be a real child of the owned installation.
        ensure_no_links(&entry.path())?;
        let target = destination.join(entry.file_name());
        copy_entry(
            &entry,
            &target,
            cfg!(unix) && entry.file_name() == "Data",
            progress,
        )?;
    }
    Ok(())
}

fn copy_contents_mode(
    source: &Path,
    destination: &Path,
    preserve_links: bool,
    progress: &mut FileProgress<'_>,
) -> Result<()> {
    ensure_no_links(source)?;
    ensure_no_links(destination)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        copy_entry(
            &entry,
            &destination.join(entry.file_name()),
            preserve_links,
            progress,
        )?;
    }
    Ok(())
}

fn copy_entry(
    entry: &fs::DirEntry,
    target: &Path,
    preserve_links: bool,
    progress: &mut FileProgress<'_>,
) -> Result<()> {
    let kind = entry.file_type()?;
    #[cfg(unix)]
    if preserve_links && kind.is_symlink() {
        // Copy the link text only. Never stat, open or enumerate its target.
        std::os::unix::fs::symlink(fs::read_link(entry.path())?, target)?;
        progress.advance(&entry.path());
        return Ok(());
    }
    ensure_no_links(&entry.path())?;
    if kind.is_dir() {
        fs::create_dir(target)?;
        copy_contents_mode(&entry.path(), target, preserve_links, progress)?;
    } else {
        ensure!(
            kind.is_file(),
            "Special file is not allowed: {}",
            entry.path().display()
        );
        let mut input = File::open(entry.path())?;
        let mut output = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(target)?;
        std::io::copy(&mut input, &mut output)?;
        output.sync_all()?;
    }
    progress.advance(&entry.path());
    Ok(())
}

fn validate_installation_move(root: &Path) -> Result<()> {
    ensure_no_links(root)?;
    ensure!(root.is_dir(), "Installation directory is missing");
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        ensure_no_links(&entry.path())?;
        if entry.file_type()?.is_dir() {
            check_move_tree(&entry.path(), cfg!(unix) && entry.file_name() == "Data")?;
        } else {
            ensure!(
                entry.file_type()?.is_file(),
                "Special file is not allowed in an installation"
            );
        }
    }
    Ok(())
}

fn check_move_tree(path: &Path, preserve_links: bool) -> Result<()> {
    ensure_no_links(path)?;
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        #[cfg(unix)]
        if preserve_links && kind.is_symlink() {
            continue;
        }
        ensure_no_links(&entry.path())?;
        if kind.is_dir() {
            check_move_tree(&entry.path(), preserve_links)?;
        } else {
            ensure!(
                kind.is_file(),
                "Special file is not allowed in an installation"
            );
        }
    }
    Ok(())
}
