//! Binary-only public release acquisition. No archives, source assets, or Data writes.
use anyhow::{bail, ensure, Context, Result};
use launcher_core::{atomic_json, ensure_no_links as no_links};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};

#[cfg(test)]
const SOURCE_MANIFEST: &str = "4451772915347819054";
mod feed;
mod reuse;
pub(crate) use feed::resolve;
pub use feed::{
    list_releases, lookup_unavailable, smoke_patch_notes, PatchNote, ReleaseChoice,
    ReleaseTarget,
};
const DOWNLOAD_PREFIX: &str = "https://github.com/Zennara/CMZ-Redux-Releases/releases/download/";
const MAX_FILE: u64 = 1024 * 1024 * 1024;
const DLSS_RUNTIME: &[&str] = &[
    "nvngx_dlss.dll", "NVIDIA-DLSS-LICENSE.txt", "NVIDIA-DLSS-Programming-Guide.pdf",
];
const DLSS_RR_RUNTIME: &[&str] = &["nvngx_dlssd.dll", "NVIDIA-DLSS-RR-Integration-Guide.pdf"];
const XESS_RUNTIME: &[&str] = &["libxess.dll", "Intel-XeSS-LICENSE.txt", "Intel-XeSS-third-party-programs.txt"];
const AMD_FG_RUNTIME: &[&str] = &["amd_fidelityfx_framegeneration_vk.dll", "AMD-FidelityFX-FG-LICENSE.md"];
const LINUX_NGX_RUNTIME: &[&str] = &[
    "libnvidia-ngx-dlss.so.310.9.1", "libnvidia-ngx-dlssd.so.310.9.1",
    "NVIDIA-DLSS-LICENSE.txt", "NVIDIA-DLSS-Programming-Guide.pdf", "NVIDIA-DLSS-RR-Integration-Guide.pdf",
];
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PackageFile {
    pub path: String,
    pub asset_name: String,
    pub size: u64,
    pub sha256: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReleaseMetadata {
    pub schema: u32,
    pub release_tag: String,
    pub platform: String,
    pub source_manifest_id: String,
    pub converter_abi: u32,
    pub asset_format: u32,
    pub files: Vec<PackageFile>,
}
#[derive(Clone, Debug)]
pub struct VerifiedPackage {
    pub directory: PathBuf,
    pub game_executable: PathBuf,
    pub converter_library: PathBuf,
    pub metadata: ReleaseMetadata,
}
#[derive(Clone, Debug)]
pub struct PackageProgress {
    pub phase: String,
    pub completed: u64,
    pub total: u64,
}
#[derive(Deserialize)]
struct Release {
    tag_name: String,
    body: Option<String>,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}
#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    size: u64,
    digest: Option<String>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    directory: String,
    metadata: ReleaseMetadata,
}

