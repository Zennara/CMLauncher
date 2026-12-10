use anyhow::{bail, ensure, Context, Result};
use fs2::FileExt;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Debug)]
pub(super) struct Profile {
    pub root: PathBuf,
    pub config: PathBuf,
    pub label: String,
}

pub(super) struct Options {
    profiles: Vec<Profile>,
    selected: Option<usize>,
    enabled: bool,
    running: bool,
    restart: bool,
}

impl Options {
    pub(super) fn new(steam_only: bool) -> Result<Self> {
        let profiles = profiles();
        let selected = (profiles.len() == 1).then_some(0);
        let enabled = steam_only || (cfg!(target_os = "linux") && selected.is_some());
        Ok(Self {
            profiles,
            selected,
            enabled,
            running: running()?,
            restart: false,
        })
    }

    pub(super) fn show(&mut self, ui: &mut eframe::egui::Ui, steam_only: bool) {
        if !steam_only {
            ui.checkbox(&mut self.enabled, "Add CMLauncher to Steam");
        }
        if !self.enabled {
            return;
        }
        eframe::egui::ComboBox::from_id_salt("steam-profile")
            .selected_text(
                self.selected
                    .map(|i| self.profiles[i].label.as_str())
                    .unwrap_or("Choose your Steam account"),
            )
            .show_ui(ui, |ui| {
                for (index, profile) in self.profiles.iter().enumerate() {
                    ui.selectable_value(&mut self.selected, Some(index), &profile.label);
                }
            });
        if self.profiles.is_empty() {
            ui.label(
                "Sign in to Steam once, then reopen setup to create its Gaming Mode shortcut.",
            );
        }
        if self.running {
            ui.label("Steam is running. Save and close any games before allowing a restart.");
            ui.checkbox(
                &mut self.restart,
                "Allow Steam to close and restart for shortcut setup",
            );
        }
    }

    pub(super) fn selection(&self) -> Option<(Profile, bool)> {
        if !self.enabled {
            return None;
        }
        Some((self.profiles.get(self.selected?)?.clone(), self.restart))
    }

    pub(super) fn ready(&self) -> bool {
        !self.enabled || (self.selected.is_some() && (!self.running || self.restart))
    }

    pub(super) fn refresh_running(&mut self) {
        self.running = running().unwrap_or(true);
    }
}

pub(super) fn profiles() -> Vec<Profile> {
    let mut profiles = Vec::new();
    for root in launcher_core::steam_roots() {
        let Ok(users) = fs::read_dir(root.join("userdata")) else {
            continue;
        };
        for entry in users.flatten() {
            let id = entry.file_name().to_string_lossy().into_owned();
            if id != "0" && id.bytes().all(|c| c.is_ascii_digit()) && entry.path().is_dir() {
                profiles.push(Profile {
                    label: format!("Steam account {id} ({})", root.display()),
                    config: entry.path().join("config"),
                    root: root.clone(),
                });
            }
        }
    }
    profiles.sort_by(|a, b| a.config.cmp(&b.config));
    profiles
}

pub(super) fn hidden(command: &mut Command) -> &mut Command {
    command.stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    command
}

