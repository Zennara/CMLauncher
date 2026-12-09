//! Local artwork for the original titles. The caller runs discovery and decoding off the UI thread.
pub(crate) mod resurrection;
pub(crate) mod xnb;

use crate::redux_install::Installer;
use image::{ImageFormat, ImageReader, Limits, RgbaImage};
use launcher_core::{discover_in_steam_root, steam_roots, Game, LauncherStore};
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{Cursor, Read},
    path::{Path, PathBuf},
    time::SystemTime,
};

#[derive(Clone, Default)]
pub(crate) struct GameArt {
    pub icon: Option<RgbaImage>,
    pub wordmark: Option<RgbaImage>,
    pub backdrop: Option<RgbaImage>,
}

pub(crate) struct Sources {
    steam: Vec<PathBuf>,
    content: HashMap<Game, Vec<PathBuf>>,
}

impl Sources {
    pub(crate) fn discover(store: &LauncherStore, custom_steam_root: Option<&Path>) -> Self {
        let mut sources = Self {
            steam: Vec::new(),
            content: HashMap::new(),
        };
        let custom = custom_steam_root.and_then(|root| root.canonicalize().ok());
        for root in custom.into_iter().chain(steam_roots()) {
            if sources.steam.contains(&root) {
                continue;
            }
            if let Ok(installs) = discover_in_steam_root(&root) {
                for install in installs {
                    sources.add(install.game, install.game_path.join("Content"));
                }
            }
            sources.steam.push(root);
        }
        for game in Game::ALL {
            // Read directories without initiating installation journal recovery
            // while a user is importing or replacing a game on another thread.
            for path in directories(&store.installations_path(game)) {
                sources.add(game, path.join("Game/Content"));
            }
            for path in directories(&store.versions_path(game)) {
                sources.add(game, path.join("Content"));
            }
        }
        if let Some(content) = Installer::new(store)
            .ok()
            .and_then(|i| i.cached_art_content())
        {
            sources.add(Game::Cmz, content);
        }
        sources
    }

    fn add(&mut self, game: Game, path: PathBuf) {
        if let Ok(path) = path.canonicalize() {
            let paths = self.content.entry(game).or_default();
            if path.is_dir() && !paths.contains(&path) {
                paths.push(path);
            }
        }
    }

    pub(crate) fn content(&self, game: Game) -> &[PathBuf] {
        self.content.get(&game).map_or(&[], Vec::as_slice)
    }

    pub(crate) fn load(&self, game: Game) -> GameArt {
        let mut art = GameArt::default();
        let menu = match game {
            Game::Cmz => "UI/Screens/MenuBack.xnb",
            Game::Cmw => "UI/MenuBack.xnb",
        };
        for root in self.content(game) {
            if art.wordmark.is_none() {
                art.wordmark = read_asset(root, &root.join("UI/SpriteSheet.xnb"), xnb::MAX_BYTES)
                    .and_then(|bytes| xnb::sprite(&bytes, "Logo").ok());
            }
            if art.backdrop.is_none() {
                art.backdrop = read_asset(root, &root.join(menu), xnb::MAX_BYTES)
                    .and_then(|bytes| xnb::texture(&bytes).ok());
            }
            if art.wordmark.is_some() && art.backdrop.is_some() {
                break;
            }
        }
        self.fill_from_steam(game.app_id(), &mut art);
        art
    }

    pub(crate) fn load_resurrection(&self) -> GameArt {
        let mut art = GameArt::default();
        self.fill_from_steam(3631230, &mut art);
        art
    }

    fn fill_from_steam(&self, app_id: u32, art: &mut GameArt) {
        for steam in &self.steam {
            let root = steam.join("appcache/librarycache");
            let files = cache_files(&root, app_id);
            for file in files {
                let slot = match file.slot {
                    Slot::Icon => &mut art.icon,
                    Slot::Wordmark => &mut art.wordmark,
                    Slot::Backdrop => &mut art.backdrop,
                };
                if slot.is_none() {
                    *slot = read_asset(&root, &file.path, 16 * 1024 * 1024)
                        .and_then(|bytes| cached_image(&bytes, file.slot));
                }
            }
            if art.icon.is_some() && art.wordmark.is_some() && art.backdrop.is_some() {
                break;
            }
        }
    }
}

fn directories(path: &Path) -> Vec<PathBuf> {
    let mut dirs = vec![];
    if let Ok(entries) = fs::read_dir(path) {
        for entry in entries.flatten() {
            if entry.file_type().is_ok_and(|kind| kind.is_dir())
                && !entry.file_name().to_string_lossy().starts_with('.')
            {
                dirs.push(entry.path());
            }
        }
    }
    dirs.sort();
    dirs
}

