use super::{cached_image, read_asset, GameArt, Slot};
use image::RgbaImage;
use reqwest::blocking::Client;
use std::{
    io::{Read, Write},
    path::Path,
    sync::Weak,
    time::Duration,
};

const ICON: &str = "https://cdn.fastly.steamstatic.com/steamcommunity/public/images/apps/3631230/8ba96b322709cc1688a1cc5a730bd0172701e67a.jpg";
const LOGO: &str = "https://www.castleminerz.com/assets/images/CMZ_RE_logo_trim.png";
const STORE: &str = "https://store.steampowered.com/api/appdetails?appids=3631230&l=en";
const LIMIT: usize = 16 * 1024 * 1024;

fn get(client: &Client, online: &Weak<()>, url: &str, limit: usize) -> Option<Vec<u8>> {
    if online.strong_count() == 0 {
        return None;
    }
    let response = client.get(url).send().ok()?.error_for_status().ok()?;
    let mut bytes = Vec::new();
    response
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() <= limit).then_some(bytes)
}

fn background(client: &Client, online: &Weak<()>) -> Option<Vec<u8>> {
    let data: serde_json::Value =
        serde_json::from_slice(&get(client, online, STORE, 512 * 1024)?).ok()?;
    let url = reqwest::Url::parse(data["3631230"]["data"]["background_raw"].as_str()?).ok()?;
    if url.scheme() != "https" || !url.host_str()?.ends_with(".steamstatic.com") {
        return None;
    }
    get(client, online, url.as_str(), LIMIT)
}

fn load(
    dir: &Path,
    name: &str,
    slot: Slot,
    fetch: impl FnOnce() -> Option<Vec<u8>>,
) -> Option<RgbaImage> {
    let path = dir.join(name);
    launcher_core::ensure_no_links(&path).ok()?;
    if let Some(image) = read_asset(dir, &path, LIMIT).and_then(|b| cached_image(&b, slot)) {
        return Some(image);
    }
    let bytes = fetch()?;
    let image = cached_image(&bytes, slot)?;
    if launcher_core::create_safe_dir(dir).is_ok() {
        if let Ok(mut tmp) = tempfile::NamedTempFile::new_in(dir) {
            if tmp.write_all(&bytes).is_ok() {
                let _ = tmp.persist(&path);
            }
        }
    }
    Some(image)
}

pub(crate) fn fill(art: &mut GameArt, dir: &Path, online: &Weak<()>) {
    let client = std::cell::OnceCell::new();
    let client = || {
        (online.strong_count() > 0)
            .then(|| {
                client
                    .get_or_init(|| {
                        Client::builder()
                            .https_only(true)
                            .timeout(Duration::from_secs(10))
                            .build()
                            .ok()
                    })
                    .as_ref()
            })
            .flatten()
    };
    if art.wordmark.is_none() {
        art.wordmark = load(dir, "logo.png", Slot::Wordmark, || {
            get(client()?, online, LOGO, LIMIT)
        });
    }
    if art.backdrop.is_none() {
        art.backdrop = load(dir, "background.img", Slot::Backdrop, || {
            background(client()?, online)
        });
    }
    if art.icon.is_none() {
        art.icon = load(dir, "icon.jpg", Slot::Icon, || {
            get(client()?, online, ICON, 128 * 1024)
        });
    }
}

#[cfg(test)]
#[test]
#[ignore = "downloads official Resurrection artwork"]
fn official_online_and_offline() {
    let dir = tempfile::tempdir().unwrap();
    let mut art = GameArt::default();
    fill(&mut art, dir.path(), &Weak::new());
    assert!(art.wordmark.is_none() && art.backdrop.is_none());
    let session = std::sync::Arc::new(());
    fill(&mut art, dir.path(), &std::sync::Arc::downgrade(&session));
    assert!(art.wordmark.is_some() && art.backdrop.is_some() && art.icon.is_some());
    let mut offline = GameArt::default();
    fill(&mut offline, dir.path(), &Weak::new());
    assert_eq!(art.icon.as_ref().unwrap().dimensions(), (32, 32));
    use sha2::{Digest, Sha256};
    assert_eq!(
        format!(
            "{:x}",
            Sha256::digest(std::fs::read(dir.path().join("icon.jpg")).unwrap())
        ),
        "5319bdd41e2d4e66da2c3f74c7a576153219a5cf8e219755a290565feacd83ca"
    );
    assert_eq!(offline.icon, art.icon);
    assert_eq!(offline.wordmark, art.wordmark);
    assert_eq!(offline.backdrop, art.backdrop);
}