pub(super) fn running() -> Result<bool> {
    #[cfg(windows)]
    {
        let output = hidden(Command::new("tasklist.exe").args([
            "/FI",
            "IMAGENAME eq steam.exe",
            "/FO",
            "CSV",
            "/NH",
        ]))
        .output()
        .context("Check whether Steam is running")?;
        ensure!(
            output.status.success(),
            "Could not check whether Steam is running."
        );
        Ok(String::from_utf8_lossy(&output.stdout)
            .to_ascii_lowercase()
            .contains("\"steam.exe\""))
    }
    #[cfg(target_os = "linux")]
    {
        for entry in fs::read_dir("/proc")?.flatten() {
            let name = entry.file_name();
            if name.to_string_lossy().bytes().all(|c| c.is_ascii_digit()) {
                if let Ok(comm) = fs::read_to_string(entry.path().join("comm")) {
                    if comm.trim() == "steam" {
                        return Ok(true);
                    }
                }
            }
        }
        Ok(false)
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    bail!("Steam setup supports Windows and Linux.")
}

fn command(profile: &Profile) -> Command {
    #[cfg(windows)]
    {
        Command::new(profile.root.join("steam.exe"))
    }
    #[cfg(not(windows))]
    {
        if profile
            .root
            .to_string_lossy()
            .contains("/com.valvesoftware.Steam/")
        {
            let mut command = Command::new("flatpak");
            command.args(["run", "com.valvesoftware.Steam"]);
            command
        } else {
            Command::new("steam")
        }
    }
}

/// The caller must collect permission before requesting a Steam restart.
pub(super) fn add(profile: &Profile, executable: &Path, restart_allowed: bool) -> Result<()> {
    let was_running = running()?;
    if was_running {
        ensure!(
            restart_allowed,
            "Close Steam first, or allow the installer to restart it."
        );
        hidden(command(profile).arg("-shutdown"))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .context("Ask Steam to shut down")?;
        let deadline = Instant::now() + Duration::from_secs(60);
        while running()? {
            ensure!(
                Instant::now() < deadline,
                "Steam is still running. Close it and try again. Your shortcuts were left intact."
            );
            thread::sleep(Duration::from_millis(250));
        }
    }
    let result = write_shortcut(profile, executable);
    // Even an unsuccessful shortcut write should return a previously running Steam client.
    let restarted = if was_running {
        hidden(&mut command(profile))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map(|_| ())
            .context("Restart Steam")
    } else {
        Ok(())
    };
    result?;
    restarted
}

fn write_shortcut(profile: &Profile, executable: &Path) -> Result<()> {
    launcher_core::create_safe_dir(&profile.config)?;
    let lock_path = profile.config.join(".cmlauncher-shortcuts.lock");
    launcher_core::ensure_no_links(&lock_path)?;
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(lock_path)?;
    lock.try_lock_exclusive()
        .context("Another CMLauncher Steam setup is in progress")?;
    let path = profile.config.join("shortcuts.vdf");
    launcher_core::ensure_no_links(&path)?;
    ensure!(!running()?, "Steam reopened. Close it and try again.");
    let before = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(error) => return Err(error.into()),
    };
    let after = update(&before, executable)?;
    if before == after {
        return Ok(());
    }
    if !before.is_empty() {
        let digest = format!("{:x}", Sha256::digest(&before));
        let backup = profile
            .config
            .join(format!("shortcuts.vdf.cmlauncher-{}.bak", &digest[..16]));
        launcher_core::ensure_no_links(&backup)?;
        if backup.exists() {
            ensure!(
                fs::read(&backup)? == before,
                "The existing Steam shortcut backup does not match."
            );
        } else {
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(backup)?;
            file.write_all(&before)?;
            file.sync_all()?;
        }
    }
    let mut pending = tempfile::NamedTempFile::new_in(&profile.config)?;
    pending.write_all(&after)?;
    pending.as_file().sync_all()?;
    ensure!(!running()?, "Steam reopened. Close it and try again.");
    let current = fs::read(&path).or_else(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            Ok(Vec::new())
        } else {
            Err(e)
        }
    })?;
    ensure!(
        current == before,
        "Steam shortcuts changed during setup. Try again."
    );
    pending.persist(&path).map_err(|e| e.error)?;
    Ok(())
}

#[derive(Clone, Debug, PartialEq)]
struct Entry {
    kind: u8,
    key: Vec<u8>,
    value: Value,
}
#[derive(Clone, Debug, PartialEq)]
enum Value {
    Object(Vec<Entry>),
    Bytes(Vec<u8>),
}