pub fn platform() -> Result<&'static str> {
    if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
        Ok("windows-x86_64")
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        Ok("linux-x86_64")
    } else {
        bail!("CMZ Redux packages support x86-64 Windows and Linux only")
    }
}
fn package_layout(platform: &str, legacy: bool, sdl2: bool) -> Result<Vec<&'static str>> {
    match (platform, legacy) {
        ("windows-x86_64", false) => Ok(vec![
            "CMZ-Redux.exe",
            "cmz_redux_prepare.dll",
            "steam_api64.dll",
            "dxcompiler.dll",
            "DXC-LICENSE-LLVM.txt",
            "DXC-LICENSE-MS.txt",
        ]),
        ("windows-x86_64", true) => Ok(vec![
            "CMZ-Online.exe",
            "cmz_online_prepare.dll",
            "steam_api64.dll",
            "dxcompiler.dll",
            "DXC-LICENSE-LLVM.txt",
            "DXC-LICENSE-MS.txt",
        ]),
        ("linux-x86_64", _) => Ok(vec![
            if legacy { "CMZ-Online" } else { "CMZ-Redux" },
            if legacy { "libcmz_online_prepare.so" } else { "libcmz_redux_prepare.so" },
            "libsteam_api.so",
            "libFAudio.so.0",
            "FAudio-LICENSE.txt",
            if sdl2 { "libSDL2-2.0.so.0" } else { "libSDL3.so.0" },
            if sdl2 { "SDL2-LICENSE.txt" } else { "SDL3-LICENSE.txt" },
            "ffmpeg",
            "FFmpeg-LICENSE.txt",
            "FFmpeg-NOTICE.txt",
        ]),
        _ => bail!("Unsupported Redux package platform"),
    }
}
fn required_matching(m: &ReleaseMetadata) -> Result<Vec<&'static str>> {
    let legacy = match m.platform.as_str() {
        "windows-x86_64" => m.files.iter().any(|f| f.path == "CMZ-Online.exe"),
        "linux-x86_64" => m.files.iter().any(|f| f.path == "CMZ-Online"),
        _ => false,
    };
    // Older Redux releases and every Online release shipped the SDL2 pair.
    // Keep exact-set validation so mixed libraries and licenses are rejected.
    let sdl2 = legacy || m.files.iter().any(|file| file.path == "libSDL2-2.0.so.0");
    package_layout(&m.platform, legacy, sdl2)
}
fn simple_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() < 160
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        && s != "."
        && s != ".."
}
fn hash_valid(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn validate(m: &ReleaseMetadata) -> Result<()> {
    ensure!(
        m.schema == 1 && m.converter_abi == 1 && m.asset_format != 0,
        "Incompatible Redux package schema or converter ABI"
    );
    let manifest = launcher_core::validate_manifest(&m.source_manifest_id)?;
    ensure!(
        m.source_manifest_id == manifest.to_string(),
        "Steam manifest ID must use canonical decimal digits"
    );
    ensure!(simple_name(&m.release_tag), "Invalid release tag");
    let mut names = required_matching(m)?;
    let includes = |group: &[&str]| m.files.iter().any(|file| group.contains(&file.path.as_str()));
    if m.platform == "windows-x86_64" {
        let rr = includes(DLSS_RR_RUNTIME);
        if includes(DLSS_RUNTIME) || rr { names.extend_from_slice(DLSS_RUNTIME); }
        if rr { names.extend_from_slice(DLSS_RR_RUNTIME); }
        if includes(XESS_RUNTIME) { names.extend_from_slice(XESS_RUNTIME); }
        if includes(AMD_FG_RUNTIME) { names.extend_from_slice(AMD_FG_RUNTIME); }
    } else if includes(LINUX_NGX_RUNTIME) {
        names.extend_from_slice(LINUX_NGX_RUNTIME);
    }
    ensure!(
        m.files.len() == names.len(),
        "Redux package must contain exactly the required game, converter, and platform runtime files"
    );
    for name in names {
        let files: Vec<_> = m.files.iter().filter(|f| f.path == name).collect();
        ensure!(
            files.len() == 1,
            "Missing or duplicate allowlisted binary: {name}"
        );
        let f = files[0];
        ensure!(
            f.asset_name == format!("{}-{}", m.platform, name)
                && hash_valid(&f.sha256)
                && f.size > 0
                && f.size <= MAX_FILE,
            "Invalid release binary metadata: {name}"
        );
    }
    Ok(())
}
fn package(directory: PathBuf, metadata: ReleaseMetadata) -> Result<VerifiedPackage> {
    validate(&metadata)?;
    ensure!(
        metadata.platform == platform()?,
        "Redux package is for a different platform"
    );
    let names = required_matching(&metadata)?;
    no_links(&directory)?;
    for f in &metadata.files {
        let p = directory.join(&f.path);
        no_links(&p)?;
        let m = fs::metadata(&p)?;
        ensure!(
            m.is_file() && m.len() == f.size,
            "Missing or incomplete Redux binary: {}",
            f.path
        );
    }
    Ok(VerifiedPackage {
        game_executable: directory.join(names[0]),
        converter_library: directory.join(names[1]),
        directory,
        metadata,
    })
}
fn read_receipt(cache_root: &Path) -> Result<Option<Receipt>> {
    read_receipt_file(&cache_root.join("current.json"))
}

fn read_receipt_file(receipt: &Path) -> Result<Option<Receipt>> {
    no_links(receipt)?;
    if !receipt.exists() {
        return Ok(None);
    }
    let meta = fs::metadata(&receipt)?;
    ensure!(
        meta.is_file() && meta.len() <= 65536,
        "Oversized Redux receipt"
    );
    let r: Receipt = serde_json::from_slice(&fs::read(&receipt)?)?;
    ensure!(
        simple_name(&r.directory) && r.directory.starts_with("release-"),
        "Unsafe package receipt directory"
    );
    Ok(Some(r))
}

pub fn installed(cache_root: &Path) -> Result<Option<VerifiedPackage>> {
    installed_runtime(cache_root, None)
}

// The shared download pointer may advance while another installation still
// uses the previous program files. Bind each activated slot to its own bytes.
pub(crate) fn installed_runtime(
    cache_root: &Path,
    runtime: Option<&str>,
) -> Result<Option<VerifiedPackage>> {
    let receipt = if let Some(name) = runtime {
        ensure!(simple_name(name) && name.starts_with("release-"), "Invalid Redux runtime");
        match read_receipt(cache_root) {
            Ok(Some(current)) if current.directory == name => Some(current),
            _ => read_receipt_file(&cache_root.join(format!("{name}.json")))?
                .filter(|archived| archived.directory == name),
        }
    } else {
        read_receipt(cache_root)?
    };
    let Some(r) = receipt else { return Ok(None) };
    Ok(Some(package(cache_root.join(r.directory), r.metadata)?))
}
pub fn verify(p: &VerifiedPackage) -> Result<()> {
    let checked = package(p.directory.clone(), p.metadata.clone())?;
    ensure!(
        p.game_executable == checked.game_executable
            && p.converter_library == checked.converter_library,
        "Package executable path mismatch"
    );
    for f in &p.metadata.files {
        let mut input = File::open(p.directory.join(&f.path))?;
        let mut h = Sha256::new();
        let mut buf = [0u8; 65536];
        loop {
            let n = input.read(&mut buf)?;
            if n == 0 {
                break;
            }
            h.update(&buf[..n]);
        }
        ensure!(
            format!("{:x}", h.finalize()) == f.sha256,
            "Redux binary integrity check failed: {}",
            f.path
        );
    }
    Ok(())
}
fn asset<'a>(release: &'a Release, name: &str) -> Result<&'a Asset> {
    let matches: Vec<_> = release.assets.iter().filter(|a| a.name == name).collect();
    ensure!(
        matches.len() == 1,
        "Public Redux release is missing asset {name}"
    );
    let a = matches[0];
    ensure!(
        a.browser_download_url == format!("{}{}/{}", DOWNLOAD_PREFIX, release.tag_name, name),
        "Unexpected Redux asset URL"
    );
    Ok(a)
}
fn download(
    read: &mut dyn FnMut(&str) -> Result<Box<dyn Read>>,
    a: &Asset,
    output: &mut dyn Write,
    max: u64,
    progress: &mut dyn FnMut(PackageProgress),
) -> Result<String> {
    ensure!(a.size > 0 && a.size <= max, "Invalid public asset size");
    let expected = a
        .digest
        .as_deref()
        .and_then(|d| d.strip_prefix("sha256:"))
        .filter(|h| hash_valid(h))
        .context(
            "Public release asset has no GitHub SHA-256 digest; publish a new compatible release",
        )?;
    let mut response = read(&a.browser_download_url)?;
    let mut hash = Sha256::new();
    let mut count = 0;
    let mut buf = [0u8; 65536];
    loop {
        let n = response.read(&mut buf)?;
        if n == 0 {
            break;
        }
        count += n as u64;
        ensure!(count <= a.size, "Release asset exceeds declared size");
        hash.update(&buf[..n]);
        output.write_all(&buf[..n])?;
        progress(PackageProgress {
            phase: format!("Downloading {}", a.name),
            completed: count,
            total: a.size,
        });
    }
    let actual = format!("{:x}", hash.finalize());
    ensure!(
        count == a.size && actual == expected,
        "Public release asset integrity check failed: {}",
        a.name
    );
    Ok(actual)
}
/// A channel lookup already obtained and validated the manifest. Keep it
/// for this update, while pinned installations can check the cache offline.
pub(crate) struct Selection {
    pub tag: String,
    resolved: Option<Box<(Release, ReleaseMetadata)>>,
}

