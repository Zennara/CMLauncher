//! Installation-picker thumbnails. The launcher supplies labels and terrain tile addresses.
//! All game pixels come from a local Content folder, prepared Redux terrain, or this user's cache.

mod draw;
mod warfare;
pub use warfare::{icon_label, load_warfare};
#[cfg(test)]
mod tests;

use image::{ImageFormat, ImageReader, RgbaImage};
use launcher_core::{create_safe_dir, ensure_no_links};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, Cursor, Read, Write},
    path::{Path, PathBuf},
};

const SIZE: u32 = 64;
const ICON_BYTES: usize = SIZE as usize * SIZE as usize * 4;
const MAX_SOURCE: u64 = 32 * 1024 * 1024;
const CACHE_FILE: &str = "block-thumbnails.bin";
// Bump when the renderer, saved-key order, or face mapping changes.
const CACHE_VERSION: &[u8; 8] = b"CATBLOCK";
const RECIPE: u8 = 1;
const CACHE_HEADER: usize = CACHE_VERSION.len() + 1 + 32 + 32;

struct Block {
    key: &'static str,
    label: &'static [u8; 2],
    color: u32,
    // Side, top and bottom indices in the original 8 x 8 diffuse atlas.
    tiles: [u8; 3],
}

const fn block(key: &'static str, label: &'static [u8; 2], color: u32, tiles: [u8; 3]) -> Block {
    Block {
        key,
        label,
        color,
        tiles,
    }
}

// The .png names are persisted in installation metadata, including installations from the WPF launcher.
const BLOCKS: &[Block] = &[
    block("Bedrock.png", b"BR", 0x596474, [12; 3]),
    block("Bloodstone.png", b"BS", 0x9d3952, [19; 3]),
    block("BloodstoneCrate.png", b"BC", 0x843a50, [39; 3]),
    block("C4.png", b"C4", 0x797d45, [29, 30, 30]),
    block("CoalOre.png", b"CO", 0x475368, [9; 3]),
    block("CopperCrate.png", b"CC", 0x9d6046, [35; 3]),
    block("CopperOre.png", b"CU", 0xae6342, [8; 3]),
    block("CopperWall.png", b"CW", 0x955335, [22; 3]),
    block("Crate.png", b"CR", 0x8a6342, [25; 3]),
    block("DiamondCrate.png", b"DC", 0x427c91, [38; 3]),
    block("DiamondOre.png", b"DI", 0x397f9d, [10; 3]),
    block("DiamondWall.png", b"DW", 0x39828c, [24; 3]),
    block("Dirt.png", b"DT", 0x82593d, [0; 3]),
    block("GoldCrate.png", b"GC", 0x997637, [37; 3]),
    block("GoldOre.png", b"AU", 0xaa7c30, [6; 3]),
    block("GoldWall.png", b"GW", 0x987528, [23; 3]),
    block("Grass.png", b"GR", 0x4f824d, [1, 2, 0]),
    block("Ice.png", b"IC", 0x4f8aa1, [14; 3]),
    block("IronCrate.png", b"FC", 0x627781, [36; 3]),
    block("IronOre.png", b"FE", 0x71685d, [7; 3]),
    block("IronWall.png", b"FW", 0x647587, [21; 3]),
    block("IronWindow.png", b"IW", 0x516d7c, [33; 3]),
    block("Lantern.png", b"LN", 0x9e713c, [4; 3]),
    block("LanternFancy.png", b"LF", 0x987244, [41; 3]),
    block("Lava.png", b"LV", 0xb45937, [11; 3]),
    block("Leaves.png", b"LE", 0x437958, [17; 3]),
    block("Log.png", b"LG", 0x765c42, [15, 16, 16]),
    block("LootBlock.png", b"LB", 0x6276aa, [42; 3]),
    block("LuckyLootBlock.png", b"LL", 0x897049, [43; 3]),
    block("RespawnBeacon.png", b"RB", 0x338385, [40; 3]),
    block("Rock.png", b"RK", 0x657083, [5; 3]),
    block("Sand.png", b"SD", 0x9c794d, [3; 3]),
    block("Snow.png", b"SN", 0x748b9e, [13; 3]),
    block("SpaceGoo.png", b"SG", 0x667c50, [26; 3]),
    block("SpaceRock.png", b"SR", 0x596181, [20; 3]),
    block("SpawnerAlien.png", b"SA", 0x527a62, [48; 3]),
    block("SpawnerBoss.png", b"SB", 0x94505b, [50; 3]),
    block("SpawnerMonster.png", b"SM", 0x745b80, [46; 3]),
    block("StickWindow.png", b"SW", 0x866b49, [32; 3]),
    block("StoneCrate.png", b"SC", 0x6d7276, [34; 3]),
    block("TeleportStation.png", b"TS", 0x526cab, [44; 3]),
    block("TNT.png", b"TN", 0xab4d44, [27, 28, 28]),
    block("Window.png", b"WN", 0x597f91, [31; 3]),
    block("Wood.png", b"WD", 0x896845, [18; 3]),
];

