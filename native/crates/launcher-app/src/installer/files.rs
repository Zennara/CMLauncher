use anyhow::{ensure, Context, Result};
use fs2::FileExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    path::{Component, Path, PathBuf},
};

const RECEIPT: &str = ".cmlauncher-install.json";
const ID: &str = "cmlauncher-native-v1";
const DESKTOP_ENTRY: &str = "io.github.zennara.CMLauncher.desktop";

#[derive(Default, Serialize, Deserialize)]
struct Receipt {
    id: String,
    files: BTreeMap<String, String>,
    #[serde(default)]
    version: Option<String>,
    #[serde(default)]
    shortcuts: BTreeMap<PathBuf, Vec<String>>,
    #[serde(default)]
    phase: Phase,
}

#[derive(Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Phase {
    #[default]
    Ready,
    Installing,
    Uninstalling,
    Removed,
}

pub(super) fn executable() -> &'static str {
    if cfg!(windows) {
        "cmlauncher.exe"
    } else {
        "cmlauncher"
    }
}

pub(super) fn destination() -> Result<PathBuf> {
    #[cfg(windows)]
    {
        Ok(
            PathBuf::from(std::env::var_os("LOCALAPPDATA").context("LOCALAPPDATA is unavailable")?)
                .join("Programs/CMLauncher"),
        )
    }
    #[cfg(not(windows))]
    {
        Ok(data_home()?.join("cmlauncher/app"))
    }
}

