//! Steam session secrets belong in the OS credential vault, never launcher settings.
//!
//! Windows uses Credential Manager. Linux uses an unlocked Secret Service provider
//! on the user's session D-Bus (for example GNOME Keyring or a compatible KWallet).
//! A missing/locked service is an error: there is deliberately no plaintext fallback.
//! Call these blocking functions on a worker, and sequence saves/deletion with the
//! account lifecycle so a canceled login cannot save after a later sign-out.

use anyhow::{anyhow, ensure, Result};
use eframe::egui;
use serde::{Deserialize, Serialize};
use std::{
    io::{Cursor, Read},
    sync::Mutex,
    time::Duration,
};

const SERVICE: &str = "CastleMinerLauncher";
const ENTRY: &str = "steam-session-v1";
const MAX_RECORD_BYTES: usize = 24 * 1024;
const MAX_AVATAR_BYTES: u64 = 512 * 1024;
const MAX_AVATAR_SIDE: u32 = 1024;
static VAULT: Mutex<()> = Mutex::new(());

// No Debug implementation: this value contains a bearer credential.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedSession {
    pub username: String,
    pub refresh_token: String,
}

fn entry() -> Result<keyring::Entry> {
    #[cfg(not(any(windows, target_os = "linux")))]
    anyhow::bail!("Remembered Steam sessions are only supported on Windows and Linux.");
    #[cfg(any(windows, target_os = "linux"))]
    keyring::Entry::new(SERVICE, ENTRY).map_err(|_| vault_error("open"))
}

fn vault_error(action: &str) -> anyhow::Error {
    // Never format a backend error: BadEncoding can contain the raw secret bytes.
    anyhow!(
        "Could not {action} the saved Steam session in the OS credential vault. On Linux, an unlocked Secret Service keyring and session D-Bus are required."
    )
}

fn validate(session: &SavedSession) -> Result<()> {
    ensure!(
        !session.username.trim().is_empty()
            && session.username.len() <= 256
            && !session.username.chars().any(char::is_control)
            && !session.refresh_token.is_empty()
            && session.refresh_token.len() <= 16 * 1024
            && !session
                .refresh_token
                .chars()
                .any(|c| c.is_whitespace() || c.is_control()),
        "The saved Steam session is invalid. Sign in again."
    );
    Ok(())
}

pub fn load() -> Result<Option<SavedSession>> {
    let _lock = VAULT.lock().map_err(|_| vault_error("read"))?;
    load_entry(&entry()?)
}

fn load_entry(entry: &keyring::Entry) -> Result<Option<SavedSession>> {
    let bytes = match entry.get_secret() {
        Ok(bytes) => bytes,
        Err(keyring::Error::NoEntry) => return Ok(None),
        Err(_) => return Err(vault_error("read")),
    };
    ensure!(
        bytes.len() <= MAX_RECORD_BYTES,
        "The saved Steam session is invalid. Sign in again."
    );
    let session: SavedSession = serde_json::from_slice(&bytes)
        .map_err(|_| anyhow!("The saved Steam session is invalid. Sign in again."))?;
    validate(&session)?;
    Ok(Some(session))
}

pub fn save(session: &SavedSession) -> Result<()> {
    let _lock = VAULT.lock().map_err(|_| vault_error("save"))?;
    save_entry(&entry()?, session)
}

fn save_entry(entry: &keyring::Entry, session: &SavedSession) -> Result<()> {
    validate(session)?;
    let bytes = serde_json::to_vec(session)
        .map_err(|_| anyhow!("Could not prepare the Steam session for secure storage."))?;
    ensure!(
        bytes.len() <= MAX_RECORD_BYTES,
        "The Steam session is too large for secure storage."
    );
    entry.set_secret(&bytes).map_err(|_| vault_error("save"))
}

pub fn forget() -> Result<()> {
    let _lock = VAULT.lock().map_err(|_| vault_error("remove"))?;
    forget_entry(&entry()?)
}

fn forget_entry(entry: &keyring::Entry) -> Result<()> {
    match entry.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(_) => Err(vault_error("remove")),
    }
}

fn avatar_url(hash: &str) -> Result<String> {
    ensure!(
        hash.len() == 40 && hash.bytes().all(|b| b.is_ascii_hexdigit()),
        "Steam did not supply a valid profile picture."
    );
    ensure!(
        hash.bytes().any(|b| b != b'0'),
        "This Steam account has no profile picture."
    );
    Ok(format!(
        "https://avatars.steamstatic.com/{}_full.jpg",
        hash.to_ascii_lowercase()
    ))
}

/// Fetch only a Steam-provided hash from the fixed avatar CDN, never an arbitrary URL.
pub fn fetch_avatar(hash: &str) -> Result<egui::ColorImage> {
    let url = avatar_url(hash)?;
    let client = reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(15))
        .redirect(reqwest::redirect::Policy::none())
        .https_only(true)
        .build()
        .map_err(|_| anyhow!("Could not initialize the Steam profile picture request."))?;
    let response = client
        .get(url)
        .send()
        .map_err(|_| anyhow!("Could not fetch the Steam profile picture."))?;
    ensure!(
        response.status() == reqwest::StatusCode::OK,
        "The Steam profile picture is unavailable."
    );
    ensure!(
        response
            .content_length()
            .is_none_or(|size| size <= MAX_AVATAR_BYTES),
        "The Steam profile picture is too large."
    );
    let mut bytes = Vec::new();
    response
        .take(MAX_AVATAR_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| anyhow!("Could not read the Steam profile picture."))?;
    decode_avatar(&bytes)
}

