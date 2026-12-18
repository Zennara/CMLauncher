//! Native Redux launch and per-user OS registration. Shortcuts never invoke CMLauncher.
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    ffi::OsString,
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
};

const APP_ID: &str = "cmz-redux";
const APP_TITLE: &str = "CMZ Redux";
const RECORD_FILE: &str = ".cmlauncher-cmz-redux-registration.json";
#[cfg(windows)]
const WINDOWS_SHORTCUT: &str = "CMZ Redux.lnk";
#[cfg(target_os = "linux")]
const LINUX_SHORTCUT: &str = "io.github.zennara.CMZRedux.desktop";
const LINUX_WRAPPER: &str = ".cmlauncher-cmz-redux-launch.sh";

#[derive(Debug, Clone)]
pub struct NativeApp {
    pub id: String,
    pub title: String,
    pub executable: PathBuf,
    pub assets: PathBuf,
    pub data: PathBuf,
    /// Runtime directory supplied by the installation workflow, not CMLauncher's cwd.
    pub working_directory: PathBuf,
    pub icon: Option<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct Registration {
    pub shortcut: PathBuf,
    pub changed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Ownership {
    schema: u32,
    id: String,
    descriptor: String,
    /// During repair both old and new digests are journaled before any replacement.
    /// An interrupted registration can therefore be retried without guessing ownership.
    files: BTreeMap<String, Vec<String>>,
}

#[derive(Serialize)]
struct Descriptor<'a> {
    executable: &'a Path,
    assets: &'a Path,
    data: &'a Path,
    working_directory: &'a Path,
    icon: &'a Option<PathBuf>,
}

impl NativeApp {
    fn validate(&self) -> Result<()> {
        ensure!(
            (self.id == APP_ID && self.title == APP_TITLE)
                || (self
                    .id
                    .strip_prefix("cmz-redux-slot-")
                    .is_some_and(|suffix| !suffix.is_empty()
                        && suffix.len() <= 32
                        && suffix.bytes().all(|b| b.is_ascii_alphanumeric()))
                    && self
                        .title
                        .strip_prefix("CMZ Redux - ")
                        .is_some_and(|name| crate::redux_install::validate_name(name).is_ok())),
            "Unsupported native app registration"
        );
        for path in [
            &self.executable,
            &self.assets,
            &self.data,
            &self.working_directory,
        ] {
            ensure!(
                path.is_absolute(),
                "Native app paths must be absolute: {}",
                path.display()
            );
            path_text(path)?;
        }
        ensure!(
            self.executable.is_file(),
            "Redux executable is missing: {}",
            self.executable.display()
        );
        ensure!(
            self.assets.is_dir(),
            "Prepared Redux assets are missing: {}",
            self.assets.display()
        );
        ensure!(
            self.working_directory.is_dir(),
            "Redux runtime directory is missing: {}",
            self.working_directory.display()
        );
        launcher_core::ensure_no_links(&self.data)?;
        if let Some(icon) = &self.icon {
            ensure!(
                icon.is_absolute() && icon.is_file(),
                "Redux icon is missing or not absolute"
            );
            path_text(icon)?;
        }
        Ok(())
    }

    fn arguments(&self) -> Vec<OsString> {
        vec![
            "--assets".into(),
            self.assets.as_os_str().to_owned(),
            "--data-dir".into(),
            self.data.as_os_str().to_owned(),
        ]
    }

