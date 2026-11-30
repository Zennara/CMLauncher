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
const API: &str = "https://api.github.com/repos/Zennara/CMZ-Redux-Releases/releases?per_page=100";
const DOWNLOAD_PREFIX: &str = "https://github.com/Zennara/CMZ-Redux-Releases/releases/download/";
const MAX_FILE: u64 = 1024 * 1024 * 1024;
#[derive(Clone, Debug, Serialize, Deserialize)]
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
    draft: bool,
    #[serde(default)]
    published_at: String,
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
fn required(platform: &str) -> Result<Vec<&'static str>> {
    match platform {
        "windows-x86_64" => Ok(vec![
            "CMZ-Online.exe",
            "cmz_online_prepare.dll",
            "steam_api64.dll",
            "dxcompiler.dll",
            "DXC-LICENSE-LLVM.txt",
            "DXC-LICENSE-MS.txt",
        ]),
        "linux-x86_64" => Ok(vec![
            "CMZ-Online",
            "libcmz_online_prepare.so",
            "libsteam_api.so",
            "libFAudio.so.0",
            "FAudio-LICENSE.txt",
            "libSDL2-2.0.so.0",
            "SDL2-LICENSE.txt",
            "ffmpeg",
            "FFmpeg-LICENSE.txt",
            "FFmpeg-NOTICE.txt",
        ]),
        _ => bail!("Unsupported Redux package platform"),
    }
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
    let mut names = required(&m.platform)?;
    let dlss = [
        "nvngx_dlss.dll",
        "NVIDIA-DLSS-LICENSE.txt",
        "NVIDIA-DLSS-Programming-Guide.pdf",
    ];
    if m.platform == "windows-x86_64" && m.files.iter().any(|f| dlss.contains(&f.path.as_str())) {
        names.extend(dlss);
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
    let names = required(&metadata.platform)?;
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
pub fn installed(cache_root: &Path) -> Result<Option<VerifiedPackage>> {
    let receipt = cache_root.join("current.json");
    no_links(&receipt)?;
    if !receipt.exists() {
        return Ok(None);
    }
    ensure!(
        fs::metadata(&receipt)?.len() <= 65536,
        "Oversized Redux receipt"
    );
    let r: Receipt = serde_json::from_slice(&fs::read(&receipt)?)?;
    ensure!(
        simple_name(&r.directory) && r.directory.starts_with("release-"),
        "Unsafe package receipt directory"
    );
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
pub fn acquire(
    cache_root: &Path,
    mut progress: impl FnMut(PackageProgress),
) -> Result<VerifiedPackage> {
    let client = reqwest::blocking::Client::builder()
        .user_agent("Catapult-Redux-installer/1")
        .connect_timeout(Duration::from_secs(20))
        .timeout(Duration::from_secs(1800))
        .https_only(true)
        .build()?;
    progress(PackageProgress {
        phase: "Checking available Redux releases".into(),
        completed: 0,
        total: 0,
    });
    let response = client.get(API).send()?;
    match response.status().as_u16() {
        404 => bail!(
            "CMZ Redux has no public releases yet. Try again after a binary release is published."
        ),
        403 | 429 => bail!("GitHub is limiting release requests. Try again later."),
        _ => {}
    }
    let mut json = Vec::new();
    response
        .error_for_status()?
        .take(1024 * 1024 + 1)
        .read_to_end(&mut json)?;
    ensure!(json.len() <= 1024 * 1024, "Oversized release response");
    let releases: Vec<Release> = serde_json::from_slice(&json)?;
    let mut read = |url: &str| -> Result<Box<dyn Read>> {
        Ok(Box::new(client.get(url).send()?.error_for_status()?))
    };
    acquire_from(cache_root, releases, &mut read, &mut progress)
}
// Private transport seam permits deterministic acquisition tests, never runtime URL overrides.
fn acquire_from(
    cache_root: &Path,
    mut releases: Vec<Release>,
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
    releases.sort_by(|a, b| b.published_at.cmp(&a.published_at));
    let name = format!("redux-{}.json", platform()?);
    let mut selected = None;
    for release in releases {
        if release.draft
            || !simple_name(&release.tag_name)
            || !release.assets.iter().any(|a| a.name == name)
        {
            continue;
        }
        let mut manifest = Vec::new();
        download(
            read,
            asset(&release, &name)?,
            &mut manifest,
            65536,
            &mut |_| {},
        )?;
        let metadata: ReleaseMetadata = serde_json::from_slice(&manifest)?;
        if validate(&metadata).is_err() || metadata.platform != platform()? {
            continue;
        }
        ensure!(
            metadata.release_tag == release.tag_name,
            "Release manifest identity mismatch"
        );
        selected = Some((release, metadata));
        break;
    }
    let (release, metadata) = selected
        .context("No compatible public Redux release is available for this platform yet")?;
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
    let release = Release {
        tag_name: metadata.release_tag.clone(),
        draft: false,
        published_at: "2026-11-30T00:00:00Z".into(),
        assets,
    };
    let mut read = |url: &str| -> Result<Box<dyn Read>> {
        let name = url.rsplit('/').next().context("Missing asset name")?;
        ensure!(simple_name(name), "Unsafe fixture asset");
        let path = release_files.join(name);
        no_links(&path)?;
        Ok(Box::new(File::open(path)?))
    };
    acquire_from(cache_root, vec![release], &mut read, &mut progress)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture(root: &Path) -> VerifiedPackage {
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
        m.files[0].path = "../CMZ-Online.exe".into();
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
        fs::write(&file, vec![b'x'; original.len()]).unwrap();
        assert!(acquire_fixture(&cache, &source, |_| {}).is_err());
        assert_eq!(receipt, fs::read(cache.join("current.json")).unwrap());
        verify(&installed(&cache).unwrap().unwrap()).unwrap();
        fs::write(file, original).unwrap();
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
}