fn read_asset(root: &Path, path: &Path, limit: usize) -> Option<Vec<u8>> {
    let path = path.canonicalize().ok()?;
    if !path.starts_with(root.canonicalize().ok()?) || !path.is_file() {
        return None;
    }
    let before_open = fs::metadata(&path).ok()?;
    if !before_open.is_file() || before_open.len() > limit as u64 {
        return None;
    }
    let file = File::open(path).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > limit as u64 {
        return None;
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(limit as u64 + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() <= limit).then_some(bytes)
}

#[derive(Clone, Copy)]
enum Slot {
    Icon,
    Wordmark,
    Backdrop,
}

struct CachedFile {
    path: PathBuf,
    slot: Slot,
    rank: u8,
    modified: Option<SystemTime>,
}

// Steam clients use appid/file, appid/revision/file, and older appid_file names.
fn cache_files(root: &Path, id: u32) -> Vec<CachedFile> {
    fn classify(stem: &str) -> Option<(Slot, u8)> {
        Some(match stem {
            "icon" | "clienticon" => (Slot::Icon, 0),
            name if name.len() == 40 && name.bytes().all(|c| c.is_ascii_hexdigit()) => {
                (Slot::Icon, 0)
            }
            "logo" | "library_logo" => (Slot::Wordmark, 0),
            name if name.starts_with("logo_") => (Slot::Wordmark, 1),
            "library_hero" => (Slot::Backdrop, 0),
            "library_header" | "header" => (Slot::Backdrop, 1),
            _ => return None,
        })
    }

    let mut files = Vec::new();
    let mut add = |path: PathBuf, stem: &str| {
        let Some((slot, rank)) = classify(stem) else {
            return;
        };
        let Ok(meta) = path.symlink_metadata() else {
            return;
        };
        if meta.is_file() {
            files.push(CachedFile {
                path,
                slot,
                rank,
                modified: meta.modified().ok(),
            });
        }
    };
    let app = root.join(id.to_string());
    for dir in std::iter::once(app.clone()).chain(directories(&app)) {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("");
            if matches!(ext.to_ascii_lowercase().as_str(), "jpg" | "jpeg" | "png") {
                let stem = path
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_ascii_lowercase();
                add(path, &stem);
            }
        }
    }
    for stem in [
        "icon",
        "clienticon",
        "logo",
        "logo_english",
        "library_logo",
        "library_hero",
        "library_header",
        "header",
    ] {
        for extension in ["png", "jpg", "jpeg"] {
            add(root.join(format!("{id}_{stem}.{extension}")), stem);
        }
    }
    files.sort_by(|a, b| {
        a.rank
            .cmp(&b.rank)
            .then(b.modified.cmp(&a.modified))
            .then(a.path.cmp(&b.path))
    });
    files
}

fn cached_image(bytes: &[u8], slot: Slot) -> Option<RgbaImage> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    if !matches!(reader.format(), Some(ImageFormat::Jpeg | ImageFormat::Png)) {
        return None;
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(96 * 1024 * 1024);
    reader.limits(limits);
    let image = reader.decode().ok()?;
    if matches!(slot, Slot::Icon) && image.width() != image.height() {
        return None;
    }
    Some(image.into_rgba8())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn ignores_a_named_pipe_in_an_artwork_slot() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().to_owned();
        let path = root.join("MenuBack.xnb");
        assert!(std::process::Command::new("mkfifo")
            .arg(&path)
            .status()
            .unwrap()
            .success());
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(read_asset(&root, &path, 1024).is_none());
        });
        assert!(rx.recv_timeout(std::time::Duration::from_secs(3)).unwrap());
    }

    #[test]
    fn resolves_cache_slots_independently_with_flat_and_revision_layouts() {
        let temp = tempfile::tempdir().unwrap();
        let cache = temp.path().join("appcache/librarycache");
        let app = cache.join("675210");
        let revision = app.join("test-revision");
        fs::create_dir_all(&revision).unwrap();
        RgbaImage::new(16, 16)
            .save(app.join("00112233445566778899aabbccddeeff00112233.png"))
            .unwrap();
        RgbaImage::new(7, 2)
            .save(revision.join("logo.png"))
            .unwrap();
        fs::write(revision.join("library_hero.jpg"), b"incomplete download").unwrap();
        RgbaImage::new(12, 4)
            .save(cache.join("675210_header.png"))
            .unwrap();
        let sources = Sources {
            steam: vec![temp.path().to_owned()],
            content: HashMap::new(),
        };
        let art = sources.load(Game::Cmw);
        assert_eq!(art.icon.unwrap().dimensions(), (16, 16));
        assert_eq!(art.wordmark.unwrap().dimensions(), (7, 2));
        assert_eq!(art.backdrop.unwrap().dimensions(), (12, 4));
        assert!(sources.load(Game::Cmz).icon.is_none());
        assert!(sources.load_resurrection().backdrop.is_none());
    }

    #[test]
    #[ignore = "requires both original games installed in the specified Steam client"]
    fn reads_owned_game_menu_art() {
        use sha2::{Digest, Sha256};
        let steam = std::env::var_os("CMLAUNCHER_TEST_ART_STEAM").expect("set the Steam client root");
        let temp = tempfile::tempdir().unwrap();
        let store = LauncherStore::new(temp.path().to_owned());
        let sources = Sources::discover(&store, Some(Path::new(&steam)));
        for game in Game::ALL {
            let content = sources
                .content(game)
                .first()
                .expect("game Content directory");
            let sheet = fs::read(content.join("UI/SpriteSheet.xnb")).unwrap();
            let logo = xnb::sprite(&sheet, "Logo").unwrap();
            let menu = if game == Game::Cmz {
                "UI/Screens/MenuBack.xnb"
            } else {
                "UI/MenuBack.xnb"
            };
            let background = xnb::texture(&fs::read(content.join(menu)).unwrap()).unwrap();
            let art = sources.load(game);
            let logo_hash = Sha256::digest(logo.as_raw());
            let background_hash = Sha256::digest(background.as_raw());
            assert_eq!(Sha256::digest(art.wordmark.unwrap().as_raw()), logo_hash);
            assert_eq!(
                Sha256::digest(art.backdrop.unwrap().as_raw()),
                background_hash
            );
            println!(
                "{game:?}: named Logo {:?}, menu {:?}, cached icon {:?}",
                logo.dimensions(),
                background.dimensions(),
                art.icon.map(|i| i.dimensions())
            );
            println!("{game:?}: RGBA SHA-256 logo {logo_hash:x}, menu {background_hash:x}");
        }
    }
}