    fn descriptor_digest(&self) -> Result<String> {
        Ok(digest(&serde_json::to_vec(&Descriptor {
            executable: &self.executable,
            assets: &self.assets,
            data: &self.data,
            working_directory: &self.working_directory,
            icon: &self.icon,
        })?))
    }
}

/// The launched child is always the game, even with a separate output console.
pub fn launch(app: &NativeApp, show_console: bool) -> Result<Child> {
    app.validate()?;
    fs::create_dir_all(&app.data)?;
    launcher_core::ensure_no_links(&app.data)?;
    let mut command = Command::new(&app.executable);
    command
        .args(app.arguments())
        .current_dir(&app.working_directory)
        .stdin(Stdio::null());
    #[cfg(target_os = "linux")]
    command.env("LD_LIBRARY_PATH", library_path(app)?);
    #[cfg(test)]
    if let Some(output) = std::env::var_os("CM_REDUX_TEST_GAME_SMOKE_DIR") {
        command
            .arg("--smoke")
            .arg(output)
            .arg("--radius")
            .arg("2")
            .env("CMZ_SMOKE_SILENT", "1")
            .env_remove("CMZ_SMOKE_VISIBLE");
    }
    Ok(crate::game_console::spawn(command, show_console).context("Could not launch CMZ Redux")?)
}

#[cfg(not(test))]
pub(crate) fn applications_directory() -> Result<PathBuf> {
    #[cfg(windows)]
    {
        let roaming = std::env::var_os("APPDATA").context("APPDATA is unavailable")?;
        let root = PathBuf::from(roaming);
        ensure!(root.is_absolute(), "APPDATA must be absolute");
        return Ok(root.join("Microsoft/Windows/Start Menu/Programs"));
    }
    #[cfg(target_os = "linux")]
    {
        let root = match std::env::var_os("XDG_DATA_HOME") {
            Some(value) if !value.is_empty() => PathBuf::from(value),
            _ => PathBuf::from(std::env::var_os("HOME").context("HOME is unavailable")?)
                .join(".local/share"),
        };
        ensure!(root.is_absolute(), "XDG data directory must be absolute");
        return Ok(root.join("applications"));
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    anyhow::bail!("Native registration supports Windows and Linux only")
}

pub(crate) fn ownership_path(id: &str, applications: &Path) -> PathBuf {
    applications.join(if id == APP_ID {
        RECORD_FILE.to_owned()
    } else {
        format!(".cmlauncher-{id}-registration.json")
    })
}

fn read_ownership(app: &NativeApp, record_path: &Path) -> Result<Option<Ownership>> {
    launcher_core::ensure_no_links(record_path)?;
    Ok(if record_path.try_exists()? {
        let file = fs::File::open(record_path)?;
        ensure!(
            file.metadata()?.len() <= 64 * 1024,
            "Native registration record is too large"
        );
        let record: Ownership = serde_json::from_reader(file)
            .context("Native registration record is not owned by CMLauncher")?;
        ensure!(
            record.schema == 1 && record.id == app.id,
            "Native registration record belongs to another application"
        );
        ensure!(
            record
                .files
                .keys()
                .all(|name| managed_names(app).contains(name)),
            "Native registration record contains an unexpected file"
        );
        Some(record)
    } else {
        None
    })
}

pub(crate) fn registration_started(app: &NativeApp, applications: &Path) -> Result<bool> {
    let descriptor = app.descriptor_digest()?;
    Ok(read_ownership(app, &ownership_path(&app.id, applications))?
        .is_some_and(|record| record.descriptor == descriptor))
}

/// Explicit root supports isolated verification and nonstandard user profiles.
/// Existing files are replaced only when their hashes match our ownership journal.
pub fn register_in(app: &NativeApp, applications: &Path) -> Result<Registration> {
    app.validate()?;
    ensure!(
        applications.is_absolute(),
        "Application registration directory must be absolute"
    );
    // The original slot retains its existing menu entry. Each additional installation
    // has its own desktop ID, ownership journal, and menu entry across version changes.
    launcher_core::ensure_no_links(applications)?;
    fs::create_dir_all(applications)?;
    launcher_core::ensure_no_links(applications)?;
    let lock_path = applications.join(".cmlauncher-cmz-redux-registration.lock");
    launcher_core::ensure_no_links(&lock_path)?;
    let registration_lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&lock_path)?;
    fs2::FileExt::try_lock_exclusive(&registration_lock)
        .context("Another CMZ Redux registration is in progress")?;
    let record_path = ownership_path(&app.id, applications);
    let old = read_ownership(app, &record_path)?;

    let descriptor = app.descriptor_digest()?;
    let mut present = BTreeMap::new();
    for name in managed_names(app) {
        let path = applications.join(&name);
        launcher_core::ensure_no_links(&path)?;
        if path.exists() {
            ensure!(
                path.is_file(),
                "An unrelated directory occupies {}",
                path.display()
            );
            let actual = digest(&fs::read(&path)?);
            let accepted = old.as_ref().and_then(|record| record.files.get(&name));
            ensure!(
                accepted.is_some_and(|values| values.contains(&actual)),
                "Refusing to overwrite an unrelated or modified entry: {}",
                path.display()
            );
            present.insert(name, actual);
        }
    }
    let shortcut = applications.join(shortcut_name(app));
    if old
        .as_ref()
        .is_some_and(|record| record.descriptor == descriptor)
        && present.len() == managed_names(app).len()
        && old
            .as_ref()
            .is_some_and(|record| record.files.values().all(|values| values.len() == 1))
        && executable_permissions_valid(app, applications)?
    {
        return Ok(Registration {
            shortcut,
            changed: false,
        });
    }

    let desired = generated_files(app, applications)?;
    let mut pending = Ownership {
        schema: 1,
        id: app.id.to_owned(),
        descriptor: descriptor.clone(),
        files: BTreeMap::new(),
    };
    for (name, bytes) in &desired {
        let mut allowed = old
            .as_ref()
            .and_then(|record| record.files.get(name))
            .cloned()
            .unwrap_or_default();
        let new = digest(bytes);
        if !allowed.contains(&new) {
            allowed.push(new);
        }
        pending.files.insert(name.clone(), allowed);
    }
    atomic_write(&record_path, &serde_json::to_vec_pretty(&pending)?, false)?;
    for (name, bytes) in &desired {
        let path = applications.join(name);
        // Recheck ownership immediately before replacement as another process may
        // have edited a shortcut while Windows generated its link bytes.
        if path.exists() {
            launcher_core::ensure_no_links(&path)?;
            ensure!(
                pending.files[name].contains(&digest(&fs::read(&path)?)),
                "Application entry changed during registration: {}",
                path.display()
            );
        }
        atomic_write(&path, bytes, name == &wrapper_name(app))?;
    }
    let final_record = Ownership {
        files: desired
            .iter()
            .map(|(name, bytes)| (name.clone(), vec![digest(bytes)]))
            .collect(),
        ..pending
    };
    atomic_write(
        &record_path,
        &serde_json::to_vec_pretty(&final_record)?,
        false,
    )?;
    Ok(Registration {
        shortcut,
        changed: true,
    })
}

fn executable_permissions_valid(app: &NativeApp, applications: &Path) -> Result<bool> {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::PermissionsExt;
        Ok(fs::metadata(applications.join(wrapper_name(app)))?
            .permissions()
            .mode()
            & 0o100
            != 0)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (app, applications);
        Ok(true)
    }
}

