use super::*;
use image::Rgba;
use std::collections::HashSet;

fn synthetic_terrain(directory: &Path, red: u8) -> PathBuf {
    let file = directory.join("terrain/reach/diffuse-alpha/mip-00.png");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    let atlas = RgbaImage::from_fn(64, 64, |x, y| {
        let tile = y / 8 * 8 + x / 8;
        Rgba([red, tile as u8, (255 - tile) as u8, 255])
    });
    atlas.save(&file).unwrap();
    file
}

fn icon<'a>(icons: &'a Icons, key: &str) -> &'a RgbaImage {
    &icons.iter().find(|(k, _)| *k == key).unwrap().1
}

#[test]
fn empty_library_keeps_all_legacy_choices_distinct() {
    let dir = tempfile::tempdir().unwrap();
    assert!(load(&[], &[], dir.path()).is_none());
    assert!(!dir.path().join(CACHE_FILE).exists());
    let badges = fallbacks();
    assert_eq!(badges.len(), 44);
    assert_eq!(
        badges
            .iter()
            .map(|(key, _)| key)
            .collect::<HashSet<_>>()
            .len(),
        44
    );
    assert_eq!(
        badges
            .iter()
            .map(|(_, im)| im.as_raw())
            .collect::<HashSet<_>>()
            .len(),
        44
    );
    assert_eq!(icon(&badges, "Grass.png").dimensions(), (SIZE, SIZE));
    assert_eq!(icon(&badges, "Lantern.png").get_pixel(0, 0)[3], 0);
}

#[test]
fn prepared_tiles_source_changes_and_offline_cache() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("assets");
    let cache = dir.path().join("artwork");
    let roots = [source.clone()];
    let png = synthetic_terrain(&source, 180);
    let first = load(&[], &roots, &cache).unwrap();
    let grass = icon(&first, "Grass.png");
    // The top draws tile 2 and the front draws tile 1. Opaque top lighting is neutral.
    assert_eq!(grass.get_pixel(32, 14), &Rgba([180, 2, 253, 255]));
    assert_eq!(grass.get_pixel(21, 34)[0], (180 * 232 / 255) as u8);
    assert_eq!(grass.get_pixel(21, 34)[3], 255);
    assert_eq!(grass.get_pixel(0, 0)[3], 0);
    assert_eq!(load(&[], &[], &cache).unwrap(), first);
    synthetic_terrain(&source, 80);
    let second = load(&[], &roots, &cache).unwrap();
    assert_eq!(icon(&second, "Grass.png").get_pixel(32, 14)[0], 80);
    fs::write(&png, b"invalid image").unwrap();
    assert!(load(&[], &roots, &cache).is_none());
    fs::remove_file(&png).unwrap();
    assert_eq!(load(&[], &roots, &cache).unwrap(), second);
    let cache_file = cache.join(CACHE_FILE);
    let mut damaged = fs::read(&cache_file).unwrap();
    *damaged.last_mut().unwrap() ^= 1;
    fs::write(cache_file, damaged).unwrap();
    assert!(load(&[], &roots, &cache).is_none());
}

#[test]
#[ignore = "requires CM_TEST_BLOCK_CONTENT and CM_TEST_BLOCK_ASSETS from the same local installation"]
fn owned_content_matches_prepared_terrain() {
    let content =
        PathBuf::from(std::env::var_os("CM_TEST_BLOCK_CONTENT").expect("CastleMiner Z Content"));
    let assets =
        PathBuf::from(std::env::var_os("CM_TEST_BLOCK_ASSETS").expect("Prepared Redux assets"));
    let dir = tempfile::tempdir().unwrap();
    let original = load(&[content], &[], &dir.path().join("original"))
        .expect("Read the installed terrain XNB");
    let prepared =
        load(&[], &[assets], &dir.path().join("prepared")).expect("Read the converted sheet");
    assert_eq!(original.len(), 44);
    assert_eq!(original, prepared);
    for (name, image) in &original {
        assert!(image.pixels().any(|pixel| pixel[3] != 0), "{name} is blank");
    }
}
