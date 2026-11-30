//! Transactional installation of the binary-only Redux release and the player's converted content.
mod converter;

use crate::{
    redux_app::{self, NativeApp},
    redux_package::{self, VerifiedPackage},
};
use anyhow::{bail, ensure, Context, Result};
use converter::Converter;
use launcher_core::{
    atomic_json, create_safe_dir, discover_in_steam_root, discover_steam_installations,
    ensure_no_links, Game, LauncherStore,
};
use serde::{Deserialize, Serialize};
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
            Self::Launch => "Launch",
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

#[derive(Clone, Serialize, Deserialize)]
struct Receipt {
    release: String,
    format: u32,
    recipe: String,
    assets: String,
    registered: bool,
}
#[derive(Serialize, Deserialize)]
struct SourceReceipt {
    slot: String,
}

#[derive(Clone)]
pub struct Installer {
    root: PathBuf,
    store: LauncherStore,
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
    pub reason: String,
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
    pub fn new(store: &LauncherStore) -> Result<Self> {
        Ok(Self {
            root: std::path::absolute(store.root())?.join("cmz-redux"),
            store: store.clone(),
        })
    }
    pub fn package_cache(&self) -> PathBuf {
        self.root.join("package")
    }
    fn installation(&self) -> PathBuf {
        self.root.join("installations").join("default")
    }
    pub fn data(&self) -> PathBuf {
        self.installation().join("Data")
    }
    fn record(&self) -> PathBuf {
        self.installation().join("installation.json")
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
            .context("Another Catapult is installing CMZ Redux")?;
        Ok(lock)
    }
    fn current_package(&self) -> Result<VerifiedPackage> {
        let package = redux_package::installed(&self.package_cache())
            .context(DownloadAgain)?
            .context("Download CMZ Redux first")?;
        redux_package::verify(&package).context(DownloadAgain)?;
        Ok(package)
    }

    pub fn status(&self) -> Result<Status> {
        let Some(package) = redux_package::installed(&self.package_cache())? else {
            return Ok(Status::default());
        };
        let installed = self
            .prepared(&package)?
            .is_some_and(|record| record.registered)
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
        let package = redux_package::installed(&self.package_cache()).ok()??;
        let record = self.prepared(&package).ok()??;
        Some(self.installation().join(record.assets))
    }

    pub(crate) fn cached_art_content(&self) -> Option<PathBuf> {
        let package = redux_package::installed(&self.package_cache()).ok()??;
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
        let report = |p: redux_package::PackageProgress| {
            progress(Progress::bytes(p.phase, p.completed, p.total))
        };
        #[cfg(test)]
        if let Some(fixture) = std::env::var_os("CM_REDUX_RELEASE_FIXTURE") {
            redux_package::acquire_fixture(&self.package_cache(), Path::new(&fixture), report)?;
            return Ok(());
        }
        redux_package::acquire(&self.package_cache(), report)?;
        Ok(())
    }

    pub fn install(
        &self,
        custom_steam_root: Option<&Path>,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<InstallOutcome> {
        let custom = custom_steam_root
            .and_then(|root| discover_in_steam_root(root).ok())
            .unwrap_or_default();
        let steam = custom
            .into_iter()
            .chain(discover_steam_installations())
            .filter(|s| s.game == Game::Cmz)
            .map(|game| game.game_path.join("Content"))
            .collect();
        self.install_from(steam, progress)
    }

    pub(crate) fn install_from(
        &self,
        mut candidates: Vec<PathBuf>,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<InstallOutcome> {
        let guard = self.lock()?;
        progress(Progress::waiting("Verifying CMZ Redux program files"));
        let pkg = self.current_package()?;
        let converter = Converter::open(&pkg).context("Open the CMZ Redux converter")?;
        if let Some(receipt) = self
            .prepared(&pkg)?
            .filter(|r| r.recipe == converter.recipe)
        {
            self.register(&pkg, receipt)?;
            return Ok(InstallOutcome::Ready);
        }
        let mut reason = String::from("No local CastleMiner Z installation found.");
        match self.store.list_installations(Game::Cmz) {
            Ok(items) => {
                candidates.extend(items.into_iter().map(|i| i.game_path().join("Content")))
            }
            Err(e) => reason = format!("Could not read the Catapult CastleMiner Z library: {e:#}."),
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
            match converter.verify(&content, progress) {
                Ok(None) => {
                    self.convert(&pkg, &converter, &content, progress)?;
                    return Ok(InstallOutcome::Ready);
                }
                Ok(Some(mismatch)) => {
                    reason = format!(
                        "{} does not match the supported Steam build: {mismatch}.",
                        path.display()
                    )
                }
                Err(e) => reason = format!("Could not verify {}: {e:#}.", path.display()),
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
            reason,
        }))
    }

    pub fn finish_depot(
        &self,
        request: DepotRequest,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<()> {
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
        self.convert(pkg, &converter, &path, progress)
    }

    fn convert(
        &self,
        pkg: &VerifiedPackage,
        converter: &Converter,
        content: &Path,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<()> {
        let install = self.installation();
        create_safe_dir(&install)?;
        let stage = tempfile::Builder::new()
            .prefix("assets-")
            .tempdir_in(&install)?;
        converter.prepare(content, stage.path(), progress)?;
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
        };
        atomic_json(&self.record(), &receipt)?;
        let _assets = stage.keep();
        progress(Progress::waiting("Adding CMZ Redux to your apps"));
        self.register(pkg, receipt)
    }

    fn register(&self, pkg: &VerifiedPackage, mut receipt: Receipt) -> Result<()> {
        check_audio_runtime()?;
        create_safe_dir(&self.data())?;
        let app = self.descriptor(pkg, &receipt);
        #[cfg(test)]
        let registration = redux_app::register_in(&app, &self.root.join("test-applications"));
        #[cfg(not(test))]
        let registration = redux_app::register(&app);
        let registration =
            registration.context("Add CMZ Redux to your app menu. Click Install to retry")?;
        ensure!(
            registration.shortcut.is_file(),
            "CMZ Redux app menu entry is missing"
        );
        if receipt.registered && !registration.changed {
            return Ok(());
        }
        receipt.registered = true;
        atomic_json(&self.record(), &receipt)
    }
    fn descriptor(&self, pkg: &VerifiedPackage, r: &Receipt) -> NativeApp {
        NativeApp {
            id: "cmz-redux".into(),
            title: "CMZ Redux".into(),
            executable: pkg.game_executable.clone(),
            working_directory: pkg.directory.clone(),
            assets: self.installation().join(&r.assets),
            data: self.data(),
            icon: None,
        }
    }
    pub fn launch(&self) -> Result<Child> {
        check_audio_runtime()?;
        let _guard = self.lock()?;
        let pkg = self.current_package()?;
        let r = self
            .prepared(&pkg)?
            .filter(|r| r.registered)
            .context("Install CMZ Redux before launching it.")?;
        redux_app::launch(&self.descriptor(&pkg, &r))
    }
}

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
        && [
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
        ]
        .iter()
        .all(|f| assets.join(f).is_file()))
}