fn managed_names(app: &NativeApp) -> Vec<String> {
    #[cfg(windows)]
    {
        vec![shortcut_name(app)]
    }
    #[cfg(target_os = "linux")]
    {
        vec![shortcut_name(app), wrapper_name(app)]
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        vec![]
    }
}
fn shortcut_name(app: &NativeApp) -> String {
    #[cfg(windows)]
    {
        if app.id == APP_ID {
            WINDOWS_SHORTCUT.into()
        } else {
            format!("{}.lnk", app.title)
        }
    }
    #[cfg(not(windows))]
    {
        if app.id == APP_ID {
            LINUX_SHORTCUT.into()
        } else {
            format!("io.github.zennara.CMZRedux.{}.desktop", app.id)
        }
    }
}

fn wrapper_name(app: &NativeApp) -> String {
    if app.id == APP_ID {
        LINUX_WRAPPER.into()
    } else {
        format!(".cmlauncher-{}-launch.sh", app.id)
    }
}

fn generated_files(app: &NativeApp, applications: &Path) -> Result<BTreeMap<String, Vec<u8>>> {
    #[cfg(windows)]
    {
        Ok(BTreeMap::from([(
            shortcut_name(app),
            windows_shortcut(app, applications)?,
        )]))
    }
    #[cfg(target_os = "linux")]
    {
        let wrapper = applications.join(wrapper_name(app));
        Ok(BTreeMap::from([
            (
                shortcut_name(app),
                linux_desktop(app, &wrapper)?.into_bytes(),
            ),
            (wrapper_name(app), linux_wrapper(app)?.into_bytes()),
        ]))
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = (app, applications);
        anyhow::bail!("Unsupported registration platform")
    }
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub(crate) fn atomic_write(path: &Path, bytes: &[u8], executable: bool) -> Result<()> {
    launcher_core::ensure_no_links(path)?;
    let parent = path.parent().context("Registration file has no parent")?;
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    temp.write_all(bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        temp.as_file()
            .set_permissions(fs::Permissions::from_mode(if executable {
                0o700
            } else {
                0o644
            }))?;
    }
    #[cfg(not(unix))]
    let _ = executable;
    temp.as_file().sync_all()?;
    temp.persist(path).map_err(|error| error.error)?;
    #[cfg(unix)]
    fs::File::open(parent)?.sync_all()?;
    Ok(())
}

fn path_text(path: &Path) -> Result<&str> {
    let text = path
        .to_str()
        .context("Native application paths must be valid Unicode")?;
    ensure!(
        !text.chars().any(char::is_control),
        "Native application paths cannot contain control characters"
    );
    Ok(text)
}

#[cfg(any(target_os = "linux", test))]
fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

#[cfg(target_os = "linux")]
fn linux_wrapper(app: &NativeApp) -> Result<String> {
    let directory = app
        .executable
        .parent()
        .context("Executable has no parent")?;
    Ok(format!(
        "#!/bin/sh\n# CMLauncher managed CMZ Redux launcher, schema 1.\nLD_LIBRARY_PATH={}\"${{LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}}\"\nexport LD_LIBRARY_PATH\nCDPATH= cd {} || exit 1\nexec {} --assets {} --data-dir {}\n",
        shell_quote(path_text(directory)?), shell_quote(path_text(&app.working_directory)?),
        shell_quote(path_text(&app.executable)?), shell_quote(path_text(&app.assets)?), shell_quote(path_text(&app.data)?),
    ))
}

#[cfg(target_os = "linux")]
fn library_path(app: &NativeApp) -> Result<OsString> {
    let mut path = app
        .executable
        .parent()
        .context("Executable has no parent")?
        .as_os_str()
        .to_owned();
    if let Some(existing) = std::env::var_os("LD_LIBRARY_PATH").filter(|s| !s.is_empty()) {
        path.push(":");
        path.push(existing);
    }
    Ok(path)
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn desktop_string(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
        .replace('\t', "\\t")
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn desktop_argument(value: &str) -> String {
    let mut argument = String::from("\"");
    for character in value.chars() {
        if matches!(character, '"' | '`' | '$' | '\\') {
            argument.push('\\');
        }
        if character == '%' {
            argument.push('%');
        }
        argument.push(character);
    }
    argument.push('"');
    desktop_string(&argument)
}

#[cfg(target_os = "linux")]
fn linux_desktop(app: &NativeApp, wrapper: &Path) -> Result<String> {
    let icon = match &app.icon {
        Some(path) => desktop_string(path_text(path)?),
        None => "applications-games".to_owned(),
    };
    Ok(format!(
        "[Desktop Entry]\nVersion=1.0\nType=Application\nName={}\nComment=Play CMZ Redux\nExec={}\nPath={}\nIcon={}\nTerminal=false\nCategories=Game;\nStartupNotify=false\nX-CMLauncher-Owner=cmz-redux-v1\n",
        desktop_string(&app.title), desktop_argument(path_text(wrapper)?), desktop_string(path_text(&app.working_directory)?), icon,
    ))
}

#[cfg(any(windows, test))]
fn windows_argument(value: &str) -> String {
    let mut result = String::from("\"");
    let mut slashes = 0;
    for character in value.chars() {
        if character == '\\' {
            slashes += 1;
            continue;
        }
        if character == '"' {
            result.extend(std::iter::repeat_n('\\', slashes * 2 + 1));
        } else {
            result.extend(std::iter::repeat_n('\\', slashes));
        }
        slashes = 0;
        result.push(character);
    }
    result.extend(std::iter::repeat_n('\\', slashes * 2));
    result.push('"');
    result
}

#[cfg(windows)]
fn windows_shortcut(app: &NativeApp, applications: &Path) -> Result<Vec<u8>> {
    let temp = tempfile::Builder::new()
        .prefix(".cmlauncher-")
        .suffix(".lnk")
        .tempfile_in(applications)?;
    let payload = serde_json::json!({
        "shortcut": temp.path(), "target": app.executable,
        "arguments": format!("--assets {} --data-dir {}", windows_argument(path_text(&app.assets)?), windows_argument(path_text(&app.data)?)),
        "working_directory": app.working_directory,
        "icon": app.icon.as_ref().unwrap_or(&app.executable),
    });
    let script = r#"$ErrorActionPreference='Stop'; [Console]::InputEncoding=[Text.UTF8Encoding]::new($false); $p=[Console]::In.ReadToEnd()|ConvertFrom-Json; $s=New-Object -ComObject WScript.Shell; $l=$s.CreateShortcut($p.shortcut); $l.TargetPath=$p.target; $l.Arguments=$p.arguments; $l.WorkingDirectory=$p.working_directory; $l.Description='CMZ Redux (CMLauncher managed shortcut)'; $l.IconLocation=$p.icon+',0'; $l.Save(); [Runtime.InteropServices.Marshal]::FinalReleaseComObject($l)|Out-Null; [Runtime.InteropServices.Marshal]::FinalReleaseComObject($s)|Out-Null"#;
    powershell_json(script, &payload)?;
    Ok(fs::read(temp.path())?)
}

#[cfg(windows)]
pub(crate) fn powershell_json(script: &str, payload: &serde_json::Value) -> Result<Vec<u8>> {
    use std::os::windows::process::CommandExt;
    let system =
        PathBuf::from(std::env::var_os("SystemRoot").context("SystemRoot is unavailable")?);
    let executable = system.join("System32/WindowsPowerShell/v1.0/powershell.exe");
    let mut process = Command::new(executable)
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .creation_flags(0x08000000)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("Could not start the Windows shortcut service")?;
    process
        .stdin
        .take()
        .context("Shortcut service input is unavailable")?
        .write_all(&serde_json::to_vec(payload)?)?;
    let output = process.wait_with_output()?;
    ensure!(
        output.status.success(),
        "Windows shortcut creation failed: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(output.stdout)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};
    fn fixture() -> (PathBuf, NativeApp) {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let base = std::env::var_os("CM_LAUNCHER_TEST_ROOT")
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::temp_dir().join("cmlauncher-tests"));
        let root = base.join(format!(
            "registration-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let runtime = root.join("runtime with 'apostrophe % and $cash");
        let assets = root.join("prepared assets");
        fs::create_dir_all(&runtime).unwrap();
        fs::create_dir_all(&assets).unwrap();
        let executable = runtime.join(if cfg!(windows) {
            "CMZ-Redux.exe"
        } else {
            "CMZ-Redux"
        });
        fs::write(&executable, b"fixture-not-a-game").unwrap();
        let app = NativeApp {
            id: APP_ID.into(),
            title: APP_TITLE.into(),
            executable,
            assets,
            data: root.join("save data"),
            working_directory: runtime,
            icon: None,
        };
        (root, app)
    }

    #[test]
    fn quoting_preserves_windows_and_desktop_arguments() {
        assert_eq!(
            windows_argument(r#"C:\assets with spaces\"#),
            r#""C:\assets with spaces\\""#
        );
        assert_eq!(windows_argument("a\"b"), "\"a\\\"b\"");
        assert_eq!(shell_quote("a'b"), "'a'\\''b'");
        let escaped = desktop_argument("/a %f/$x/`q`/\"quote\"/\\back");
        assert!(escaped.contains("%%f"));
        assert!(escaped.contains("\\\\$x"));
        assert!(escaped.contains("\\\\\\\\back"));
        assert!(!escaped.contains('\n'));
    }

    #[test]
    fn registration_is_idempotent_repairs_missing_entry_and_refuses_modified_entry() {
        let (root, app) = fixture();
        let profile = root.join("isolated applications");
        let first = register_in(&app, &profile).unwrap();
        assert!(first.changed && first.shortcut.is_file());
        assert!(!register_in(&app, &profile).unwrap().changed);
        fs::remove_file(&first.shortcut).unwrap();
        assert!(register_in(&app, &profile).unwrap().changed);
        fs::write(&first.shortcut, b"unrelated replacement").unwrap();
        assert!(register_in(&app, &profile).is_err());
        assert_eq!(fs::read(first.shortcut).unwrap(), b"unrelated replacement");
    }

    #[test]
    fn registration_refuses_an_existing_unowned_entry() {
        let (root, app) = fixture();
        let profile = root.join("isolated applications");
        fs::create_dir(&profile).unwrap();
        let path = profile.join(shortcut_name(&app));
        fs::write(&path, b"unrelated application").unwrap();
        assert!(register_in(&app, &profile).is_err());
        assert_eq!(fs::read(path).unwrap(), b"unrelated application");
        assert!(!profile.join(RECORD_FILE).exists());
    }

    #[test]
    fn each_installation_keeps_its_own_shortcut_after_version_changes() {
        let (root, default) = fixture();
        let applications = root.join("applications");
        let first = register_in(&default, &applications).unwrap();
        let mut second = default.clone();
        second.id = "cmz-redux-slot-test".into();
        second.title = "CMZ Redux - My saved world".into();
        second.data = root.join("second world");
        let other = register_in(&second, &applications).unwrap();
        assert_ne!(first.shortcut, other.shortcut);
        let first_bytes = fs::read(&first.shortcut).unwrap();
        let other_exe = root.join("other-version");
        fs::write(&other_exe, b"another version").unwrap();
        second.executable = other_exe;
        let switched = register_in(&second, &applications).unwrap();
        assert!(switched.changed);
        assert_eq!(other.shortcut, switched.shortcut);
        assert_eq!(first_bytes, fs::read(first.shortcut).unwrap());
    }

    #[test]
    fn interrupted_repair_and_changed_installation_are_recoverable() {
        let (root, mut app) = fixture();
        let profile = root.join("isolated applications");
        register_in(&app, &profile).unwrap();
        let record_path = profile.join(RECORD_FILE);
        let mut pending: Ownership =
            serde_json::from_slice(&fs::read(&record_path).unwrap()).unwrap();
        // Simulate a durable pending record before replacement of the old files.
        for hashes in pending.files.values_mut() {
            hashes.push("interrupted-new-generation".into());
        }
        fs::write(&record_path, serde_json::to_vec(&pending).unwrap()).unwrap();
        assert!(register_in(&app, &profile).unwrap().changed);
        assert!(!register_in(&app, &profile).unwrap().changed);
        app.data = root.join("second installation data");
        assert!(register_in(&app, &profile).unwrap().changed);
        let final_record: Ownership =
            serde_json::from_slice(&fs::read(record_path).unwrap()).unwrap();
        assert_eq!(final_record.descriptor, app.descriptor_digest().unwrap());
        assert!(final_record.files.values().all(|hashes| hashes.len() == 1));
        assert!(!register_in(&app, &profile).unwrap().changed);
    }

    #[cfg(windows)]
    #[test]
    fn windows_shortcut_targets_game_with_exact_assets_data_and_runtime_paths() {
        let (root, app) = fixture();
        let registration = register_in(&app, &root.join("isolated Start Menu")).unwrap();
        let script = r#"$ErrorActionPreference='Stop'; [Console]::InputEncoding=[Text.UTF8Encoding]::new($false); [Console]::OutputEncoding=[Text.UTF8Encoding]::new($false); $p=[Console]::In.ReadToEnd()|ConvertFrom-Json; $s=New-Object -ComObject WScript.Shell; $l=$s.CreateShortcut($p.path); @{target=$l.TargetPath;arguments=$l.Arguments;working_directory=$l.WorkingDirectory}|ConvertTo-Json -Compress"#;
        let value: serde_json::Value = serde_json::from_slice(
            &powershell_json(script, &serde_json::json!({"path":registration.shortcut})).unwrap(),
        )
        .unwrap();
        assert_eq!(
            fs::canonicalize(PathBuf::from(value["target"].as_str().unwrap())).unwrap(),
            fs::canonicalize(&app.executable).unwrap()
        );
        assert_eq!(
            value["arguments"],
            format!(
                "--assets {} --data-dir {}",
                windows_argument(path_text(&app.assets).unwrap()),
                windows_argument(path_text(&app.data).unwrap())
            )
        );
        assert_eq!(
            fs::canonicalize(PathBuf::from(value["working_directory"].as_str().unwrap())).unwrap(),
            fs::canonicalize(&app.working_directory).unwrap()
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_registered_wrapper_launches_without_cmlauncher_and_sets_library_path() {
        use std::os::unix::fs::PermissionsExt;
        let (root, app) = fixture();
        let output = root.join("arguments.txt");
        fs::write(
            &app.executable,
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$PWD\" \"$LD_LIBRARY_PATH\" \"$@\" > {}\n",
                shell_quote(path_text(&output).unwrap())
            ),
        )
        .unwrap();
        fs::set_permissions(&app.executable, fs::Permissions::from_mode(0o700)).unwrap();
        let profile = root.join("isolated applications");
        let registration = register_in(&app, &profile).unwrap();
        let desktop = fs::read_to_string(registration.shortcut).unwrap();
        assert!(desktop.contains(&format!(
            "Exec={}",
            desktop_argument(path_text(&profile.join(LINUX_WRAPPER)).unwrap())
        )));
        let status = Command::new(profile.join(LINUX_WRAPPER))
            .env("LD_LIBRARY_PATH", "/inherited/lib")
            .status()
            .unwrap();
        assert!(status.success());
        let arguments = fs::read_to_string(&output).unwrap();
        let lines: Vec<_> = arguments.lines().collect();
        assert_eq!(
            lines,
            [
                path_text(&app.working_directory).unwrap(),
                &format!(
                    "{}:/inherited/lib",
                    path_text(app.executable.parent().unwrap()).unwrap()
                ),
                "--assets",
                path_text(&app.assets).unwrap(),
                "--data-dir",
                path_text(&app.data).unwrap()
            ]
        );
        assert!(!desktop.contains("cmlauncher --"));
        fs::set_permissions(
            profile.join(LINUX_WRAPPER),
            fs::Permissions::from_mode(0o600),
        )
        .unwrap();
        assert!(register_in(&app, &profile).unwrap().changed);
        assert!(executable_permissions_valid(&app, &profile).unwrap());
        assert!(launch(&app, false).unwrap().wait().unwrap().success());
        let direct = fs::read_to_string(output).unwrap();
        let lines: Vec<_> = direct.lines().collect();
        assert_eq!(lines[0], path_text(&app.working_directory).unwrap());
        assert_eq!(
            &lines[2..],
            [
                "--assets",
                path_text(&app.assets).unwrap(),
                "--data-dir",
                path_text(&app.data).unwrap()
            ]
        );
    }
}
