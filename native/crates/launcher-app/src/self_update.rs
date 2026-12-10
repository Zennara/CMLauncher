//! A stable shortcut enters the original executable. It dispatches to a complete,
//! verified native bundle selected by an atomic receipt beside that executable.
use crate::release_version::{parse as parse_version, Version};
use anyhow::{bail, ensure, Context, Result};
use fs2::FileExt;
use launcher_core::{atomic_json, create_safe_dir, ensure_no_links};
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    env,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Component, Path, PathBuf},
    process::Command,
    sync::OnceLock,
    time::Duration,
};

const REPO: &str = "https://github.com/Zennara/CMLauncher";
const API: &str = "https://api.github.com/repos/Zennara/CMLauncher/releases";
const STATE_DIR: &str = ".cmlauncher-updates";
const MAX_PACKAGE: u64 = 512 * 1024 * 1024;
const MAX_EXPANDED: u64 = 2 * 1024 * 1024 * 1024;
/// Release version from `native/VERSION`, without dev build metadata, used for update ordering.
pub(crate) fn current_version() -> &'static str {
    env!("CMLAUNCHER_BASE_VERSION")
}

/// Previews are on by default only when the installed build is itself a pre-release.
pub(crate) fn previews_enabled(saved: Option<bool>) -> bool {
    saved.unwrap_or_else(|| parse_version(current_version()).is_some_and(|v| v.is_prerelease()))
}

#[derive(Clone, Debug)]
pub struct Update {
    pub version: String,
    pub changelog: String,
    pub url: String,
    pub preview: bool,
    asset: Asset,
}

#[derive(Clone, Debug, Deserialize)]
struct Asset {
    name: String,
    size: u64,
    digest: Option<String>,
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    body: Option<String>,
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    assets: Vec<Asset>,
}

fn archive_name() -> Result<&'static str> {
    match (env::consts::OS, env::consts::ARCH) {
        ("windows", "x86_64") => Ok("cmlauncher-native-windows-x64.tar.gz"),
        ("linux", "x86_64") => Ok("cmlauncher-native-linux-x64.tar.gz"),
        _ => bail!("There is no native CMLauncher update package for this platform."),
    }
}

fn digest(asset: &Asset) -> Option<&str> {
    asset
        .digest
        .as_deref()?
        .strip_prefix("sha256:")
        .filter(|s| {
            s.len() == 64
                && s.bytes()
                    .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        })
}

/// Stable skips a release when GitHub marks it pre-release or its tag carries a
/// pre-release suffix, so a missed checkbox cannot push a test build to stable users.
/// Never offers a version at or below the installed one, so switching channels never downgrades.
fn candidate(
    release: Release,
    current: &Version,
    name: &str,
    previews: bool,
) -> Option<(Version, Update)> {
    let (version, update) = compatible(release, name)?;
    (version > *current && (previews || !update.preview)).then_some((version, update))
}

fn compatible(release: Release, name: &str) -> Option<(Version, Update)> {
    if release.draft {
        return None;
    }
    let version = parse_version(&release.tag_name)?;
    let preview = release.prerelease || version.is_prerelease();
    let asset = release
        .assets
        .into_iter()
        .find(|a| a.name == name && a.size > 0 && a.size <= MAX_PACKAGE && digest(a).is_some())?;
    let tag = release.tag_name;
    Some((
        version,
        Update {
            url: format!("{REPO}/releases/tag/{tag}"),
            version: tag,
            changelog: release.body.unwrap_or_default(),
            preview,
            asset,
        },
    ))
}

fn client(timeout: Duration) -> Result<Client> {
    Ok(Client::builder()
        .user_agent("CMLauncher-native-updater/1")
        .https_only(true)
        .connect_timeout(Duration::from_secs(8))
        .timeout(timeout)
        .build()?)
}

fn visit_releases(mut visit: impl FnMut(Release)) -> Result<()> {
    let client = client(Duration::from_secs(20))?;
    for page in 1.. {
        let mut bytes = Vec::new();
        client
            .get(API)
            .query(&[("per_page", 100), ("page", page)])
            .send()?
            .error_for_status()?
            .take(4 * 1024 * 1024 + 1)
            .read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() <= 4 * 1024 * 1024,
            "Oversized CMLauncher release listing"
        );
        let releases: Vec<Release> = serde_json::from_slice(&bytes)?;
        let last = releases.len() < 100;
        releases.into_iter().for_each(&mut visit);
        if last {
            break;
        }
    }
    Ok(())
}