fn take<'a>(bytes: &mut &'a [u8], count: usize) -> Result<&'a [u8]> {
    ensure!(
        bytes.len() >= count,
        "Steam shortcuts are truncated. The original file was kept."
    );
    let (head, tail) = bytes.split_at(count);
    *bytes = tail;
    Ok(head)
}

fn string(bytes: &mut &[u8], wide: bool) -> Result<Vec<u8>> {
    let count = if wide {
        bytes
            .chunks_exact(2)
            .position(|pair| pair == [0, 0])
            .map(|n| n * 2 + 2)
    } else {
        bytes.iter().position(|&c| c == 0).map(|n| n + 1)
    };
    Ok(take(
        bytes,
        count.context("Steam shortcuts contain an unterminated string")?,
    )?
    .to_vec())
}

fn parse(bytes: &mut &[u8], depth: usize) -> Result<Vec<Entry>> {
    ensure!(depth < 64, "Steam shortcuts are nested too deeply.");
    let mut entries = Vec::new();
    loop {
        let kind = take(bytes, 1)?[0];
        if kind == 8 {
            return Ok(entries);
        }
        let key = string(bytes, false)?;
        let value = match kind {
            0 => Value::Object(parse(bytes, depth + 1)?),
            1 | 5 => Value::Bytes(string(bytes, kind == 5)?),
            2 | 3 | 4 | 6 => Value::Bytes(take(bytes, 4)?.to_vec()),
            7 | 10 => Value::Bytes(take(bytes, 8)?.to_vec()),
            _ => bail!(
                "Steam shortcuts use an unsupported field type {kind}. The original file was kept."
            ),
        };
        entries.push(Entry { kind, key, value });
    }
}

fn encode(entries: &[Entry], out: &mut Vec<u8>) {
    for entry in entries {
        out.push(entry.kind);
        out.extend(&entry.key);
        match &entry.value {
            Value::Object(children) => encode(children, out),
            Value::Bytes(value) => out.extend(value),
        }
    }
    out.push(8);
}

fn text(key: &str, value: &str) -> Entry {
    Entry {
        kind: 1,
        key: format!("{key}\0").into_bytes(),
        value: Value::Bytes(format!("{value}\0").into_bytes()),
    }
}
fn number(key: &str, value: u32) -> Entry {
    Entry {
        kind: 2,
        key: format!("{key}\0").into_bytes(),
        value: Value::Bytes(value.to_le_bytes().to_vec()),
    }
}
fn field<'a>(entries: &'a [Entry], key: &[u8]) -> Option<&'a [u8]> {
    entries.iter().find_map(|entry| match &entry.value {
        Value::Bytes(value) if entry.key == key => Some(value.as_slice()),
        _ => None,
    })
}