impl Selection {
    pub fn pinned(tag: String) -> Self {
        Self { tag, resolved: None }
    }

    // Tags alone are sufficient only for offline pins. When we have a
    // fresh manifest, compare the actual payload even on the same tag.
    pub fn matches(&self, pkg: &VerifiedPackage) -> bool {
        let cached = &pkg.metadata;
        self.tag == cached.release_tag && self.resolved.as_ref().is_none_or(|resolved| {
            let offered = &resolved.1;
            offered.schema == cached.schema
                && offered.platform == cached.platform
                && offered.source_manifest_id == cached.source_manifest_id
                && offered.converter_abi == cached.converter_abi
                && offered.asset_format == cached.asset_format
                && offered.files.len() == cached.files.len()
                && offered.files.iter().all(|file| cached.files.contains(file))
        })
    }
}

pub(crate) fn acquire_target(
    library: &Path,
    cache_root: &Path,
    selected: Selection,
    mut progress: impl FnMut(PackageProgress),
) -> Result<VerifiedPackage> {
    progress(PackageProgress {
        phase: "Checking available Redux releases".into(),
        completed: 0,
        total: 0,
    });
    let (release, metadata) = match selected.resolved {
        Some(pair) => *pair,
        None => feed::selected(&ReleaseTarget::Pinned(selected.tag.clone()))?,
    };
    ensure!(metadata.release_tag == selected.tag, "Redux release tag changed");
    let client = feed::client(Duration::from_secs(1800))?;
    let mut read = |url: &str| -> Result<Box<dyn Read>> {
        Ok(Box::new(client.get(url).send()?.error_for_status()?))
    };
    acquire_from(library, cache_root, release, metadata, &mut read, &mut progress)
}
// Private transport seam permits deterministic acquisition tests, never runtime URL overrides.
fn acquire_from(
    library: &Path,
    cache_root: &Path,
    release: Release,
    metadata: ReleaseMetadata,
    read: &mut dyn FnMut(&str) -> Result<Box<dyn Read>>,
    progress: &mut dyn FnMut(PackageProgress),
) -> Result<VerifiedPackage> {
    ensure!(
        cache_root.is_absolute(),
        "Package cache must be an absolute path"
    );
    no_links(cache_root)?;
    fs::create_dir_all(cache_root)?;
    no_links(cache_root)?;
    let lock_path = cache_root.join("acquire.lock");
    no_links(&lock_path)?;
    let lock = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(lock_path)?;
    fs2::FileExt::try_lock_exclusive(&lock)
        .context("Another Redux package download is in progress")?;
    validate(&metadata)?;
    ensure!(metadata.platform == platform()?, "Redux package is for a different platform");
    let sources = reuse::Sources::discover(library, cache_root);
    let total = metadata.files.iter().map(|f| f.size).sum::<u64>();
    let mut completed = 0;
    let stage = tempfile::Builder::new()
        .prefix("release-")
        .tempdir_in(cache_root)?;
    for f in &metadata.files {
        let a = asset(&release, &f.asset_name)?;
        ensure!(a.size == f.size, "Release file size mismatch");
        let mut out = File::options()
            .write(true)
            .create_new(true)
            .open(stage.path().join(&f.path))?;
        if sources.copy(f, &mut out)? {
            progress(PackageProgress {
                phase: "Reusing verified Redux files".into(),
                completed: completed + f.size,
                total,
            });
        } else {
            ensure!(
                download(read, a, &mut out, MAX_FILE, &mut |p| progress(
                    PackageProgress {
                        phase: "Downloading Redux".into(),
                        completed: completed + p.completed,
                        total
                    }
                ))? == f.sha256,
                "Manifest hash mismatch: {}",
                f.path
            );
        }
        out.sync_all()?;
        completed += f.size;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(
                stage.path().join(&f.path),
                fs::Permissions::from_mode(0o755),
            )?;
        }
    }
    let p = package(stage.path().to_path_buf(), metadata)?;
    verify(&p)?;
    // Keep only after verification. A failed receipt write leaves an unactivated verified copy.
    let directory = stage.keep();
    let receipt = Receipt {
        directory: directory
            .file_name()
            .context("Package directory")?
            .to_str()
            .context("Package directory encoding")?
            .into(),
        metadata: p.metadata.clone(),
    };
    let receipt_path = cache_root.join("current.json");
    no_links(&receipt_path)?;
    if let Ok(Some(previous)) = read_receipt(cache_root) {
        // Preserve the old manifest before publishing a replacement under
        // the same tag. A canceled update leaves registered slots usable.
        let archive = cache_root.join(format!("{}.json", previous.directory));
        no_links(&archive)?;
        atomic_json(&archive, &previous)?;
    }
    atomic_json(&receipt_path, &receipt)?;
    progress(PackageProgress {
        phase: "Redux binaries verified".into(),
        completed: total,
        total,
    });
    Ok(p)
}