#[cfg(not(windows))]
fn data_home() -> Result<PathBuf> {
    let base = match std::env::var_os("XDG_DATA_HOME") {
        Some(path) if !path.is_empty() => PathBuf::from(path),
        _ => PathBuf::from(std::env::var_os("HOME").context("HOME is unavailable")?)
            .join(".local/share"),
    };
    ensure!(
        base.is_absolute(),
        "The application data directory must be absolute."
    );
    Ok(base)
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn receipt(target: &Path) -> Result<Option<Receipt>> {
    let file = target.join(RECEIPT);
    launcher_core::ensure_no_links(&file)?;
    if !file.exists() {
        return Ok(None);
    }
    let receipt: Receipt = serde_json::from_slice(&fs::read(&file)?)?;
    ensure!(
        receipt.id == ID,
        "This directory belongs to a different application."
    );
    for relative in receipt.files.keys() {
        ensure!(
            !Path::new(relative).is_absolute()
                && Path::new(relative)
                    .components()
                    .all(|p| matches!(p, Component::Normal(_))),
            "The installation receipt contains an unsafe path."
        );
    }
    for path in receipt.shortcuts.keys() {
        ensure!(
            path.is_absolute() && valid_shortcut_name(path),
            "The installation receipt contains an invalid shortcut path."
        );
    }
    Ok(Some(receipt))
}

fn valid_shortcut_name(path: &Path) -> bool {
    path.file_name().is_some_and(|name| {
        name == DESKTOP_ENTRY
            || (cfg!(windows)
                && (name == "CMLauncher.lnk" || name == "CMLauncher Installer Validation.lnk"))
    })
}

pub(super) fn installed(target: &Path) -> Result<bool> {
    Ok(receipt(target)?.is_some_and(|r| r.phase != Phase::Removed))
}

#[cfg(windows)]
pub(super) fn owns_shortcut(target: &Path, path: &Path) -> Result<bool> {
    Ok(receipt(target)?.is_some_and(|r| r.shortcuts.contains_key(path)))
}

pub(super) fn installed_version(target: &Path) -> Option<String> {
    let record = receipt(target).ok()??;
    if record.phase == Phase::Installing && record.version.is_some() {
        return record.version;
    }
    if let Some(version) = crate::self_update::installed_update_version(target) {
        return Some(version);
    }
    if let Some(version) = record.version {
        return Some(version);
    }
    // Receipts from the original installer did not record the version.
    let exe = target.join(executable());
    launcher_core::ensure_no_links(&exe).ok()?;
    let output =
        super::steam::hidden(std::process::Command::new(exe).arg("--cmlauncher-bundle-version"))
            .output()
            .ok()?;
    let version = String::from_utf8(output.stdout).ok()?.trim().to_owned();
    (output.status.success() && crate::release_version::parse(&version).is_some())
        .then_some(version)
}

#[cfg(target_os = "linux")]
fn location_record() -> Result<PathBuf> {
    Ok(data_home()?.join("cmlauncher/install-location.json"))
}

#[cfg(target_os = "linux")]
fn recorded_location() -> Result<Option<PathBuf>> {
    let path = location_record()?;
    launcher_core::ensure_no_links(&path)?;
    if !path.is_file() {
        return Ok(None);
    }
    let root: PathBuf = serde_json::from_slice(&fs::read(path)?)?;
    ensure!(root.is_absolute(), "The installation location is invalid.");
    Ok(Some(root))
}

#[cfg(target_os = "linux")]
pub(super) fn installed_location() -> Result<Option<PathBuf>> {
    if let Some(root) = recorded_location()? {
        if installed(&root)? {
            return Ok(Some(root));
        }
    }
    // The original Linux installer only registered its location in the menu entry.
    let path = data_home()?.join("applications").join(DESKTOP_ENTRY);
    let entry = match fs::read_to_string(&path) {
        Ok(entry) => entry,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let Some(icon) = entry.lines().find_map(|line| line.strip_prefix("Icon=")) else {
        return Ok(None);
    };
    // Decode the escapes used by desktop_string to locate custom installation folders.
    let mut decoded = String::new();
    let mut chars = icon.chars();
    while let Some(c) = chars.next() {
        decoded.push(if c == '\\' {
            match chars.next() {
                Some('\\') => '\\',
                Some('n') => '\n',
                Some('r') => '\r',
                Some('t') => '\t',
                _ => return Ok(None),
            }
        } else {
            c
        });
    }
    let icon = Path::new(&decoded);
    if let Some(root) = icon
        .parent()
        .filter(|_| icon.is_absolute() && icon.ends_with("cmlauncher.png"))
    {
        if receipt(root)
            .ok()
            .flatten()
            .is_some_and(|r| r.phase != Phase::Removed && r.shortcuts.contains_key(&path))
        {
            return Ok(Some(root.to_path_buf()));
        }
    }
    Ok(None)
}

#[cfg(windows)]
pub(super) fn windows_shortcuts(target: &Path, shortcuts: &[PathBuf]) -> Result<()> {
    let _lock = lock(target)?;
    let mut receipt = receipt(target)?.context("CMLauncher is not installed in this folder")?;
    ensure!(
        receipt.phase == Phase::Ready,
        "Finish or repair the installation first."
    );
    for path in shortcuts {
        ensure!(
            path.is_absolute() && valid_shortcut_name(path),
            "Unsupported launcher shortcut path."
        );
        launcher_core::ensure_no_links(path)?;
        if path.exists()
            && !receipt.shortcuts.get(path).is_some_and(|known| {
                fs::read(path).is_ok_and(|bytes| known.contains(&digest(&bytes)))
            })
        {
            println!(
                "Kept the edited or unregistered shortcut at {}.",
                path.display()
            );
            continue;
        }
        launcher_core::create_safe_dir(path.parent().context("Shortcut has no directory")?)?;
        let temporary = tempfile::Builder::new()
            .suffix(".lnk")
            .tempfile_in(path.parent().unwrap())?;
        let script = r#"$ErrorActionPreference='Stop'; [Console]::InputEncoding=[Text.UTF8Encoding]::new($false); $p=[Console]::In.ReadToEnd()|ConvertFrom-Json; $s=New-Object -ComObject WScript.Shell; $l=$s.CreateShortcut($p.shortcut); $l.TargetPath=$p.target; $l.WorkingDirectory=$p.directory; $l.Description='CMLauncher'; $l.IconLocation=$p.target+',0'; $l.Save(); [Runtime.InteropServices.Marshal]::FinalReleaseComObject($l)|Out-Null; [Runtime.InteropServices.Marshal]::FinalReleaseComObject($s)|Out-Null"#;
        crate::redux_app::powershell_json(
            script,
            &serde_json::json!({"shortcut":temporary.path(),"target":target.join(executable()),"directory":target}),
        )?;
        let bytes = fs::read(temporary.path())?;
        let checksum = digest(&bytes);
        receipt
            .shortcuts
            .entry(path.clone())
            .or_default()
            .push(checksum.clone());
        launcher_core::atomic_json(&target.join(RECEIPT), &receipt)?;
        crate::redux_app::atomic_write(path, &bytes, false)?;
        receipt.shortcuts.insert(path.clone(), vec![checksum]);
        launcher_core::atomic_json(&target.join(RECEIPT), &receipt)?;
    }
    Ok(())
}

fn package_files(
    root: &Path,
    directory: &Path,
    files: &mut BTreeMap<String, PathBuf>,
) -> Result<()> {
    launcher_core::ensure_no_links(directory)?;
    for item in fs::read_dir(directory)? {
        let path = item?.path();
        launcher_core::ensure_no_links(&path)?;
        let relative = path.strip_prefix(root)?;
        ensure!(
            !relative.components().any(|part| part.as_os_str() == ".git"),
            "A package contains Git metadata."
        );
        if path.is_dir() {
            package_files(root, &path, files)?;
        } else if path.is_file() {
            let name = relative
                .to_str()
                .context("A package path is not Unicode")?
                .replace('\\', "/");
            ensure!(
                !name.starts_with(".cmlauncher-"),
                "A package contains installation state."
            );
            files.insert(name, path);
        } else {
            anyhow::bail!("Unsupported package file: {}", path.display())
        }
    }
    Ok(())
}

fn atomic_copy(source: &Path, target: &Path) -> Result<()> {
    launcher_core::ensure_no_links(target)?;
    let parent = target.parent().context("A destination has no parent")?;
    launcher_core::create_safe_dir(parent)?;
    let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
    let mut input = fs::File::open(source)?;
    std::io::copy(&mut input, temporary.as_file_mut())?;
    temporary
        .as_file()
        .set_permissions(fs::metadata(source)?.permissions())?;
    temporary.as_file().sync_all()?;
    temporary.persist(target).map_err(|e| e.error)?;
    Ok(())
}

pub(super) fn lock(target: &Path) -> Result<fs::File> {
    launcher_core::create_safe_dir(target)?;
    let path = target.join(".cmlauncher-install.lock");
    launcher_core::ensure_no_links(&path)?;
    let file = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)?;
    file.try_lock_exclusive()
        .context("Close CMLauncher and any other installer, then try again")?;
    Ok(file)
}

/// A normal installed launch holds a shared lock until the process exits.
pub(crate) fn launch_guard() -> Result<Option<fs::File>> {
    let exe = std::env::current_exe()?;
    launch_guard_at(&exe)
}

fn launch_guard_at(exe: &Path) -> Result<Option<fs::File>> {
    let directory = exe.parent().context("Launcher has no directory")?;
    let root = match directory.parent() {
        Some(state)
            if state
                .file_name()
                .is_some_and(|name| name == ".cmlauncher-updates") =>
        {
            state
                .parent()
                .context("Update has no installation directory")?
        }
        _ => directory,
    };
    let path = root.join(".cmlauncher-install.lock");
    if !path.exists() {
        return Ok(None);
    }
    launcher_core::ensure_no_links(&path)?;
    let file = fs::OpenOptions::new().read(true).write(true).open(path)?;
    FileExt::try_lock_shared(&file)
        .context("CMLauncher is being installed. Wait for setup to finish.")?;
    ensure!(
        receipt(root)?.is_some_and(|receipt| receipt.phase == Phase::Ready),
        "CMLauncher setup was interrupted. Run the installer again to finish or repair it."
    );
    Ok(Some(file))
}

pub(super) fn install(source: &Path, target: &Path, desktop: bool) -> Result<()> {
    install_version(source, target, desktop, env!("CMLAUNCHER_BASE_VERSION"))
}

pub(super) fn install_version(
    source: &Path,
    target: &Path,
    desktop: bool,
    version: &str,
) -> Result<()> {
    let source = source
        .canonicalize()
        .context("Open the installer package")?;
    ensure!(
        target.is_absolute() && !source.starts_with(target) && !target.starts_with(&source),
        "The installation directory must be separate from the setup package."
    );
    launcher_core::ensure_no_links(target)?;
    validate_existing_target(target)?;
    let _lock = lock(target)?;
    let previous = validate_existing_target(target)?;
    let mut package = BTreeMap::new();
    package_files(&source, &source, &mut package)?;
    ensure!(
        package.contains_key(executable()),
        "The launcher is missing from the setup package."
    );
    let helper = if cfg!(windows) {
        "steam-helper/SteamHelper.exe"
    } else {
        "steam-helper/SteamHelper"
    };
    ensure!(
        package.contains_key(helper),
        "The Steam helper is missing from the setup package."
    );
    install_locked(&package, target, desktop, version, previous)
}

fn validate_existing_target(target: &Path) -> Result<Option<Receipt>> {
    let previous = receipt(target)?;
    if previous.is_none() && target.exists() {
        ensure!(
            fs::read_dir(target)?.all(|entry| entry
                .is_ok_and(|entry| entry.file_name() == ".cmlauncher-install.lock"
                    && entry.file_type().is_ok_and(|kind| kind.is_file()))),
            "Choose an empty installation directory. Existing files were kept."
        );
    }
    Ok(previous)
}

pub(super) fn check_destination(target: &Path) -> Result<()> {
    ensure!(
        target.is_absolute(),
        "Choose an absolute installation folder."
    );
    launcher_core::ensure_no_links(target)?;
    validate_existing_target(target)?;
    Ok(())
}

fn install_locked(
    package: &BTreeMap<String, PathBuf>,
    target: &Path,
    desktop: bool,
    version: &str,
    previous: Option<Receipt>,
) -> Result<()> {
    let mut next = previous.unwrap_or_default();
    next.id = ID.into();
    next.phase = Phase::Installing;
    let obsolete: Vec<_> = next
        .files
        .iter()
        .filter(|(name, _)| name.as_str() != "cmlauncher.png" && !package.contains_key(*name))
        .map(|(name, checksum)| (name.clone(), checksum.clone()))
        .collect();
    next.version = Some(version.into());
    for (name, path) in package {
        let destination = target.join(name);
        launcher_core::ensure_no_links(&destination)?;
        ensure!(
            !destination.exists() || next.files.contains_key(name),
            "An unregistered file is in the way: {}",
            destination.display()
        );
        // Journal every application file before replacement so interrupted setup can be retried.
        next.files.insert(name.clone(), digest(&fs::read(path)?));
    }
    let icon = include_bytes!("../../assets/cmlauncher.png");
    let icon_path = target.join("cmlauncher.png");
    launcher_core::ensure_no_links(&icon_path)?;
    ensure!(
        !icon_path.exists() || next.files.contains_key("cmlauncher.png"),
        "An unregistered icon is in the installation folder."
    );
    next.files.insert("cmlauncher.png".into(), digest(icon));
    let active = target.join(".cmlauncher-updates/active.json");
    launcher_core::ensure_no_links(&active)?;
    for (name, _) in &obsolete {
        launcher_core::ensure_no_links(&target.join(name))?;
    }
    launcher_core::atomic_json(&target.join(RECEIPT), &next)?;
    for (name, path) in package
        .iter()
        .filter(|(name, _)| name.as_str() != executable())
    {
        atomic_copy(path, &target.join(name))?;
    }
    crate::redux_app::atomic_write(&icon_path, icon, false)?;
    atomic_copy(&package[executable()], &target.join(executable()))?;
    for (name, path) in package {
        ensure!(
            digest(&fs::read(target.join(name))?) == digest(&fs::read(path)?),
            "An installed file could not be verified: {name}"
        );
    }
    for (name, checksum) in obsolete {
        let path = target.join(&name);
        launcher_core::ensure_no_links(&path)?;
        if path.is_file() && digest(&fs::read(&path)?) == checksum {
            fs::remove_file(path)?;
        }
        next.files.remove(&name);
    }
    // A new installer package supersedes an old updater activation, while keeping its cache available.
    launcher_core::ensure_no_links(&active)?;
    if active.is_file() {
        fs::remove_file(active)?;
    }
    #[cfg(target_os = "linux")]
    register_linux(target, desktop, &mut next)?;
    #[cfg(not(target_os = "linux"))]
    let _ = desktop;
    next.phase = Phase::Ready;
    launcher_core::atomic_json(&target.join(RECEIPT), &next)?;
    Ok(())
}

#[cfg(target_os = "linux")]
fn register_linux(target: &Path, desktop: bool, receipt: &mut Receipt) -> Result<()> {
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;
    let exe = target.join(executable());
    fs::set_permissions(&exe, fs::Permissions::from_mode(0o755))?;
    fs::set_permissions(
        target.join("steam-helper/SteamHelper"),
        fs::Permissions::from_mode(0o755),
    )?;
    launcher_core::atomic_json(&location_record()?, &target)?;
    let quote = crate::redux_app::desktop_argument;
    let entry = format!("[Desktop Entry]\nVersion=1.0\nType=Application\nName=CMLauncher\nComment=Launch CastleMiner games\nExec={}\nIcon={}\nTerminal=false\nCategories=Game;\nActions=Uninstall;\nX-CMLauncher-Owner=launcher-v1\n\n[Desktop Action Uninstall]\nName=Uninstall CMLauncher\nExec={} --uninstall-launcher\n",
        quote(exe.to_str().context("Launcher path is not Unicode")?),
        crate::redux_app::desktop_string(target.join("cmlauncher.png").to_str().context("Icon path is not Unicode")?),
        quote(exe.to_str().unwrap()));
    let mut shortcuts = vec![data_home()?.join("applications").join(DESKTOP_ENTRY)];
    if desktop {
        let home = PathBuf::from(std::env::var_os("HOME").context("HOME is unavailable")?);
        let output = std::process::Command::new("xdg-user-dir")
            .arg("DESKTOP")
            .output()
            .ok();
        let path = output
            .filter(|out| out.status.success())
            .and_then(|out| String::from_utf8(out.stdout).ok())
            .map(|value| PathBuf::from(value.trim()));
        let directory = path
            .filter(|path| path.is_absolute() && path != &home)
            .unwrap_or_else(|| home.join("Desktop"));
        shortcuts.push(directory.join(DESKTOP_ENTRY));
    }
    // Repair also restores a previously selected desktop shortcut if it went missing.
    for path in receipt.shortcuts.keys() {
        if !shortcuts.contains(path) {
            shortcuts.push(path.clone());
        }
    }
    for path in shortcuts {
        launcher_core::ensure_no_links(&path)?;
        if path.exists() {
            let existing = fs::read(&path)?;
            let known = receipt.shortcuts.get(&path).with_context(|| {
                format!(
                    "The shortcut at {} is already in use. Move or rename it, then try again.",
                    path.display()
                )
            })?;
            if !known.contains(&digest(&existing)) {
                println!("Kept the edited shortcut at {}.", path.display());
                continue;
            }
        }
        let digest = digest(entry.as_bytes());
        receipt
            .shortcuts
            .entry(path.clone())
            .or_default()
            .push(digest.clone());
        launcher_core::atomic_json(&target.join(RECEIPT), receipt)?;
        launcher_core::create_safe_dir(path.parent().unwrap())?;
        let mut file = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
        file.write_all(entry.as_bytes())?;
        file.as_file()
            .set_permissions(fs::Permissions::from_mode(0o755))?;
        file.as_file().sync_all()?;
        file.persist(&path).map_err(|e| e.error)?;
        receipt.shortcuts.insert(path, vec![digest]);
    }
    Ok(())
}

pub(super) fn uninstall(target: &Path) -> Result<()> {
    ensure!(
        target.is_absolute(),
        "The installation directory must be absolute."
    );
    launcher_core::ensure_no_links(target)?;
    receipt(target)?.context("This folder is not registered as a CMLauncher installation")?;
    let _lock = lock(target)?;
    let mut receipt = receipt(target)?.context("CMLauncher was already uninstalled")?;
    if receipt.phase == Phase::Removed {
        return Ok(());
    }
    // Remove only recorded application files and matching generated shortcuts.
    // Libraries and saves live separately, and Steam retains its shortcut/controller settings.
    let mut paths: Vec<_> = receipt.files.keys().map(|name| target.join(name)).collect();
    let mut directories = std::collections::BTreeSet::new();
    for path in &paths {
        launcher_core::ensure_no_links(path)?;
        let mut parent = path.parent();
        while let Some(directory) = parent.filter(|directory| *directory != target) {
            directories.insert(directory.to_path_buf());
            parent = directory.parent();
        }
    }
    collect_cache(
        &target.join(".cmlauncher-updates"),
        &mut paths,
        &mut directories,
    )?;
    for path in receipt.shortcuts.keys() {
        launcher_core::ensure_no_links(path)?;
    }
    receipt.phase = Phase::Uninstalling;
    launcher_core::atomic_json(&target.join(RECEIPT), &receipt)?;
    for path in paths {
        if path.is_file() {
            fs::remove_file(path)?;
        }
    }
    for (path, known) in &receipt.shortcuts {
        launcher_core::ensure_no_links(&path)?;
        if path.is_file() && known.contains(&digest(&fs::read(&path)?)) {
            fs::remove_file(path)?;
        }
    }
    let mut directories: Vec<_> = directories.into_iter().collect();
    directories.sort_by_key(|path| std::cmp::Reverse(path.components().count()));
    for path in directories {
        launcher_core::ensure_no_links(&path)?;
        match fs::remove_dir(path) {
            Ok(()) => (),
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::DirectoryNotEmpty
                ) =>
            {
                ()
            }
            Err(error) => return Err(error.into()),
        }
    }
    #[cfg(windows)]
    {
        // NSIS removes its registration after maintenance exits. This proof makes
        // an interrupted outer uninstall safe to continue without the application.
        receipt.phase = Phase::Removed;
        receipt.files.clear();
        launcher_core::atomic_json(&target.join(RECEIPT), &receipt)?;
    }
    #[cfg(not(windows))]
    {
        #[cfg(target_os = "linux")]
        if recorded_location()?.as_deref() == Some(target) {
            fs::remove_file(location_record()?)?;
        }
        fs::remove_file(target.join(RECEIPT))?;
    }
    Ok(())
}