fn decode_avatar(bytes: &[u8]) -> Result<egui::ColorImage> {
    ensure!(
        bytes.len() as u64 <= MAX_AVATAR_BYTES,
        "The Steam profile picture is too large."
    );
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| anyhow!("The Steam profile picture is not a supported image."))?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_AVATAR_SIDE);
    limits.max_image_height = Some(MAX_AVATAR_SIDE);
    limits.max_alloc = Some(8 * 1024 * 1024);
    reader.limits(limits);
    let image = reader
        .decode()
        .map_err(|_| anyhow!("The Steam profile picture is invalid or exceeds image limits."))?;
    ensure!(
        image.width() > 0 && image.height() > 0,
        "The Steam profile picture is empty."
    );
    // Crop rather than distort if a CDN response is not square.
    let image = image
        .resize_to_fill(184, 184, image::imageops::FilterType::Triangle)
        .into_rgba8();
    Ok(egui::ColorImage::from_rgba_unmultiplied(
        [184, 184],
        image.as_raw(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mock_entry() -> keyring::Entry {
        // Construct the mock directly, without replacing a process-global backend
        // or ever opening the user's real credential vault.
        keyring::Entry::new_with_credential(Box::new(keyring::mock::MockCredential::default()))
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "writes and deletes one uniquely named validation credential, never the user's Steam session"]
    fn windows_vault_persists_across_reopened_entries() {
        let name = format!(
            "test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        const TEST_SERVICE: &str = "CastleMinerLauncher.Validation";
        struct Cleanup(String);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                if let Ok(entry) = keyring::Entry::new(TEST_SERVICE, &self.0) {
                    let _ = entry.delete_credential();
                }
            }
        }
        let _cleanup = Cleanup(name.clone());
        let first = keyring::Entry::new(TEST_SERVICE, &name).unwrap();
        assert!(load_entry(&first).unwrap().is_none());
        save_entry(
            &first,
            &SavedSession {
                username: "validation-only".into(),
                refresh_token: "not-a-steam-token".into(),
            },
        )
        .unwrap();
        drop(first);
        let reopened = keyring::Entry::new(TEST_SERVICE, &name).unwrap();
        assert_eq!(
            load_entry(&reopened).unwrap().unwrap().username,
            "validation-only"
        );
        forget_entry(&reopened).unwrap();
        assert!(load_entry(&reopened).unwrap().is_none());
    }

    #[test]
    fn session_roundtrip_and_forget_use_only_the_mock_vault() {
        let entry = mock_entry();
        assert!(load_entry(&entry).unwrap().is_none());
        save_entry(
            &entry,
            &SavedSession {
                username: "test-user".into(),
                refresh_token: "test-token".into(),
            },
        )
        .unwrap();
        let restored = load_entry(&entry).unwrap().unwrap();
        assert_eq!(restored.username, "test-user");
        assert_eq!(restored.refresh_token, "test-token");
        forget_entry(&entry).unwrap();
        forget_entry(&entry).unwrap();
        assert!(load_entry(&entry).unwrap().is_none());
    }

    #[test]
    fn vault_errors_are_not_mistaken_for_missing_sessions_or_exposed() {
        let entry = mock_entry();
        let mock = entry
            .get_credential()
            .downcast_ref::<keyring::mock::MockCredential>()
            .unwrap();
        mock.set_error(keyring::Error::BadEncoding(
            b"secret-that-must-not-appear".to_vec(),
        ));
        let error = load_entry(&entry).err().unwrap().to_string();
        assert!(error.contains("credential vault"));
        assert!(!error.contains("secret-that-must-not-appear"));
        entry.set_secret(b"not-json-secret").unwrap();
        assert!(!load_entry(&entry)
            .err()
            .unwrap()
            .to_string()
            .contains("not-json-secret"));
    }

    #[test]
    fn avatar_source_rejects_urls_paths_and_empty_hashes() {
        for invalid in [
            "https://example.com/avatar",
            "../../avatar",
            "",
            "0000000000000000000000000000000000000000",
            "zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz",
        ] {
            assert!(avatar_url(invalid).is_err());
        }
        assert_eq!(
            avatar_url("ABCDEF0123456789ABCDEF0123456789ABCDEF01").unwrap(),
            "https://avatars.steamstatic.com/abcdef0123456789abcdef0123456789abcdef01_full.jpg"
        );
    }

    #[test]
    fn avatar_decode_has_byte_and_dimension_limits_and_square_output() {
        let image = image::RgbaImage::from_pixel(8, 4, image::Rgba([120, 40, 10, 255]));
        let mut bytes = Cursor::new(Vec::new());
        image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
        assert_eq!(decode_avatar(bytes.get_ref()).unwrap().resolution(), [184, 184]);
        assert!(decode_avatar(&vec![0; MAX_AVATAR_BYTES as usize + 1]).is_err());
        let oversized = image::RgbaImage::new(MAX_AVATAR_SIDE + 1, 1);
        let mut bytes = Cursor::new(Vec::new());
        oversized
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        assert!(decode_avatar(bytes.get_ref()).is_err());
    }
}