#[cfg(test)]
pub(crate) fn acquire_fixture(
    cache_root: &Path,
    release_files: &Path,
    mut progress: impl FnMut(PackageProgress),
) -> Result<VerifiedPackage> {
    let name = format!("redux-{}.json", platform()?);
    no_links(release_files)?;
    let manifest_path = release_files.join(&name);
    no_links(&manifest_path)?;
    let bytes = fs::read(manifest_path)?;
    let metadata: ReleaseMetadata = serde_json::from_slice(&bytes)?;
    let release = fixture_release(&metadata, &bytes);
    let mut read = |url: &str| -> Result<Box<dyn Read>> {
        let name = url.rsplit('/').next().context("Missing asset name")?;
        ensure!(simple_name(name), "Unsafe fixture asset");
        let path = release_files.join(name);
        no_links(&path)?;
        Ok(Box::new(File::open(path)?))
    };
    let metadata = feed::manifest(&release, &mut read)?.context("Incompatible fixture")?;
    acquire_from(cache_root, cache_root, release, metadata, &mut read, &mut progress)
}

#[cfg(test)]
fn fixture_release(metadata: &ReleaseMetadata, bytes: &[u8]) -> Release {
    let name = format!("redux-{}.json", metadata.platform);
    let url = |name: &str| format!("{}{}/{}", DOWNLOAD_PREFIX, metadata.release_tag, name);
    let mut assets: Vec<Asset> = metadata
        .files
        .iter()
        .map(|f| Asset {
            name: f.asset_name.clone(),
            browser_download_url: url(&f.asset_name),
            size: f.size,
            digest: Some(format!("sha256:{}", f.sha256)),
        })
        .collect();
    assets.push(Asset {
        name: name.clone(),
        browser_download_url: url(&name),
        size: bytes.len() as u64,
        digest: Some(format!("sha256:{:x}", Sha256::digest(&bytes))),
    });
    Release {
        tag_name: metadata.release_tag.clone(),
        body: None,
        draft: false,
        prerelease: metadata.release_tag.contains('-'),
        assets,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    pub(crate) fn fixture(root: &Path) -> VerifiedPackage {
        let platform = platform().unwrap();
        let files = required(platform)
            .unwrap()
            .iter()
            .map(|name| {
                let bytes = format!("fixture {name}").into_bytes();
                fs::write(root.join(name), &bytes).unwrap();
                PackageFile {
                    path: (*name).into(),
                    asset_name: format!("{platform}-{name}"),
                    size: bytes.len() as u64,
                    sha256: format!("{:x}", Sha256::digest(&bytes)),
                }
            })
            .collect();
        package(
            root.into(),
            ReleaseMetadata {
                schema: 1,
                release_tag: "v1.0.0.0".into(),
                platform: platform.into(),
                source_manifest_id: SOURCE_MANIFEST.into(),
                converter_abi: 1,
                asset_format: 1,
                files,
            },
        )
        .unwrap()
    }
    fn required_for(platform: &str, legacy: bool) -> Result<Vec<&'static str>> {
        package_layout(platform, legacy, legacy)
    }

    fn required(platform: &str) -> Result<Vec<&'static str>> {
        required_for(platform, false)
    }

    fn metadata(platform: &str, names: &[&str]) -> ReleaseMetadata {
        let files = required(platform).unwrap().into_iter().chain(names.iter().copied())
            .map(|name| PackageFile {
                path: name.into(), asset_name: format!("{platform}-{name}"),
                size: 1, sha256: "0".repeat(64),
            }).collect();
        ReleaseMetadata { platform: platform.into(), schema: 1, converter_abi: 1,
            asset_format: 1, release_tag: "fixture".into(), source_manifest_id: SOURCE_MANIFEST.into(), files }
    }

    #[test]
    fn linux_audio_requires_one_matching_runtime_and_license_pair() {
        const PLATFORM: &str = "linux-x86_64";
        let mut package = metadata(PLATFORM, &[]);
        validate(&package).unwrap();
        let rename = |package: &mut ReleaseMetadata, from: &str, to: &str| {
            let file = package.files.iter_mut().find(|f| f.path == from).unwrap();
            file.path = to.to_owned();
            file.asset_name = format!("{PLATFORM}-{to}");
        };
        rename(&mut package, "libSDL3.so.0", "libSDL2-2.0.so.0");
        assert!(validate(&package).is_err());
        rename(&mut package, "SDL3-LICENSE.txt", "SDL2-LICENSE.txt");
        validate(&package).unwrap();
        rename(&mut package, "libSDL2-2.0.so.0", "libSDL3.so.0");
        assert!(validate(&package).is_err());
        assert!(validate(&metadata(PLATFORM, &["libSDL2-2.0.so.0", "SDL2-LICENSE.txt"])).is_err());
    }
    #[test]
    fn optional_windows_graphics_runtimes_require_complete_groups() {
        for files in [vec![], DLSS_RUNTIME.to_vec(), XESS_RUNTIME.to_vec(),
            AMD_FG_RUNTIME.to_vec(), [DLSS_RUNTIME, DLSS_RR_RUNTIME, XESS_RUNTIME, AMD_FG_RUNTIME].concat()] {
            validate(&metadata("windows-x86_64", &files)).unwrap();
        }
        for files in [DLSS_RR_RUNTIME.to_vec(), vec!["libxess.dll"], vec!["nvngx_dlssd.dll"], vec![AMD_FG_RUNTIME[0]],
            [DLSS_RUNTIME, &["nvngx_dlssd.dll"]].concat(), vec!["unrecognized.dll"]] {
            assert!(validate(&metadata("windows-x86_64", &files)).is_err(), "{files:?}");
        }
        assert!(validate(&metadata("linux-x86_64", XESS_RUNTIME)).is_err());
        validate(&metadata("linux-x86_64", LINUX_NGX_RUNTIME)).unwrap();
        assert!(validate(&metadata("linux-x86_64", &LINUX_NGX_RUNTIME[..2])).is_err());
        assert!(validate(&metadata("windows-x86_64", LINUX_NGX_RUNTIME)).is_err());
    }
    #[test]
    fn a_fresh_manifest_takes_precedence_over_a_cached_tag() {
        let temp = tempfile::tempdir().unwrap();
        let package = fixture(temp.path());
        let tag = package.metadata.release_tag.clone();
        assert!(Selection::pinned(tag.clone()).matches(&package));
        let mut metadata = package.metadata.clone();
        metadata.files.reverse();
        let release = fixture_release(&metadata, &serde_json::to_vec(&metadata).unwrap());
        let mut resolved = Selection { tag, resolved: Some(Box::new((release, metadata))) };
        assert!(resolved.matches(&package));
        resolved.resolved.as_mut().unwrap().1.files[0].sha256 = "f".repeat(64);
        assert!(!resolved.matches(&package));
    }

    #[test]
    fn altered_binary_fails_even_with_same_size() {
        let dir = tempfile::tempdir().unwrap();
        let p = fixture(dir.path());
        verify(&p).unwrap();
        let file = &p.metadata.files[0];
        fs::write(p.directory.join(&file.path), vec![b'x'; file.size as usize]).unwrap();
        assert!(verify(&p).is_err());
    }
    #[test]
    fn traversal_duplicate_and_invalid_manifest_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let p = fixture(dir.path());
        let mut m = p.metadata.clone();
        m.files[0].path = "../CMZ-Redux.exe".into();
        assert!(validate(&m).is_err());
        let mut m = p.metadata.clone();
        m.files[1] = m.files[0].clone();
        assert!(validate(&m).is_err());
        let mut m = p.metadata;
        for id in ["0", "01", "+1", "1 ", "-1", "18446744073709551616", ""] {
            m.source_manifest_id = id.into();
            assert!(validate(&m).is_err(), "{id}");
        }
        m.source_manifest_id = "18446744073709551615".into();
        m.asset_format = 2;
        validate(&m).unwrap();
        m.asset_format = 0;
        assert!(validate(&m).is_err());
        m.asset_format = 1;
        m.converter_abi = 2;
        assert!(validate(&m).is_err());
    }
    #[test]
    fn receipt_roundtrip_and_missing_binary() {
        let dir = tempfile::tempdir().unwrap();
        assert!(installed(dir.path()).unwrap().is_none());
        let sub = dir.path().join("release-fixture");
        fs::create_dir(&sub).unwrap();
        let p = fixture(&sub);
        let receipt = Receipt {
            directory: "release-fixture".into(),
            metadata: p.metadata,
        };
        fs::write(
            dir.path().join("current.json"),
            serde_json::to_vec(&receipt).unwrap(),
        )
        .unwrap();
        verify(&installed(dir.path()).unwrap().unwrap()).unwrap();
        fs::remove_file(sub.join(&receipt.metadata.files[0].path)).unwrap();
        assert!(installed(dir.path()).is_err());
    }
    // Same test transport for synthetic and locally installed releases.
    // Only the release being staged goes under the temporary directory.
    fn update_from(
        library: &Path,
        cache: &Path,
        source: &VerifiedPackage,
    ) -> (VerifiedPackage, Vec<String>) {
        let metadata = &source.metadata;
        let release = fixture_release(metadata, &serde_json::to_vec(metadata).unwrap());
        let mut fetched = Vec::new();
        let mut progress = Vec::new();
        let package = acquire_from(
            library,
            cache,
            release,
            metadata.clone(),
            &mut |url| {
                let name = url.rsplit('/').next().unwrap();
                let file = metadata.files.iter().find(|f| f.asset_name == name).unwrap();
                fetched.push(file.path.clone());
                Ok(Box::new(File::open(source.directory.join(&file.path))?))
            },
            &mut |p| progress.push(p.completed),
        ).unwrap();
        verify(&package).unwrap();
        assert!(progress.windows(2).all(|v| v[0] <= v[1]));
        (package, fetched)
    }

    #[test]
    fn same_tag_download_keeps_a_registered_runtime_available_until_activation() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let source = tempfile::tempdir().unwrap();
        let mut next = fixture(source.path());
        let cache = root.join("packages").join("a".repeat(64));
        let (previous, _) = update_from(root, &cache, &next);
        let name = previous.directory.file_name().unwrap().to_str().unwrap();
        let changed = &mut next.metadata.files[0];
        let bytes = vec![17; changed.size as usize];
        changed.sha256 = format!("{:x}", Sha256::digest(&bytes));
        fs::write(source.path().join(&changed.path), bytes).unwrap();

        let (updated, fetched) = update_from(root, &cache, &next);
        assert_eq!(fetched, [next.metadata.files[0].path.clone()]);
        assert_eq!(installed(&cache).unwrap().unwrap().directory, updated.directory);
        let still_active = installed_runtime(&cache, Some(name)).unwrap().unwrap();
        assert_eq!(still_active.directory, previous.directory);
        verify(&still_active).unwrap();
        assert!(installed_runtime(&cache, Some("release-../elsewhere")).is_err());
        assert!(installed_runtime(&cache, Some("release-unknown")).unwrap().is_none());
    }

    #[test]
    fn new_tag_only_fetches_changed_missing_and_damaged_files() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let source = tempfile::tempdir().unwrap();
        let mut next = fixture(source.path());
        let versions = root.join("packages");
        let cache = versions.join("a".repeat(64));
        let (previous, first) = update_from(root, &cache, &next);
        assert_eq!(first.len(), next.metadata.files.len());
        let first_file = &mut next.metadata.files[0];
        let bytes = vec![42; first_file.size as usize];
        first_file.sha256 = format!("{:x}", Sha256::digest(&bytes));
        fs::write(source.path().join(&first_file.path), bytes).unwrap();
        next.metadata.release_tag = "v0.8.0-alpha".into();
        let damaged = &next.metadata.files[1];
        fs::write(previous.directory.join(&damaged.path), vec![1; damaged.size as usize]).unwrap();
        fs::remove_file(previous.directory.join(&next.metadata.files[2].path)).unwrap();
        let (updated, fetched) = update_from(root, &versions.join("b".repeat(64)), &next);
        assert_eq!(fetched, next.metadata.files[..3].iter().map(|f| &f.path).cloned().collect::<Vec<_>>());
        let kept = &next.metadata.files[3].path;
        fs::write(updated.directory.join(kept), b"later corruption").unwrap();
        assert_eq!(fs::read(previous.directory.join(kept)).unwrap(), fs::read(source.path().join(kept)).unwrap());
        let (_, repaired) = update_from(root, &versions.join("b".repeat(64)), &next);
        assert!(repaired.is_empty(), "the other release can supply the damaged file");
    }

    #[test]
    #[ignore = "requires CM_TEST_REDUX_PACKAGES with two local Redux releases"]
    fn reuse_installed_releases_without_network_access() {
        let library = PathBuf::from(std::env::var_os("CM_TEST_REDUX_PACKAGES").unwrap());
        let read = |tag: &str| {
            let id = format!("{:x}", Sha256::digest(tag.as_bytes()));
            let pkg = installed(&library.join("packages").join(id)).unwrap().unwrap();
            verify(&pkg).unwrap();
            assert_eq!(pkg.metadata.release_tag, tag);
            pkg
        };
        let from = read("v0.4.0-alpha");
        let to = read("v0.5.0-alpha");
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let (copy, _) = update_from(root, &root.join("packages").join("a".repeat(64)), &from);
        let (_, fetched) = update_from(root, &root.join("packages").join("b".repeat(64)), &to);
        let changed: Vec<_> = to.metadata.files.iter().filter(|file| {
            !from.metadata.files.iter().any(|old| old.path == file.path && old.sha256 == file.sha256)
        }).collect();
        assert_eq!(fetched, changed.iter().map(|file| file.path.clone()).collect::<Vec<_>>());
        verify(&copy).unwrap();
        println!("Requested {} / {} files, {} / {} bytes", fetched.len(), to.metadata.files.len(),
            changed.iter().map(|f| f.size).sum::<u64>(),
            to.metadata.files.iter().map(|f| f.size).sum::<u64>());
    }

    #[test]
    fn acquisition_failure_preserves_receipt_and_retry_succeeds() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("assets");
        fs::create_dir(&source).unwrap();
        let fixture = fixture(&source);
        for f in &fixture.metadata.files {
            fs::rename(source.join(&f.path), source.join(&f.asset_name)).unwrap();
        }
        fs::write(
            source.join(format!("redux-{}.json", platform().unwrap())),
            serde_json::to_vec(&fixture.metadata).unwrap(),
        )
        .unwrap();
        let cache = temp.path().join("cache");
        let mut progress = Vec::new();
        acquire_fixture(&cache, &source, |p| progress.push(p.completed)).unwrap();
        assert!(progress.windows(2).all(|v| v[0] <= v[1]));
        let receipt = fs::read(cache.join("current.json")).unwrap();
        let file = source.join(&fixture.metadata.files[1].asset_name);
        let original = fs::read(&file).unwrap();
        // Force one file to require a download. An unchanged manifest
        // would let the verified local copy satisfy the whole request.
        let mut changed = fixture.metadata.clone();
        let replacement = vec![b'y'; original.len()];
        changed.files[1].sha256 = format!("{:x}", Sha256::digest(&replacement));
        fs::write(
            source.join(format!("redux-{}.json", platform().unwrap())),
            serde_json::to_vec(&changed).unwrap(),
        ).unwrap();
        fs::write(&file, vec![b'x'; original.len()]).unwrap();
        assert!(acquire_fixture(&cache, &source, |_| {}).is_err());
        assert_eq!(receipt, fs::read(cache.join("current.json")).unwrap());
        verify(&installed(&cache).unwrap().unwrap()).unwrap();
        fs::write(file, replacement).unwrap();
        acquire_fixture(&cache, &source, |_| {}).unwrap();
        verify(&installed(&cache).unwrap().unwrap()).unwrap();
    }
    #[test]
    fn http_missing_asset_and_timeout_fail_without_output() {
        use std::net::TcpListener;
        for timeout in [false, true] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}/fixture", listener.local_addr().unwrap());
            let server = std::thread::spawn(move || {
                let (mut connection, _) = listener.accept().unwrap();
                let mut request = [0u8; 4096];
                let _ = connection.read(&mut request);
                if timeout {
                    std::thread::sleep(Duration::from_millis(300));
                } else {
                    connection.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
                }
            });
            let client = reqwest::blocking::Client::builder()
                .no_proxy()
                .timeout(if timeout {
                    Duration::from_millis(100)
                } else {
                    Duration::from_secs(5)
                })
                .build()
                .unwrap();
            let mut read = |url: &str| -> Result<Box<dyn Read>> {
                Ok(Box::new(client.get(url).send()?.error_for_status()?))
            };
            let asset = Asset {
                name: "fixture".into(),
                browser_download_url: url,
                size: 1,
                digest: Some(format!("sha256:{:x}", Sha256::digest(b"x"))),
            };
            let mut output = Vec::new();
            let failure = download(&mut read, &asset, &mut output, 10, &mut |_| {}).unwrap_err();
            if timeout {
                assert!(failure
                    .downcast_ref::<reqwest::Error>()
                    .unwrap()
                    .is_timeout());
            } else {
                assert_eq!(
                    failure.downcast_ref::<reqwest::Error>().unwrap().status(),
                    Some(reqwest::StatusCode::NOT_FOUND)
                );
            }
            assert!(output.is_empty());
            server.join().unwrap();
        }
    }
    #[cfg(unix)]
    #[test]
    fn linked_binary_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let p = fixture(dir.path());
        let file = p.directory.join(&p.metadata.files[0].path);
        let other = dir.path().join("other");
        fs::rename(&file, &other).unwrap();
        std::os::unix::fs::symlink(&other, &file).unwrap();
        assert!(verify(&p).is_err());
    }

    #[test]
    fn accepts_both_redux_and_legacy_online_layouts_but_rejects_mixed() {
        for plat in ["windows-x86_64", "linux-x86_64"] {
            for legacy in [false, true] {
                let files = required_for(plat, legacy)
                    .unwrap()
                    .into_iter()
                    .map(|name| PackageFile {
                        path: name.into(),
                        asset_name: format!("{plat}-{name}"),
                        size: 1,
                        sha256: "0".repeat(64),
                    })
                    .collect();
                let meta = ReleaseMetadata {
                    schema: 1,
                    release_tag: "v0.2.0".into(),
                    platform: plat.into(),
                    source_manifest_id: SOURCE_MANIFEST.into(),
                    converter_abi: 1,
                    asset_format: 1,
                    files,
                };
                validate(&meta).unwrap();
            }
        }

        let (exe_new, prep_old, exe_old, prep_new) = if platform().unwrap() == "windows-x86_64" {
            ("CMZ-Redux.exe", "cmz_online_prepare.dll", "CMZ-Online.exe", "cmz_redux_prepare.dll")
        } else {
            ("CMZ-Redux", "libcmz_online_prepare.so", "CMZ-Online", "libcmz_redux_prepare.so")
        };
        let plat = platform().unwrap();
        let make_mixed = |first: &str, second: &str| {
            let mut names = required_for(plat, false).unwrap();
            names[0] = first;
            names[1] = second;
            ReleaseMetadata {
                schema: 1,
                release_tag: "v0.2.0".into(),
                platform: plat.into(),
                source_manifest_id: SOURCE_MANIFEST.into(),
                converter_abi: 1,
                asset_format: 1,
                files: names
                    .into_iter()
                    .map(|name| PackageFile {
                        path: name.into(),
                        asset_name: format!("{plat}-{name}"),
                        size: 1,
                        sha256: "0".repeat(64),
                    })
                    .collect(),
            }
        };
        assert!(validate(&make_mixed(exe_new, prep_old)).is_err());
        assert!(validate(&make_mixed(exe_old, prep_new)).is_err());

        let dir = tempfile::tempdir().unwrap();
        let legacy_files: Vec<PackageFile> = required_for(plat, true)
            .unwrap()
            .into_iter()
            .map(|name| {
                let bytes = format!("legacy {name}").into_bytes();
                fs::write(dir.path().join(name), &bytes).unwrap();
                PackageFile {
                    path: name.into(),
                    asset_name: format!("{plat}-{name}"),
                    size: bytes.len() as u64,
                    sha256: format!("{:x}", Sha256::digest(&bytes)),
                }
            })
            .collect();
        let legacy_meta = ReleaseMetadata {
            schema: 1,
            release_tag: "v0.2.0".into(),
            platform: plat.into(),
            source_manifest_id: SOURCE_MANIFEST.into(),
            converter_abi: 1,
            asset_format: 1,
            files: legacy_files,
        };
        let pkg = package(dir.path().into(), legacy_meta).unwrap();
        assert_eq!(pkg.game_executable.file_name().unwrap().to_str().unwrap(), exe_old);
        assert_eq!(pkg.converter_library.file_name().unwrap().to_str().unwrap(), prep_old);
        verify(&pkg).unwrap();
    }
}