fn update(before: &[u8], executable: &Path) -> Result<Vec<u8>> {
    ensure!(
        before.len() <= 32 * 1024 * 1024,
        "Steam shortcuts exceed the supported file size."
    );
    let executable = executable
        .to_str()
        .context("Steam shortcut path is not valid Unicode")?;
    ensure!(
        !executable.contains(['\0', '"', '\n', '\r']),
        "Steam shortcut path contains unsupported characters."
    );
    let quoted = format!("\"{executable}\"");
    let mut document = if before.is_empty() {
        vec![Entry {
            kind: 0,
            key: b"shortcuts\0".to_vec(),
            value: Value::Object(Vec::new()),
        }]
    } else {
        let mut remaining = before;
        let entries = parse(&mut remaining, 0)?;
        ensure!(
            remaining.is_empty(),
            "Steam shortcuts contain trailing data. The original file was kept."
        );
        entries
    };
    ensure!(
        document
            .iter()
            .filter(|entry| entry.key == b"shortcuts\0")
            .count()
            == 1,
        "Steam shortcuts have an unexpected structure. The original file was kept."
    );
    let entry = document
        .iter_mut()
        .find(|entry| entry.key == b"shortcuts\0")
        .unwrap();
    let Value::Object(shortcuts) = &mut entry.value else {
        bail!("Steam shortcuts are not a dictionary")
    };
    let exe = format!("{quoted}\0");
    if shortcuts.iter().any(|entry| match &entry.value {
        Value::Object(fields) => {
            field(fields, b"appname\0") == Some(b"CMLauncher\0".as_slice())
                && field(fields, b"Exe\0") == Some(exe.as_bytes())
        }
        _ => false,
    }) {
        return Ok(before.to_vec());
    }
    let appid = crc32fast::hash(format!("{quoted}CMLauncher").as_bytes()) | 0x80000000;
    ensure!(
        !shortcuts.iter().any(|entry| match &entry.value {
            Value::Object(fields) =>
                field(fields, b"appid\0") == Some(appid.to_le_bytes().as_slice()),
            _ => false,
        }),
        "Steam shortcut ID collision. The original file was kept."
    );
    let next = shortcuts
        .iter()
        .filter_map(|entry| {
            std::str::from_utf8(&entry.key[..entry.key.len() - 1])
                .ok()?
                .parse::<u32>()
                .ok()
        })
        .max()
        .map_or(Some(0), |n| n.checked_add(1))
        .context("Steam shortcut index overflow")?;
    let directory = Path::new(executable)
        .parent()
        .context("Launcher has no parent directory")?
        .to_str()
        .context("Launcher directory is not valid Unicode")?;
    let mut fields = vec![
        number("appid", appid),
        text("appname", "CMLauncher"),
        text("Exe", &quoted),
        text("StartDir", &format!("\"{directory}\"")),
        text("icon", ""),
        text("ShortcutPath", ""),
        text("LaunchOptions", "--fullscreen"),
        number("IsHidden", 0),
        number("AllowDesktopConfig", 1),
        number("AllowOverlay", 1),
        number("OpenVR", 0),
        number("Devkit", 0),
        text("DevkitGameID", ""),
        number("DevkitOverrideAppID", 0),
        number("LastPlayTime", 0),
        text("FlatpakAppID", ""),
    ];
    fields.push(Entry {
        kind: 0,
        key: b"tags\0".to_vec(),
        value: Value::Object(Vec::new()),
    });
    shortcuts.push(Entry {
        kind: 0,
        key: format!("{next}\0").into_bytes(),
        value: Value::Object(fields),
    });
    let mut out = Vec::new();
    encode(&document, &mut out);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appending_preserves_existing_fields_and_repeated_setup_is_idempotent() {
        let original = vec![Entry {
            kind: 0,
            key: b"shortcuts\0".to_vec(),
            value: Value::Object(vec![Entry {
                kind: 0,
                key: b"7\0".to_vec(),
                value: Value::Object(vec![
                    text("appname", "Other app"),
                    text("Exe", "\"/other\""),
                    Entry {
                        kind: 7,
                        key: b"future\0".to_vec(),
                        value: Value::Bytes(vec![255; 8]),
                    },
                ]),
            }]),
        }];
        let mut before = Vec::new();
        encode(&original, &mut before);
        let path = Path::new("/home/example/My Apps/CMLauncher/cmlauncher");
        let after = update(&before, path).unwrap();
        let parsed = parse(&mut after.as_slice(), 0).unwrap();
        let Value::Object(entries) = &parsed[0].value else {
            panic!()
        };
        let Value::Object(old) = &original[0].value else {
            panic!()
        };
        assert_eq!(entries[0], old[0]);
        assert_eq!(entries[1].key, b"8\0");
        assert_eq!(update(&after, path).unwrap(), after);
    }

    #[test]
    fn every_truncated_document_is_rejected_before_a_write() {
        let after = update(&[], Path::new("/home/example/cmlauncher")).unwrap();
        for end in 1..after.len() {
            assert!(
                update(&after[..end], Path::new("/new/cmlauncher")).is_err(),
                "{end}"
            );
        }
        assert!(update(&[0, b'x', 0, 8, 8], Path::new("/new/cmlauncher")).is_err());
    }
}
