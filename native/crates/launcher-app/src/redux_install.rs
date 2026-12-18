//! Transactional installation of the binary-only Redux release and the player's converted content.
mod converter;
mod slots;
pub(crate) use slots::validate_name;
pub use slots::Slot;

use crate::{
    redux_app::{self, NativeApp},
    redux_package::{self, ReleaseTarget, VerifiedPackage},
};
use anyhow::{bail, ensure, Context, Result};
use converter::Converter;
use launcher_core::{
    atomic_json, create_safe_dir, discover_in_steam_root, discover_steam_installations,
    ensure_no_links, Game, LauncherStore,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fmt,
    fs::{self, File},
    path::{Path, PathBuf},
    process::Child,
};
use tempfile::TempDir;

#[derive(Clone, Debug)]
pub struct Progress {
    pub label: String,
    pub fraction: Option<f32>,
}
impl Progress {
    pub fn waiting(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            fraction: None,
        }
    }
    pub fn bytes(label: String, done: u64, total: u64) -> Self {
        if total == 0 {
            return Self::waiting(label);
        }
        Self {
            label: format!(
                "{label} · {:.1} / {:.1} MiB",
                done as f64 / 1048576.,
                total as f64 / 1048576.
            ),
            fraction: Some((done as f64 / total as f64).clamp(0., 1.) as f32),
        }
    }
}
#[derive(Debug, Default, PartialEq, Eq, Clone, Copy)]
pub enum Action {
    #[default]
    Download,
    Install,
    Launch,
}
impl Action {
    pub fn label(self) -> &'static str {
        match self {
            Self::Download => "Download",
            Self::Install => "Install",
            Self::Launch => "Play",
        }
    }
}
#[derive(Default)]
pub struct Status {
    pub action: Action,
    pub version: Option<String>,
}

#[derive(Debug)]
pub struct DownloadAgain;
impl fmt::Display for DownloadAgain {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Download CMZ Redux again to repair its program files")
    }
}
impl std::error::Error for DownloadAgain {}

#[derive(Debug)]
pub struct MissingWindowsAudio;
impl fmt::Display for MissingWindowsAudio {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("CMZ Redux requires Microsoft's DirectX End-User Runtimes (June 2010) for audio. Install the runtime, then select Install again.")
    }
}
impl std::error::Error for MissingWindowsAudio {}

#[cfg(any(windows, test))]
fn has_windows_audio(system: &Path) -> bool {
    ["xactengine3_7.dll", "X3DAudio1_7.dll"]
        .iter()
        .all(|dll| system.join(dll).is_file())
}