pub fn check(previews: bool) -> Result<Option<Update>> {
    let name = archive_name()?;
    let current = parse_version(current_version()).context("Invalid installed CMLauncher version")?;
    let mut newest = None;
    visit_releases(|release| {
        if let Some((version, update)) = candidate(release, &current, name, previews) {
            if newest.as_ref().is_none_or(|(v, _)| &version > v) {
                newest = Some((version, update));
            }
        }
    })?;
    Ok(newest.map(|(_, update)| update))
}

pub(crate) fn installable_releases() -> Result<Vec<Update>> {
    let name = archive_name()?;
    let mut releases = Vec::new();
    visit_releases(|release| releases.extend(compatible(release, name)))?;
    releases.sort_by(|(a, _), (b, _)| b.cmp(a));
    Ok(releases.into_iter().map(|(_, update)| update).collect())
}

fn launcher() -> &'static str {
    if cfg!(windows) {
        "cmlauncher.exe"
    } else {
        "cmlauncher"
    }
}
fn helper() -> &'static str {
    if cfg!(windows) {
        "SteamHelper.exe"
    } else {
        "SteamHelper"
    }
}

fn slot(name: &str) -> bool {
    name.strip_prefix("bundle-").is_some_and(|s| {
        s.len() == 64
            && s.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

fn state_dir(exe: &Path) -> Result<PathBuf> {
    let parent = exe.parent().context("CMLauncher executable directory")?;
    if parent
        .file_name()
        .and_then(|s| s.to_str())
        .is_some_and(slot)
    {
        if let Some(base) = parent.parent().filter(|p| p.ends_with(STATE_DIR)) {
            return Ok(base.to_path_buf());
        }
    }
    Ok(parent.join(STATE_DIR))
}

#[derive(Serialize, Deserialize)]
struct Active {
    version: String,
    bundle: String,
    previous: Option<String>,
}

impl Active {
    fn satisfies(&self, state: &Path, offered: &str) -> bool {
        let path = state.join(&self.bundle).join(launcher());
        parse_version(&self.version) >= parse_version(offered)
            && ensure_no_links(&path).is_ok()
            && path.is_file()
    }
}

fn receipt(state: &Path) -> Result<Option<Active>> {
    let path = state.join("active.json");
    ensure_no_links(&path)?;
    let mut file = match File::open(&path) {
        Ok(file) => file,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err.into()),
    };
    ensure!(
        file.metadata()?.len() <= 4096,
        "Oversized CMLauncher update receipt"
    );
    let mut bytes = Vec::new();
    Read::by_ref(&mut file).take(4097).read_to_end(&mut bytes)?;
    let active: Active = serde_json::from_slice(&bytes)?;
    ensure!(
        slot(&active.bundle) && active.previous.as_deref().is_none_or(slot),
        "Invalid CMLauncher update receipt"
    );
    Ok(Some(active))
}

pub(crate) fn installed_update_version(root: &Path) -> Option<String> {
    let active = receipt(&root.join(STATE_DIR)).ok()??;
    parse_version(&active.version)?;
    Some(active.version)
}

fn pkg_path(relative: &Path) -> bool {
    let mut parts = relative.components();
    let Some(Component::Normal(first)) = parts.next() else {
        return false;
    };
    let Some(first) = first.to_str() else {
        return false;
    };
    let nested = matches!(first, "steam-helper" | "third-party-rust");
    if !nested && ![launcher(), "README.md", "THIRD-PARTY.md", "VALIDATION.md"].contains(&first) {
        return false;
    }
    let Some(component) = parts.next() else {
        return !nested;
    };
    nested
        && std::iter::once(component)
            .chain(parts)
            .all(|part| match part {
                Component::Normal(name) => name.to_str().is_some_and(safe_component),
                _ => false,
            })
}

fn safe_component(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or("").to_ascii_uppercase();
    let device = matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || ["COM", "LPT"].iter().any(|p| {
        stem.strip_prefix(p).is_some_and(|s| {
            matches!(
                s,
                "1" | "2"
                    | "3"
                    | "4"
                    | "5"
                    | "6"
                    | "7"
                    | "8"
                    | "9"
                    | "\u{b9}"
                    | "\u{b2}"
                    | "\u{b3}"
            )
        })
    });
    !device
        && !name.ends_with([' ', '.'])
        && !name
            .chars()
            .any(|c| c.is_control() || r#"<>:"\|?*"#.contains(c))
}

fn extract(archive: &mut File, dir: &Path) -> Result<()> {
    use std::io::Seek;
    archive.rewind()?;
    let reader = flate2::read::GzDecoder::new(archive).take(MAX_EXPANDED + 1);
    let mut tar = tar::Archive::new(reader);
    let mut expanded = 0_u64;
    for (index, entry) in tar.entries()?.enumerate() {
        let mut entry = entry?;
        let relative = entry.path()?.into_owned();
        ensure!(
            index < 24_000 && entry.header().entry_type().is_file() && pkg_path(&relative),
            "Unexpected file in native update: {}",
            relative.display()
        );
        expanded = expanded
            .checked_add(entry.size())
            .context("Oversized update")?;
        ensure!(expanded <= MAX_EXPANDED, "Oversized native update");
        let dest = dir.join(relative);
        create_safe_dir(dest.parent().context("Bundle parent")?)?;
        let mut out = File::options().create_new(true).write(true).open(&dest)?;
        ensure!(
            io::copy(&mut entry, &mut out)? == entry.size(),
            "Truncated native update"
        );
        out.sync_all()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = if entry.header().mode()? & 0o111 != 0 {
                0o755
            } else {
                0o644
            };
            fs::set_permissions(&dest, fs::Permissions::from_mode(mode))?;
        }
    }
    ensure!(
        tar.into_inner().limit() > 0,
        "Oversized native update archive"
    );
    ensure!(
        dir.join(launcher()).is_file() && dir.join("steam-helper").join(helper()).is_file(),
        "Native update is missing CMLauncher or its Steam helper"
    );
    Ok(())
}

fn receive(
    mut src: impl Read,
    dest: &mut File,
    update: &Update,
    progress: &mut impl FnMut(u64, u64),
) -> Result<()> {
    let total = update.asset.size;
    let mut buf = [0; 65536];
    let mut received = 0;
    let mut hash = Sha256::new();
    loop {
        let n = src.read(&mut buf)?;
        if n == 0 {
            break;
        }
        received += n as u64;
        ensure!(
            received <= total,
            "CMLauncher update exceeds the published size"
        );
        hash.update(&buf[..n]);
        dest.write_all(&buf[..n])?;
        progress(received, total);
    }
    ensure!(
        received == total
            && Some(format!("{:x}", hash.finalize()).as_str()) == digest(&update.asset),
        "CMLauncher update failed the GitHub SHA-256 or size check"
    );
    Ok(())
}

fn lock_file(path: &Path) -> Result<File> {
    ensure_no_links(path)?;
    Ok(File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?)
}

// A running version holds a shared lock so another CMLauncher cannot prune it.
static RUNNING: OnceLock<File> = OnceLock::new();

fn prune(state: &Path, active: &Active) {
    let Ok(entries) = fs::read_dir(state) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !slot(name)
            || name == active.bundle
            || Some(name) == active.previous.as_deref()
            || ensure_no_links(&path.join("in-use.lock")).is_err()
            || !path.join("in-use.lock").is_file()
        {
            continue;
        }
        let Ok(lease) = lock_file(&path.join("in-use.lock")) else {
            continue;
        };
        if FileExt::try_lock_exclusive(&lease).is_err() {
            continue;
        }
        // All activation and pruning takes place under the installation-wide lock.
        drop(lease);
        let _ = fs::remove_dir_all(path);
    }
}

pub fn stage_and_restart(update: &Update, mut progress: impl FnMut(u64, u64)) -> Result<()> {
    let exe = env::current_exe()?;
    let state = state_dir(&exe)?;
    let base = state.parent().context("CMLauncher installation")?;
    ensure!(base.join(launcher()).is_file() && base.join("steam-helper").join(helper()).is_file(), "Install this update from a packaged CMLauncher installation. The GitHub release also provides the native download.");
    create_safe_dir(&state)
        .context("The CMLauncher installation must be writable to install an update")?;
    let lock = lock_file(&state.join("update.lock"))?;
    FileExt::try_lock_exclusive(&lock).context("Another CMLauncher is installing an update")?;
    let active = receipt(&state)?;
    // A second launcher may already have activated this version or a newer one.
    if active
        .as_ref()
        .is_some_and(|a| a.satisfies(&state, &update.version))
    {
        return Ok(());
    }
    let name = format!(
        "bundle-{}",
        digest(&update.asset).context("Missing GitHub digest")?
    );
    let target = state.join(&name);
    ensure_no_links(&target)?;
    if !target.exists() {
        let stage = tempfile::Builder::new()
            .prefix("stage-")
            .tempdir_in(&state)?;
        download_package(update, stage.path(), &mut progress)?;
        // Only directories with our lease file are owned by the updater.
        drop(lock_file(&stage.path().join("in-use.lock"))?);
        fs::rename(stage.path(), &target)?;
    } else {
        validate_binary(&target, &update.version)?;
    }
    if active.as_ref().is_some_and(|a| a.bundle == name) {
        return Ok(());
    }
    let active = Active {
        version: update.version.clone(),
        bundle: name,
        previous: active.map(|a| a.bundle),
    };
    atomic_json(&state.join("active.json"), &active)?;
    prune(&state, &active);
    Ok(())
}

pub(crate) fn download_package(
    update: &Update,
    directory: &Path,
    mut progress: impl FnMut(u64, u64),
) -> Result<()> {
    let mut archive = tempfile::tempfile()?;
    let url = format!("{REPO}/releases/download/{}/{}", update.version, archive_name()?);
    let response = client(Duration::from_secs(600))?.get(url).send()?.error_for_status()?;
    receive(response, &mut archive, update, &mut progress)?;
    extract(&mut archive, directory)?;
    validate_binary(directory, &update.version)
}

fn validate_binary(dir: &Path, version: &str) -> Result<()> {
    ensure_no_links(&dir.join(launcher()))?;
    ensure_no_links(&dir.join("steam-helper").join(helper()))?;
    ensure!(
        dir.join("steam-helper").join(helper()).is_file(),
        "The update is missing its Steam helper"
    );
    let output = Command::new(dir.join(launcher()))
        .arg("--cmlauncher-bundle-version")
        .output()
        .context("The updated CMLauncher executable could not start")?;
    let reported = String::from_utf8(output.stdout)?;
    ensure!(
        output.status.success()
            && parse_version(reported.trim()).is_some_and(|v| Some(v) == parse_version(version)),
        "The downloaded CMLauncher executable does not match its release version"
    );
    Ok(())
}

pub fn run_pending() -> Result<bool> {
    if env::args_os()
        .nth(1)
        .is_some_and(|v| v == "--cmlauncher-bundle-version")
    {
        println!("{}", current_version());
        return Ok(true);
    }
    let exe = env::current_exe()?;
    let state = state_dir(&exe)?;
    // A damaged receipt or a user-removed bundle must leave the original shortcut usable.
    let Ok(Some(active)) = receipt(&state) else {
        return Ok(false);
    };
    let target = state.join(active.bundle).join(launcher());
    if target == exe {
        if RUNNING.get().is_none() {
            let lease = lock_file(&target.with_file_name("in-use.lock"))?;
            FileExt::lock_shared(&lease)?;
            let _ = RUNNING.set(lease);
        }
        return Ok(false);
    }
    if ensure_no_links(&target).is_err() || !target.is_file() {
        return Ok(false);
    }
    let mut next = Command::new(target);
    next.args(env::args_os().skip(1));
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let _error = next.exec();
        Ok(false)
    }
    #[cfg(not(unix))]
    {
        Ok(next.spawn().is_ok())
    }
}

#[cfg(test)]
mod tests;
