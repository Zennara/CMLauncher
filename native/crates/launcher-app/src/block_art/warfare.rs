//! CastleMiner Warfare 1.0.0.2, BlockPickerScreen.SetupBlockSets and BlockType.
//! Only additional placeable materials. The yellow lamp shares CMZ's Lantern.
use super::{draw, load_set, valid_atlas, Icons};
use std::path::{Path, PathBuf};

struct Material {
    key: &'static str,
    label: &'static str,
    tiles: [u8; 3],
    glow: Option<[u8; 3]>,
}

const fn solid(key: &'static str, label: &'static str, tile: u8) -> Material {
    Material {
        key,
        label,
        tiles: [tile; 3],
        glow: None,
    }
}

const fn lamp(key: &'static str, label: &'static str, tint: [u8; 3]) -> Material {
    Material {
        glow: Some(tint),
        ..solid(key, label, 4)
    }
}

const MATERIALS: &[Material] = &[
    solid("CmwLakeBed.png", "Lake Bed", 24),
    solid("CmwAdobe.png", "Adobe", 38),
    solid("CmwCammo.png", "Cammo", 37),
    solid("CmwLogWalls.png", "Log Walls", 25),
    solid("CmwWoodTiles.png", "Wood Tiles", 28),
    solid("CmwAsphalt.png", "Asphalt", 19),
    solid("CmwConcrete.png", "Concrete", 22),
    solid("CmwPlaster.png", "Plaster", 26),
    solid("CmwStoneBricks.png", "Stone Bricks", 29),
    solid("CmwLardBlueTile.png", "Lard Blue Tile", 23),
    solid("CmwCheckerboardTile.png", "Checkerboard Tile", 21),
    solid("CmwIvoryTiles.png", "Ivory Tiles", 34),
    Material {
        tiles: [31, 32, 32],
        ..solid("CmwColumn.png", "Column", 31)
    },
    solid("CmwPolishedMarble.png", "Polished Marble", 27),
    lamp("CmwRedLamp.png", "Red Lamp", [255, 153, 153]),
    lamp("CmwGreenLamp.png", "Green Lamp", [153, 255, 153]),
    lamp("CmwBlueLamp.png", "Blue Lamp", [153, 153, 255]),
    solid("CmwDiamondPlate.png", "Diamond Plate", 30),
    solid(
        "CmwStainlessSteelColumns.png",
        "Stainless Steel Columns",
        35,
    ),
    solid("CmwChrome.png", "Chrome", 36),
    solid("CmwBrushedMetal.png", "Brushed Metal", 20),
    solid("CmwOnyx.png", "Onyx", 33),
    solid("CmwOilFountain.png", "Oil Fountain", 40),
    solid("CmwWaterFountain.png", "Water Fountain", 39),
    solid("CmwLavaFountain.png", "Lava Fountain", 6),
];

pub fn icon_label(key: &str) -> &str {
    MATERIALS
        .iter()
        .find(|material| material.key == key)
        .map_or(key, |material| material.label)
}

pub fn load_warfare(content: &[PathBuf], cache_root: &Path) -> Option<Icons> {
    load_set(
        content.iter().map(|root| root.join("Terrain/Textures.xnb")),
        &cache_root.join("cmw"),
        MATERIALS.iter().map(|m| m.key),
        |_, bytes| {
            let (atlas, lights) = crate::local_art::xnb::terrain_atlas(bytes, true).ok()?;
            let lights = lights?;
            if !valid_atlas(&atlas) || atlas.dimensions() != lights.dimensions() {
                return None;
            }
            Some(
                MATERIALS
                    .iter()
                    .map(|m| {
                        let lamp = m.glow.map(|tint| (&lights, tint));
                        (m.key, draw::lit_cube(&atlas, m.tiles, lamp))
                    })
                    .collect(),
            )
        },
    )
}