fn collect_cache(
    directory: &Path,
    files: &mut Vec<PathBuf>,
    directories: &mut std::collections::BTreeSet<PathBuf>,
) -> Result<()> {
    launcher_core::ensure_no_links(directory)?;
    if !directory.exists() {
        return Ok(());
    }
    ensure!(
        directory.is_dir(),
        "The launcher update directory is not a directory."
    );
    for item in fs::read_dir(directory)? {
        let path = item?.path();
        launcher_core::ensure_no_links(&path)?;
        ensure!(
            path.file_name().is_none_or(|name| name != ".git"),
            "Git metadata is in the update cache. Inspect it before uninstalling."
        );
        if path.is_dir() {
            collect_cache(&path, files, directories)?;
        } else {
            files.push(path);
        }
    }
    directories.insert(directory.to_path_buf());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn package(root: &Path) {
        fs::create_dir_all(root.join("steam-helper")).unwrap();
        fs::write(root.join(executable()), b"launcher").unwrap();
        fs::write(
            root.join(if cfg!(windows) {
                "steam-helper/SteamHelper.exe"
            } else {
                "steam-helper/SteamHelper"
            }),
            b"helper",
        )
        .unwrap();
    }

    #[test]
    fn rejected_version_change_keeps_old_dependencies_and_ready_receipt() {
        let work = tempfile::tempdir().unwrap();
        let source = work.path().join("source");
        let target = work.path().join("target");
        package(&source);
        fs::create_dir_all(target.join("steam-helper")).unwrap();
        let obsolete = "steam-helper/old-dependency.dll";
        fs::write(target.join(obsolete), b"old dependency").unwrap();
        fs::write(target.join("cmlauncher.png"), b"unregistered icon").unwrap();
        let previous = Receipt {
            id: ID.into(),
            files: BTreeMap::from([(obsolete.into(), digest(b"old dependency"))]),
            version: Some("v2.0.0".into()),
            ..Default::default()
        };
        launcher_core::atomic_json(&target.join(RECEIPT), &previous).unwrap();

        let error = install_version(&source, &target, false, "v1.0.0").unwrap_err();
        assert!(error.to_string().contains("unregistered icon"));
        assert_eq!(fs::read(target.join(obsolete)).unwrap(), b"old dependency");
        let after = receipt(&target).unwrap().unwrap();
        assert!(after.phase == Phase::Ready);
        assert_eq!(after.version.as_deref(), Some("v2.0.0"));
    }

    #[test]
    fn updater_children_keep_the_root_installation_locked_and_pending_setup_blocks_launch() {
        let root = tempfile::tempdir().unwrap();
        let child = root
            .path()
            .join(".cmlauncher-updates/bundle-test/cmlauncher");
        fs::create_dir_all(child.parent().unwrap()).unwrap();
        let held = lock(root.path()).unwrap();
        let mut record = Receipt {
            id: ID.into(),
            ..Default::default()
        };
        launcher_core::atomic_json(&root.path().join(RECEIPT), &record).unwrap();
        assert!(launch_guard_at(&child).is_err());
        drop(held);
        let running = launch_guard_at(&child).unwrap().unwrap();
        assert!(lock(root.path()).is_err());
        drop(running);
        record.phase = Phase::Installing;
        launcher_core::atomic_json(&root.path().join(RECEIPT), &record).unwrap();
        assert!(launch_guard_at(&child).is_err());
    }

    #[test]
    fn foreign_directories_and_unsafe_receipts_are_rejected() {
        let work = tempfile::tempdir().unwrap();
        let source = work.path().join("package");
        let target = work.path().join("user-files");
        package(&source);
        fs::create_dir(&target).unwrap();
        fs::write(target.join("save.json"), b"user data").unwrap();
        assert!(install(&source, &target, false).is_err());
        assert_eq!(fs::read(target.join("save.json")).unwrap(), b"user data");
        let unsafe_receipt = Receipt {
            id: ID.into(),
            files: [("../save.json".into(), "hash".into())].into(),
            ..Default::default()
        };
        launcher_core::atomic_json(&target.join(RECEIPT), &unsafe_receipt).unwrap();
        assert!(uninstall(&target).is_err());
        assert_eq!(fs::read(target.join("save.json")).unwrap(), b"user data");
    }

    #[cfg(windows)]
    #[test]
    fn completed_windows_uninstall_retries_and_keeps_edited_shortcuts_and_user_files() {
        let work = tempfile::tempdir().unwrap();
        let source = work.path().join("package");
        let target = work.path().join("installed");
        package(&source);
        install(&source, &target, false).unwrap();
        fs::write(target.join("notes.txt"), b"user file").unwrap();
        let shortcut = work.path().join("CMLauncher.lnk");
        fs::write(&shortcut, b"original shortcut").unwrap();
        let mut record = receipt(&target).unwrap().unwrap();
        record
            .shortcuts
            .insert(shortcut.clone(), vec![digest(b"original shortcut")]);
        launcher_core::atomic_json(&target.join(RECEIPT), &record).unwrap();
        fs::write(&shortcut, b"user-edited shortcut").unwrap();
        uninstall(&target).unwrap();
        assert!(receipt(&target).unwrap().unwrap().phase == Phase::Removed);
        uninstall(&target).unwrap();
        assert_eq!(fs::read(&shortcut).unwrap(), b"user-edited shortcut");
        assert_eq!(fs::read(target.join("notes.txt")).unwrap(), b"user file");
        install(&source, &target, false).unwrap();
        assert!(receipt(&target).unwrap().unwrap().phase == Phase::Ready);
    }
}