pub type Icons = Vec<(&'static str, RgbaImage)>;

/// Original two-letter CMLauncher badges keep every picker choice usable before a game is installed.
pub fn fallbacks() -> Icons {
    BLOCKS.iter().map(|b| (b.key, draw::badge(b))).collect()
}

struct Cache {
    source: [u8; 32],
    icons: Icons,
}

fn read_limited(path: &Path, limit: u64) -> Option<Vec<u8>> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > limit {
        return None;
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    File::open(path)
        .ok()?
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= limit).then_some(bytes)
}

fn read_cache(path: &Path, keys: impl ExactSizeIterator<Item = &'static str>) -> Option<Cache> {
    ensure_no_links(path).ok()?;
    let length = CACHE_HEADER + ICON_BYTES * keys.len();
    let bytes = read_limited(path, length as u64)?;
    if bytes.len() != length || &bytes[..8] != CACHE_VERSION || bytes[8] != RECIPE {
        return None;
    }
    let source = bytes[9..41].try_into().ok()?;
    let pixels = &bytes[CACHE_HEADER..];
    if Sha256::digest(pixels)[..] != bytes[41..CACHE_HEADER] {
        return None;
    }
    let icons = keys
        .zip(pixels.chunks_exact(ICON_BYTES))
        .map(|(key, rgba)| Some((key, RgbaImage::from_raw(SIZE, SIZE, rgba.to_vec())?)))
        .collect::<Option<_>>()?;
    Some(Cache { source, icons })
}

fn write_cache(directory: &Path, source: &[u8; 32], icons: &Icons) -> anyhow::Result<()> {
    let path = directory.join(CACHE_FILE);
    create_safe_dir(directory)?;
    ensure_no_links(&path)?;
    let mut file = tempfile::NamedTempFile::new_in(directory)?;
    let mut checksum = Sha256::new();
    for (_, icon) in icons {
        checksum.update(icon.as_raw());
    }
    file.write_all(CACHE_VERSION)?;
    file.write_all(&[RECIPE])?;
    file.write_all(source)?;
    file.write_all(&checksum.finalize())?;
    for (_, icon) in icons {
        file.write_all(icon.as_raw())?;
    }
    file.flush()?;
    file.persist(path).map_err(|e| e.error)?;
    Ok(())
}

fn prepared_terrain(bytes: &[u8]) -> Option<RgbaImage> {
    let mut reader = ImageReader::with_format(Cursor::new(bytes), ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(64 * 1024 * 1024);
    reader.limits(limits);
    Some(reader.decode().ok()?.to_rgba8())
}

/// Content directories and Redux assets directories are supplied by the launcher's game discovery.
/// This performs disk I/O and belongs on the artwork worker. A cache write failure still returns art.
pub fn load(
    content_roots: &[PathBuf],
    prepared_asset_roots: &[PathBuf],
    cache_root: &Path,
) -> Option<Icons> {
    let originals = content_roots.iter().flat_map(|root| {
        ["ReachContent", "HiDefContent"]
            .map(|profile| root.join(profile).join("Terrain/Textures.xnb"))
    });
    let prepared = prepared_asset_roots.iter().flat_map(|root| {
        ["reach", "hidef"].map(|profile| {
            root.join("terrain")
                .join(profile)
                .join("diffuse-alpha/mip-00.png")
        })
    });
    load_set(
        originals.chain(prepared),
        cache_root,
        BLOCKS.iter().map(|b| b.key),
        |path, bytes| {
            let atlas = if path.extension()? == "xnb" {
                crate::local_art::xnb::terrain_diffuse(bytes).ok()?
            } else {
                prepared_terrain(bytes)?
            };
            valid_atlas(&atlas).then(|| {
                BLOCKS
                    .iter()
                    .map(|b| (b.key, draw::cube(&atlas, b.tiles)))
                    .collect()
            })
        },
    )
}

fn valid_atlas(atlas: &RgbaImage) -> bool {
    atlas.width() >= 8 && atlas.width() == atlas.height() && atlas.width() % 8 == 0
}

fn load_set(
    sources: impl Iterator<Item = PathBuf>,
    cache_root: &Path,
    keys: impl ExactSizeIterator<Item = &'static str>,
    render: impl Fn(&Path, &[u8]) -> Option<Icons>,
) -> Option<Icons> {
    let cache = read_cache(&cache_root.join(CACHE_FILE), keys);
    let mut found_source = false;
    for path in sources {
        match fs::metadata(&path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            _ => found_source = true,
        }
        let Some(bytes) = read_limited(&path, MAX_SOURCE) else {
            continue;
        };
        let source = Sha256::digest(&bytes).into();
        if cache.as_ref().is_some_and(|c| c.source == source) {
            return cache.map(|c| c.icons);
        }
        let Some(icons) = render(&path, &bytes) else {
            continue;
        };
        let _ = write_cache(cache_root, &source, &icons);
        return Some(icons);
    }
    // A disconnected source can use its last verified local thumbnails. A changed, unsupported
    // source must not appear to have produced an older set.
    if found_source {
        None
    } else {
        cache.map(|c| c.icons)
    }
}