fn check_audio_runtime() -> Result<()> {
    #[cfg(windows)]
    {
        let windows =
            std::env::var_os("SystemRoot").context("Windows system directory is unavailable")?;
        if !has_windows_audio(&PathBuf::from(windows).join("System32")) {
            return Err(MissingWindowsAudio.into());
        }
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn windows_audio_requires_both_native_libraries() {
    let dir = tempfile::tempdir().unwrap();
    assert!(!has_windows_audio(dir.path()));
    fs::write(dir.path().join("xactengine3_7.dll"), []).unwrap();
    assert!(!has_windows_audio(dir.path()));
    fs::write(dir.path().join("X3DAudio1_7.dll"), []).unwrap();
    assert!(has_windows_audio(dir.path()));
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Receipt {
    release: String,
    format: u32,
    recipe: String,
    assets: String,
    registered: bool,
    #[serde(default)]
    target: Option<ReleaseTarget>,
    #[serde(default)]
    version_cache: bool,
    #[serde(default)]
    registered_runtime: Option<String>,
    #[serde(default)]
    source_manifest_id: Option<String>,
}
impl Receipt {
    fn ready_for(&self, pkg: &VerifiedPackage) -> bool {
        self.registered
            && self.registered_runtime.as_deref().is_none_or(|directory| {
                pkg.directory.file_name().and_then(|n| n.to_str()) == Some(directory)
            })
    }
}
#[derive(Serialize, Deserialize)]
struct SourceReceipt {
    slot: String,
}

#[derive(Clone)]
pub struct Installer {
    root: PathBuf,
    store: LauncherStore,
    slot: Slot,
}
pub enum InstallOutcome {
    Ready,
    NeedsSteam(DepotRequest),
}
pub struct DepotRequest {
    // A second launcher cannot replace the current source or prepared receipt mid-operation.
    _guard: File,
    package: VerifiedPackage,
    stage: TempDir,
    slot_id: String,
    target: ReleaseTarget,
    pub reason: String,
    pub reuse_sources: Vec<PathBuf>,
}

// Steam manifest paths start at the game root, not at Content. Limit the
// candidates to the same absolute, link-free roots that SteamHelper accepts.
fn remember_depot_source(roots: &mut Vec<PathBuf>, content: &Path) {
    let Some(root) = content.parent() else { return };
    if roots.len() >= 128
        || !root.is_absolute()
        || root.parent().is_none()
        || !content.file_name().is_some_and(|n| n.eq_ignore_ascii_case("Content"))
        || !root.to_str().is_some_and(|s| s.encode_utf16().count() <= 4096)
        || roots.iter().any(|seen| seen == root)
        || launcher_core::ensure_plain_tree(root).is_err()
    {
        return;
    }
    roots.push(root.to_owned());
}

#[test]
fn depot_reuse_only_offers_unique_game_roots() {
    let temp = tempfile::tempdir().unwrap();
    let mut roots = Vec::new();
    remember_depot_source(&mut roots, Path::new("relative/Game/Content"));
    remember_depot_source(&mut roots, &temp.path().join("Data"));
    assert!(roots.is_empty());
    for n in 0..129 {
        let content = temp.path().join(format!("game-{n}")).join("Content");
        fs::create_dir_all(&content).unwrap();
        remember_depot_source(&mut roots, &content);
        remember_depot_source(&mut roots, &content);
    }
    assert_eq!(roots.len(), 128);
    assert_eq!(roots[0], temp.path().join("game-0"));
    assert_eq!(roots.last().unwrap(), &temp.path().join("game-127"));
}

#[test]
fn depot_reuse_ignores_a_link_inside_a_partial_installation() {
    let temp = tempfile::tempdir().unwrap();
    let content = temp.path().join("Game/Content");
    let target = temp.path().join("other");
    fs::create_dir_all(&content).unwrap();
    fs::create_dir(&target).unwrap();
    let link = content.join("Textures");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&target, &link).unwrap();
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let result = std::process::Command::new("cmd.exe")
            .args(["/D", "/C", "mklink", "/J"])
            .arg(link.to_string_lossy().replace('/', "\\"))
            .arg(target.to_string_lossy().replace('/', "\\"))
            .creation_flags(0x08000000)
            .output()
            .unwrap();
        assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    }
    let mut roots = Vec::new();
    remember_depot_source(&mut roots, &content);
    assert!(roots.is_empty());
}

impl DepotRequest {
    pub fn manifest(&self) -> &str {
        &self.package.metadata.source_manifest_id
    }
    pub fn destination(&self) -> &Path {
        self.stage.path()
    }
}

fn slot_name(value: &str, prefix: &str) -> bool {
    value.strip_prefix(prefix).is_some_and(|tail| {
        !tail.is_empty() && tail.len() <= 32 && tail.bytes().all(|b| b.is_ascii_alphanumeric())
    })
}
fn read_record<T: serde::de::DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    ensure_no_links(path)?;
    let meta = match fs::metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    ensure!(
        meta.is_file() && meta.len() <= 64 * 1024,
        "Invalid Redux marker: {}",
        path.display()
    );
    // An interrupted or damaged receipt can be rebuilt from verified files.
    Ok(serde_json::from_slice(&fs::read(path)?).ok())
}

impl Installer {
    pub(crate) fn cache_for(&self, tag: &str) -> PathBuf {
        self.root
            .join("packages")
            .join(format!("{:x}", Sha256::digest(tag.as_bytes())))
    }
    fn installation(&self) -> PathBuf {
        self.root.join("installations").join(&self.slot.id)
    }
    pub fn data(&self) -> PathBuf {
        self.installation().join("Data")
    }
    fn record(&self) -> PathBuf {
        self.installation().join("installation.json")
    }

    fn activation(&self) -> PathBuf {
        self.installation().join("activation.json")
    }
    fn prepared_record(&self, tag: &str) -> PathBuf {
        self.installation()
            .join("prepared")
            .join(format!("{:x}.json", Sha256::digest(tag.as_bytes())))
    }
    fn source_cache(&self, package: &VerifiedPackage) -> PathBuf {
        self.root
            .join("source-cache")
            .join(&package.metadata.source_manifest_id)
    }
    fn lock(&self) -> Result<File> {
        create_safe_dir(&self.root)?;
        let path = self.root.join("installation.lock");
        ensure_no_links(&path)?;
        let lock = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)?;
        fs2::FileExt::try_lock_exclusive(&lock)
            .context("Another CMLauncher is installing CMZ Redux")?;
        self.recover_activation()?;
        Ok(lock)
    }
    fn current_package(&self) -> Result<VerifiedPackage> {
        let package = self
            .installed_package()
            .context(DownloadAgain)?
            .context("Download CMZ Redux first")?;
        redux_package::verify(&package).context(DownloadAgain)?;
        Ok(package)
    }

    fn installed_package(&self) -> Result<Option<VerifiedPackage>> {
        let record = read_record::<Receipt>(&self.record())?;
        if let Some(receipt) = record {
            return self.package_for_receipt(&receipt);
        }
        let tag = read_record::<String>(&self.installation().join("download.json"))?;
        self.package_for_tag(tag.as_deref(), None)
    }

    fn package_for_receipt(&self, receipt: &Receipt) -> Result<Option<VerifiedPackage>> {
        self.package_for_tag(
            receipt.version_cache.then_some(&receipt.release),
            receipt.registered_runtime.as_deref(),
        )
    }

    fn package_for_tag(
        &self,
        tag: Option<&str>,
        runtime: Option<&str>,
    ) -> Result<Option<VerifiedPackage>> {
        if let Some(tag) = tag {
            let package = redux_package::installed_runtime(&self.cache_for(tag), runtime)?;
            ensure!(
                package
                    .as_ref()
                    .is_none_or(|p| p.metadata.release_tag == tag),
                "Redux cache tag mismatch"
            );
            Ok(package)
        } else if self.slot.id == "default" {
            redux_package::installed_runtime(&self.root.join("package"), runtime)
        } else {
            Ok(None)
        }
    }

    pub fn status(&self) -> Result<Status> {
        self.recover_if_needed()?;
        let package = match self.installed_package() {
            Ok(Some(package)) => package,
            Ok(None) | Err(_) => {
                return Ok(Status {
                    action: Action::Download,
                    version: read_record::<Receipt>(&self.record())?.map(|r| r.release),
                });
            }
        };
        let installed = self
            .prepared(&package)?
            .is_some_and(|record| record.ready_for(&package))
            && check_audio_runtime().is_ok();
        Ok(Status {
            action: if installed {
                Action::Launch
            } else {
                Action::Install
            },
            version: Some(package.metadata.release_tag),
        })
    }
    fn prepared(&self, pkg: &VerifiedPackage) -> Result<Option<Receipt>> {
        let Some(r) = read_record::<Receipt>(&self.record())? else {
            return Ok(None);
        };
        if !slot_name(&r.assets, "assets-") {
            return Ok(None);
        }
        if r.release != pkg.metadata.release_tag || r.format != pkg.metadata.asset_format {
            return Ok(None);
        }
        let assets = self.installation().join(&r.assets);
        if !stamp_matches(&assets, r.format, &r.recipe)? {
            return Ok(None);
        }
        Ok(Some(r))
    }

    pub(crate) fn prepared_art_directory(&self) -> Option<PathBuf> {
        self.find_art(|slot| {
            let package = slot.installed_package().ok()??;
            let record = slot.prepared(&package).ok()??;
            Some(slot.installation().join(record.assets))
        })
    }

    pub(crate) fn cached_art_content(&self) -> Option<PathBuf> {
        self.find_art(|slot| slot.source_art())
    }

    fn find_art(&self, find: impl Fn(&Self) -> Option<PathBuf>) -> Option<PathBuf> {
        find(self).or_else(|| {
            self.slot_installers()
                .ok()?
                .filter(|installer| installer.slot.id != self.slot.id)
                .find_map(|installer| find(&installer))
        })
    }

    fn source_art(&self) -> Option<PathBuf> {
        let package = self.installed_package().ok()??;
        let cache = self.source_cache(&package);
        let receipt = read_record::<SourceReceipt>(&cache.join("current.json")).ok()??;
        if !slot_name(&receipt.slot, "depot-") {
            return None;
        }
        let content = cache.join(receipt.slot).join("Content");
        ensure_no_links(&content).ok()?;
        content.is_dir().then_some(content)
    }

    pub fn download(&self, progress: &mut dyn FnMut(Progress)) -> Result<()> {
        let _guard = self.lock()?;
        let target = Self::for_slot(&self.store, &self.slot.id)?.slot.target;
        let receipt = read_record::<Receipt>(&self.record())?;
        let selected = match &receipt {
            Some(record) => redux_package::Selection::pinned(record.release.clone()),
            None => self.resolve(&target, None, progress)?,
        };
        let pkg = self.acquire_tag(selected, progress)?;
        if let Some(mut receipt) = receipt {
            // Repair may have replaced a corrupt package directory, including a legacy
            // default package. Registration must refresh the shortcut's executable path.
            receipt.version_cache = true;
            receipt.registered = false;
            receipt.registered_runtime = None;
            receipt
                .source_manifest_id
                .get_or_insert_with(|| pkg.metadata.source_manifest_id.clone());
            return atomic_json(&self.record(), &receipt);
        }
        atomic_json(
            &self.installation().join("download.json"),
            &pkg.metadata.release_tag,
        )
    }

    fn resolve(
        &self,
        target: &ReleaseTarget,
        installed: Option<&str>,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<redux_package::Selection> {
        if let ReleaseTarget::Pinned(tag) = target {
            return Ok(redux_package::Selection::pinned(tag.clone()));
        }
        progress(Progress::waiting("Checking available CMZ Redux releases"));
        #[cfg(test)]
        if let Some(fixture) = std::env::var_os("CM_REDUX_RELEASE_FIXTURE") {
            let file =
                PathBuf::from(fixture).join(format!("redux-{}.json", redux_package::platform()?));
            let metadata: redux_package::ReleaseMetadata =
                serde_json::from_slice(&fs::read(file)?)?;
            let candidate = redux_package::ReleaseChoice {
                prerelease: metadata.release_tag.contains('-'),
                tag: metadata.release_tag,
            };
            return Ok(redux_package::Selection::pinned(match installed {
                Some(tag) if !candidate.supersedes(tag, tag.contains('-')) => tag.to_owned(),
                _ => candidate.tag,
            }));
        }
        redux_package::resolve(target, installed)
    }

    fn acquire_tag(
        &self,
        selected: redux_package::Selection,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<VerifiedPackage> {
        let tag = selected.tag.as_str();
        let cache = self.cache_for(tag);
        if let Ok(Some(pkg)) = redux_package::installed(&cache) {
            progress(Progress::waiting("Checking cached CMZ Redux files"));
            if selected.matches(&pkg) && redux_package::verify(&pkg).is_ok() {
                return Ok(pkg);
            }
        }
        let report = |p: redux_package::PackageProgress| {
            progress(Progress::bytes(p.phase, p.completed, p.total))
        };
        #[cfg(test)]
        if let Some(fixture) = std::env::var_os("CM_REDUX_RELEASE_FIXTURE") {
            let package = redux_package::acquire_fixture(&cache, Path::new(&fixture), report)?;
            ensure!(
                package.metadata.release_tag == tag,
                "Redux fixture tag mismatch"
            );
            return Ok(package);
        }
        redux_package::acquire_target(&self.root, &cache, selected, report)
    }

    fn steam_sources(&self, custom_steam_root: Option<&Path>) -> Vec<PathBuf> {
        let custom = custom_steam_root
            .and_then(|root| discover_in_steam_root(root).ok())
            .unwrap_or_default();
        custom
            .into_iter()
            .chain(discover_steam_installations())
            .filter(|s| s.game == Game::Cmz)
            .map(|game| game.game_path.join("Content"))
            .collect()
    }

    pub fn install(
        &self,
        steam: Option<&Path>,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<InstallOutcome> {
        self.install_from(self.steam_sources(steam), progress)
    }

    pub fn change_version(
        &self,
        target: ReleaseTarget,
        steam: Option<&Path>,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<InstallOutcome> {
        let guard = self.lock()?;
        let selected = self.resolve(&target, None, progress)?;
        let pkg = match self.installed_package() {
            Ok(Some(pkg)) if selected.matches(&pkg) && redux_package::verify(&pkg).is_ok() => pkg,
            _ => self.acquire_tag(selected, progress)?,
        };
        self.prepare_package(guard, pkg, target, self.steam_sources(steam), progress)
    }

    pub fn prepare_play(
        &self,
        steam: Option<&Path>,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<InstallOutcome> {
        let guard = self.lock()?;
        let target = Self::for_slot(&self.store, &self.slot.id)?.slot.target;
        if matches!(target, ReleaseTarget::Pinned(_)) {
            return Ok(InstallOutcome::Ready);
        }
        let current = self
            .installed_package()?
            .context("Install CMZ Redux before launching it.")?;
        let selected = match self.resolve(&target, Some(&current.metadata.release_tag), progress) {
            Ok(tag) => tag,
            Err(e) if redux_package::lookup_unavailable(&e) => return Ok(InstallOutcome::Ready),
            Err(e) => return Err(e),
        };
        if selected.matches(&current) {
            return Ok(InstallOutcome::Ready);
        }
        let pkg = match self.acquire_tag(selected, progress) {
            Ok(pkg) => pkg,
            Err(e) if redux_package::lookup_unavailable(&e) => return Ok(InstallOutcome::Ready),
            Err(e) => return Err(e),
        };
        self.prepare_package(guard, pkg, target, self.steam_sources(steam), progress)
    }

    pub(crate) fn install_from(
        &self,
        candidates: Vec<PathBuf>,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<InstallOutcome> {
        let guard = self.lock()?;
        progress(Progress::waiting("Verifying CMZ Redux program files"));
        let pkg = self.current_package()?;
        let target = Self::for_slot(&self.store, &self.slot.id)?.slot.target;
        self.prepare_package(guard, pkg, target, candidates, progress)
    }

    fn prepare_package(
        &self,
        guard: File,
        pkg: VerifiedPackage,
        target: ReleaseTarget,
        mut candidates: Vec<PathBuf>,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<InstallOutcome> {
        let converter = Converter::open(&pkg).context("Open the CMZ Redux converter")?;
        let receipts = self.existing_receipts(&pkg.metadata.release_tag)?;
        let mut checked = std::collections::HashSet::new();
        for mut receipt in receipts.iter().cloned() {
            // A new converter with identical inputs and recipe can reuse the prepared content.
            if self.same_source_manifest(&receipt, &pkg)
                && receipt.recipe == converter.recipe
                && receipt.format == pkg.metadata.asset_format
                && slot_name(&receipt.assets, "assets-")
                && stamp_matches(
                    &self.installation().join(&receipt.assets),
                    receipt.format,
                    &receipt.recipe,
                )?
                && checked.insert(receipt.assets.clone())
                && converter.current(&self.installation().join(&receipt.assets), progress)
            {
                receipt.target = Some(target);
                receipt.release = pkg.metadata.release_tag.clone();
                receipt.source_manifest_id = Some(pkg.metadata.source_manifest_id.clone());
                receipt.version_cache = self.is_version_cache(&pkg);
                self.register(&pkg, receipt)?;
                return Ok(InstallOutcome::Ready);
            }
        }
        let seeds = self.seed_candidates(&receipts, &pkg, &converter);
        let mut reason = String::from("No local CastleMiner Z installation found.");
        match self.store.list_installations(Game::Cmz) {
            Ok(items) => {
                candidates.extend(items.into_iter().map(|i| i.game_path().join("Content")))
            }
            Err(e) => reason = format!("Could not read the CMLauncher CastleMiner Z library: {e:#}."),
        }
        candidates.push(
            self.store
                .versions_path(Game::Cmz)
                .join(&pkg.metadata.source_manifest_id)
                .join("Content"),
        );
        let cache = self.source_cache(&pkg);
        match read_record::<SourceReceipt>(&cache.join("current.json")) {
            Ok(Some(s)) if slot_name(&s.slot, "depot-") => {
                candidates.push(cache.join(s.slot).join("Content"))
            }
            Err(e) => reason = format!("Could not read the cached CastleMiner Z source: {e:#}."),
            _ => {}
        }
        let mut visited = std::collections::HashSet::new();
        let mut reuse_sources = Vec::new();
        for path in candidates {
            if !path.is_dir() {
                continue;
            }
            let content = match path.canonicalize() {
                Ok(p) => p,
                Err(e) => {
                    reason = format!("Could not open {}: {e}.", path.display());
                    continue;
                }
            };
            if !visited.insert(content.clone()) {
                continue;
            }
            match self.convert(&pkg, &converter, &content, target.clone(), &seeds, progress)? {
                None => return Ok(InstallOutcome::Ready),
                Some(mismatch) => {
                    // A partially installed game can still supply most of a
                    // depot. SteamHelper verifies each file before reuse.
                    remember_depot_source(&mut reuse_sources, &content);
                    reason = format!(
                        "{} does not match the supported Steam build: {mismatch}.",
                        path.display()
                    )
                }
            }
        }
        create_safe_dir(&cache)?;
        let stage = tempfile::Builder::new()
            .prefix("depot-")
            .tempdir_in(cache)?;
        Ok(InstallOutcome::NeedsSteam(DepotRequest {
            _guard: guard,
            package: pkg,
            stage,
            slot_id: self.slot.id.clone(),
            target,
            reason,
            reuse_sources,
        }))
    }

    pub fn finish_depot(
        &self,
        request: DepotRequest,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<()> {
        ensure!(
            request.slot_id == self.slot.id,
            "The Redux depot belongs to another installation."
        );
        let pkg = &request.package;
        let marker = read_record::<serde_json::Value>(
            &request.destination().join(".cm-launcher-download.json"),
        )?
        .context("Steam did not finish the Redux source download")?;
        ensure!(
            marker["protocol"] == 1
                && marker["complete"] == true
                && marker["app_id"] == Game::Cmz.app_id()
                && marker["depot_id"] == Game::Cmz.depot_id()
                && marker["manifest_id"].as_str() == Some(request.manifest()),
            "Incomplete or incorrect CastleMiner Z depot"
        );
        let converter = Converter::open(pkg)?;
        let path = request.destination().join("Content");
        if let Some(reason) = converter.verify(&path, progress)? {
            bail!("Steam source does not match the Redux release: {reason}")
        }
        let slot = request
            .stage
            .path()
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        // Keep the verified depot even if conversion later fails (for example, a missing GPU).
        let _source = request.stage.keep();
        atomic_json(
            &self.source_cache(pkg).join("current.json"),
            &SourceReceipt { slot },
        )?;
        let receipts = self.existing_receipts(&pkg.metadata.release_tag)?;
        let seeds = self.seed_candidates(&receipts, pkg, &converter);
        if let Some(reason) = self.convert(pkg, &converter, &path, request.target, &seeds, progress)? {
            bail!("CastleMiner Z changed during installation. {reason}");
        }
        Ok(())
    }

    fn existing_receipts(&self, release_tag: &str) -> Result<Vec<Receipt>> {
        let mut receipts = Vec::new();
        let mut push_unique = |r: Receipt| {
            if !receipts.iter().any(|existing: &Receipt| existing.assets == r.assets) {
                receipts.push(r);
            }
        };
        if let Some(active) = read_record::<Receipt>(&self.record())? {
            push_unique(active);
        }
        if let Some(staged) = read_record::<Receipt>(&self.prepared_record(release_tag))? {
            push_unique(staged);
        }
        let prepared_dir = self.installation().join("prepared");
        if prepared_dir.is_dir() {
            ensure_no_links(&prepared_dir)?;
            let mut entries: Vec<PathBuf> = fs::read_dir(&prepared_dir)?
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("json"))
                .collect();
            entries.sort();
            for path in entries {
                if let Ok(Some(r)) = read_record::<Receipt>(&path) {
                    push_unique(r);
                }
            }
        }
        Ok(receipts)
    }

    fn same_source_manifest(&self, receipt: &Receipt, pkg: &VerifiedPackage) -> bool {
        if let Some(source) = receipt.source_manifest_id.as_ref() {
            return source == &pkg.metadata.source_manifest_id;
        }
        receipt.release == pkg.metadata.release_tag
            || self.installed_package().ok().flatten().is_some_and(|p| {
                p.metadata.release_tag == receipt.release
                    && p.metadata.source_manifest_id == pkg.metadata.source_manifest_id
            })
            || redux_package::installed(&self.cache_for(&receipt.release))
                .ok()
                .flatten()
                .is_some_and(|p| {
                    p.metadata.release_tag == receipt.release
                        && p.metadata.source_manifest_id == pkg.metadata.source_manifest_id
                })
    }

    fn seed_candidates(
        &self,
        receipts: &[Receipt],
        pkg: &VerifiedPackage,
        converter: &Converter,
    ) -> Vec<PathBuf> {
        if !converter.cache_checks {
            return self.seed_candidate(receipts, pkg).into_iter().collect();
        }
        self.cache_candidates(receipts, pkg, &converter.recipe)
    }

    fn cache_candidates(
        &self,
        receipts: &[Receipt],
        pkg: &VerifiedPackage,
        recipe: &str,
    ) -> Vec<PathBuf> {
        // A complete matching cache from a sibling installation is a better
        // starting point than an obsolete bundle in the selected slot. Only
        // pass converter output folders, never a slot root or its Data.
        let mut candidates = Vec::new();
        let mut add = |slot: &Self, records: &[Receipt]| {
            for r in records {
                if let Some(path) = slot.seed_candidate(std::slice::from_ref(r), pkg) {
                    candidates.push((r.recipe != recipe, path));
                }
            }
        };
        add(self, receipts);
        if let Ok(slots) = self.slot_installers() {
            for other in slots.filter(|s| s.slot.id != self.slot.id) {
                if let Ok(others) = other.existing_receipts(&pkg.metadata.release_tag) {
                    add(&other, &others);
                }
            }
        }
        candidates.sort_by_key(|(needs_work, _)| *needs_work);
        let mut seen = std::collections::HashSet::new();
        candidates.into_iter().map(|(_, path)| path)
            .filter(|path| seen.insert(path.clone())).take(17).collect()
    }

    fn seed_candidate(&self, receipts: &[Receipt], pkg: &VerifiedPackage) -> Option<PathBuf> {
        receipts.iter().find_map(|r| {
            if !self.same_source_manifest(r, pkg)
                || r.format != pkg.metadata.asset_format
                || !slot_name(&r.assets, "assets-")
            {
                return None;
            }
            let dir = self.installation().join(&r.assets);
            if !dir.is_dir() || ensure_no_links(&dir).is_err() {
                return None;
            }
            let stamp: serde_json::Value = read_record(&dir.join("asset-format.json")).ok()??;
            (stamp["asset_format"] == r.format
                && stamp["platform"].as_str() == Some(std::env::consts::OS))
            .then_some(dir)
        })
    }

    fn convert(
        &self,
        pkg: &VerifiedPackage,
        converter: &Converter,
        content: &Path,
        target: ReleaseTarget,
        seeds: &[PathBuf],
        progress: &mut dyn FnMut(Progress),
    ) -> Result<Option<String>> {
        let install = self.installation();
        create_safe_dir(&install)?;
        let stage = tempfile::Builder::new()
            .prefix("assets-")
            .tempdir_in(&install)?;
        if let Some(mismatch) = converter.prepare(content, stage.path(), seeds, progress)? {
            return Ok(Some(mismatch));
        }
        ensure!(
            stamp_matches(stage.path(), pkg.metadata.asset_format, &converter.recipe)?,
            "Redux conversion did not produce a complete compatible bundle"
        );
        let receipt = Receipt {
            assets: stage
                .path()
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned(),
            recipe: converter.recipe.clone(),
            format: pkg.metadata.asset_format,
            release: pkg.metadata.release_tag.clone(),
            registered: false,
            registered_runtime: None,
            source_manifest_id: Some(pkg.metadata.source_manifest_id.clone()),
            target: Some(target),
            version_cache: self.is_version_cache(pkg),
        };
        atomic_json(&self.prepared_record(&receipt.release), &receipt)?;
        let _assets = stage.keep();
        progress(Progress::waiting("Adding CMZ Redux to your apps"));
        self.register(pkg, receipt)?;
        Ok(None)
    }

    fn is_version_cache(&self, pkg: &VerifiedPackage) -> bool {
        pkg.directory.parent() == Some(self.cache_for(&pkg.metadata.release_tag).as_path())
    }

    fn register(&self, pkg: &VerifiedPackage, mut receipt: Receipt) -> Result<()> {
        check_audio_runtime()?;
        // Keep prepared assets addressable by release. Switching back can reuse these
        // files, including the legacy default installation's preexisting conversion.
        let previous = read_record::<Receipt>(&self.record())?;
        if let Some(r) = previous.as_ref().filter(|r| r.release != receipt.release) {
            atomic_json(&self.prepared_record(&r.release), r)?;
        }
        create_safe_dir(&self.data())?;
        let app = self.descriptor(pkg, &receipt)?;
        receipt.registered = true;
        receipt.registered_runtime = pkg
            .directory
            .file_name()
            .and_then(|n| n.to_str())
            .map(str::to_owned);
        // The OS registration and the active game receipt live in separate directories.
        // Publish the intent before either side can point at a new program or assets.
        atomic_json(&self.activation(), &receipt)?;
        self.commit_activation(&app, &receipt)?;
        fs::remove_file(self.activation())?;
        Ok(())
    }

    fn applications_directory(&self) -> Result<PathBuf> {
        #[cfg(test)]
        {
            Ok(self.root.join("test-applications"))
        }
        #[cfg(not(test))]
        {
            redux_app::applications_directory()
        }
    }

    fn commit_activation(&self, app: &NativeApp, receipt: &Receipt) -> Result<()> {
        let registration = redux_app::register_in(app, &self.applications_directory()?)
            .context("Add CMZ Redux to your app menu. Click Install to retry")?;
        ensure!(
            registration.shortcut.is_file(),
            "CMZ Redux app menu entry is missing"
        );
        if !registration.changed
            && read_record::<Receipt>(&self.record())?.as_ref() == Some(receipt)
        {
            return Ok(());
        }
        atomic_json(&self.record(), receipt)
    }

    // Called under the installation lock. The OS ownership journal changes before
    // the first shortcut file is replaced and remains authoritative on a partial write.
    fn recover_activation(&self) -> Result<()> {
        let path = self.activation();
        let Some(receipt) = read_record::<Receipt>(&path)? else {
            return Ok(());
        };
        ensure!(
            slot_name(&receipt.assets, "assets-") && receipt.registered,
            "Invalid pending Redux activation"
        );
        if let Err(resume_error) = self.resume_activation(&receipt) {
            // If the staged files were damaged after interruption, restore the last
            // committed app entry from its own verified files before exposing Play.
            if let Some(mut previous) = read_record::<Receipt>(&self.record())?.filter(|r| r.registered) {
                if let Ok(app) = self.previous_app(&previous) {
                    // Keep the intent for retry if writing the shortcut fails.
                    self.commit_activation(&app, &previous).with_context(|| {
                        format!("Recover interrupted CMZ Redux activation ({resume_error:#})")
                    })?;
                } else {
                    // Both releases can share a damaged bundle. Keep Install
                    // reachable even when there is no working rollback.
                    previous.registered = false;
                    atomic_json(&self.record(), &previous)?;
                }
            }
        }
        fs::remove_file(path)?;
        Ok(())
    }

    fn recover_if_needed(&self) -> Result<()> {
        if self.activation().try_exists()? {
            let _guard = self.lock()?;
        }
        Ok(())
    }

    fn activation_package(&self, receipt: &Receipt) -> Result<VerifiedPackage> {
        ensure!(
            slot_name(&receipt.assets, "assets-"),
            "Invalid Redux asset directory in activation"
        );
        let pkg = self
            .package_for_receipt(receipt)?
            .context("The pending Redux activation is missing its program files")?;
        ensure!(
            pkg.metadata.release_tag == receipt.release,
            "Pending Redux package does not match the requested release"
        );
        Ok(pkg)
    }

    fn resume_activation(&self, receipt: &Receipt) -> Result<()> {
        let pkg = self.activation_package(receipt)?;
        let app = self.descriptor(&pkg, receipt)?;
        if redux_app::registration_started(&app, &self.applications_directory()?)? {
            self.verify_activation(&pkg, &app, receipt)?;
            self.commit_activation(&app, receipt)?;
        }
        Ok(())
    }

    fn previous_app(&self, receipt: &Receipt) -> Result<NativeApp> {
        let pkg = self.activation_package(receipt)?;
        let app = self.descriptor(&pkg, receipt)?;
        self.verify_activation(&pkg, &app, receipt)?;
        Ok(app)
    }

    fn verify_activation(
        &self,
        pkg: &VerifiedPackage,
        app: &NativeApp,
        receipt: &Receipt,
    ) -> Result<()> {
        redux_package::verify(pkg)?;
        ensure!(
            pkg.metadata.asset_format == receipt.format
                && stamp_matches(&app.assets, receipt.format, &receipt.recipe)?,
            "The pending Redux activation is missing its prepared assets"
        );
        // Runtime-bound registrations can reuse a legacy bundle. Let the
        // registering converter validate it even if the stamp predates hashes.
        if receipt.registered_runtime.is_some() {
            let converter = Converter::open(pkg)?;
            ensure!(
                converter.recipe == receipt.recipe
                    && converter.current(&app.assets, &mut |_| {}),
                "The pending Redux activation contains damaged assets"
            );
        }
        Ok(())
    }
    fn descriptor(&self, pkg: &VerifiedPackage, r: &Receipt) -> Result<NativeApp> {
        Ok(NativeApp {
            id: self.slot.app_id(),
            title: self.current_menu_title()?,
            executable: pkg.game_executable.clone(),
            working_directory: pkg.directory.clone(),
            assets: self.installation().join(&r.assets),
            data: self.data(),
            icon: None,
        })
    }
    #[cfg(test)]
    pub(crate) fn check_interrupted_asset_repair(&self, original: &Path) {
        let receipt = read_record::<Receipt>(&self.record()).unwrap().unwrap();
        let assets = self.installation().join(&receipt.assets);
        let stamp = read_record::<serde_json::Value>(&assets.join("asset-format.json")).unwrap().unwrap();
        let Some(hashes) = stamp.get("outputs_sha256") else { return }; // older converter
        // The round-trip fixture owns this slot. Replace the directory entry
        // atomically so this test never writes through a shared hard link.
        atomic_json(&assets.join("audio/cues.json"), &serde_json::json!({})).unwrap();
        atomic_json(&self.activation(), &receipt).unwrap();
        assert_eq!(self.status().unwrap().action, Action::Install);
        assert!(!self.activation().exists());
        let mut steps = Vec::new();
        let result = self.install_from(vec![original.to_owned()], &mut |p| steps.push(p.label)).unwrap();
        assert!(matches!(result, InstallOutcome::Ready));
        assert!(steps.iter().any(|s| s.contains("Read sound cues")), "{steps:?}");
        for group in ["textures", "models", "item icons"] {
            assert!(steps.iter().any(|s| s.contains(&format!("Reusing cached {group}"))), "{steps:?}");
        }
        let repaired = read_record::<Receipt>(&self.record()).unwrap().unwrap();
        assert_ne!(repaired.assets, receipt.assets);
        let new_stamp = self.installation().join(&repaired.assets).join("asset-format.json");
        assert_eq!(read_record::<serde_json::Value>(&new_stamp).unwrap().unwrap()["outputs_sha256"], *hashes);
        assert_eq!(self.status().unwrap().action, Action::Launch);

        // An interrupted switch back to the bad bundle must restore the
        // last complete shortcut and receipt instead.
        let app = self.descriptor(&self.current_package().unwrap(), &receipt).unwrap();
        atomic_json(&self.activation(), &receipt).unwrap();
        redux_app::register_in(&app, &self.applications_directory().unwrap()).unwrap();
        assert_eq!(self.status().unwrap().action, Action::Launch);
        let active = read_record::<Receipt>(&self.record()).unwrap().unwrap();
        assert_eq!(active.assets, repaired.assets);
        assert!(!self.activation().exists());
    }

    pub fn launch(&self, show_console: bool) -> Result<(Child, std::time::SystemTime)> {
        check_audio_runtime()?;
        let _guard = self.lock()?;
        let pkg = self.current_package()?;
        let r = self
            .prepared(&pkg)?
            .filter(|r| r.ready_for(&pkg))
            .context("Install CMZ Redux before launching it.")?;
        let child = redux_app::launch(&self.descriptor(&pkg, &r)?, show_console)?;
        // Once the process exists the UI must receive its handle even if the metadata write fails.
        let started = std::time::SystemTime::now();
        if let Err(error) = self.record_last_played(started) {
            eprintln!("Could not record the CMZ Redux launch time: {error:#}");
        }
        Ok((child, started))
    }
}

const PREPARED_FILES: &[&str] = &[
    "manifest.json",
    "blocks.json",
    "terrain.json",
    "ui/icon-transforms.json",
    "particles/effects.json",
    "world/manifest.json",
    "audio/cues.json",
    "models/models.json",
    "native-hidef/models/models.json",
    "native-ui/native-items.rgba",
    "native-ui/native-items-hidef-large-q3.rgba",
    "native-audio/Sounds.xgs",
    "native-audio/Sounds.xsb",
    "native-audio/Sounds.xwb",
    "native-audio/SoundsStreaming.xwb",
];

fn stamp_matches(assets: &Path, format: u32, recipe: &str) -> Result<bool> {
    let path = assets.join("asset-format.json");
    ensure_no_links(&path)?;
    let stamp: Option<serde_json::Value> = read_record(&path)?;
    let Some(stamp) = stamp else { return Ok(false) };
    Ok(stamp["asset_format"] == format
        && stamp["platform"].as_str() == Some(std::env::consts::OS)
        && stamp["recipe"].as_str() == Some(recipe)
        && stamp["sources_sha256"]
            .as_str()
            .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        && PREPARED_FILES.iter().all(|f| assets.join(f).is_file()))
}
