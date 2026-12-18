use super::{Block, SIZE};
use image::{Pixel, Rgba, RgbaImage};

// Two samples per output axis smooth the slanted cube edges and thin glass frames.
// Faces are drawn from back to front so the far sides remain visible through transparent tiles.
struct Face {
    origin: [i32; 2],
    across: [i32; 2],
    down: [i32; 2],
    material: usize, // side, top, bottom
    light: u16,
}

const fn face(
    origin: [i32; 2],
    across: [i32; 2],
    down: [i32; 2],
    material: usize,
    light: u16,
) -> Face {
    Face {
        origin,
        across,
        down,
        material,
        light,
    }
}

const FACES: [Face; 6] = [
    face([64, 70], [56, 28], [-56, 28], 2, 190),
    face([64, 2], [56, 28], [0, 68], 0, 207),
    face([8, 30], [56, -28], [0, 68], 0, 198),
    face([8, 30], [56, 28], [0, 68], 0, 232),
    face([64, 58], [56, -28], [0, 68], 0, 216),
    face([64, 2], [56, 28], [-56, 28], 1, 255),
];

pub(super) fn cube(atlas: &RgbaImage, tiles: [u8; 3]) -> RgbaImage {
    lit_cube(atlas, tiles, None)
}

pub(super) fn lit_cube(
    atlas: &RgbaImage,
    tiles: [u8; 3],
    lamp: Option<(&RgbaImage, [u8; 3])>,
) -> RgbaImage {
    let mut sample = RgbaImage::new(2 * SIZE, 2 * SIZE);
    let tile_size = atlas.width() / 8;
    for f in &FACES {
        let tile = u32::from(tiles[f.material]);
        let tile_x = tile % 8 * tile_size;
        let tile_y = tile / 8 * tile_size;
        let [x0, y0] = f.origin;
        let [ux, uy] = f.across;
        let [vx, vy] = f.down;
        let determinant = (ux * vy - uy * vx) as f32;
        for y in (y0 + uy.min(0) + vy.min(0))..(y0 + uy.max(0) + vy.max(0)) {
            for x in (x0 + ux.min(0) + vx.min(0))..(x0 + ux.max(0) + vx.max(0)) {
                let dx = (x - x0) as f32 + 0.5;
                let dy = (y - y0) as f32 + 0.5;
                let u = (dx * vy as f32 - dy * vx as f32) / determinant;
                let v = (dy * ux as f32 - dx * uy as f32) / determinant;
                if !(0.0..1.0).contains(&u) || !(0.0..1.0).contains(&v) {
                    continue;
                }
                let (s, t) = if f.material == 0 {
                    (u, v)
                } else {
                    (1.0 - v, u)
                };
                let sx = tile_x + ((s * tile_size as f32) as u32).min(tile_size - 1);
                let sy = tile_y + ((t * tile_size as f32) as u32).min(tile_size - 1);
                let mut color = *atlas.get_pixel(sx, sy);
                for channel in &mut color.0[..3] {
                    *channel = (u16::from(*channel) * f.light / 255) as u8;
                }
                if let Some((mask, tint)) = lamp {
                    let glow = u16::from(mask.get_pixel(sx, sy)[1]);
                    for (channel, lit) in color.0[..3].iter_mut().zip(tint) {
                        *channel = ((u16::from(*channel) * (255 - glow) + u16::from(lit) * glow)
                            / 255) as u8;
                    }
                }
                sample.get_pixel_mut(x as u32, y as u32).blend(&color);
            }
        }
    }
    RgbaImage::from_fn(SIZE, SIZE, |x, y| {
        let mut premultiplied = [0u32; 3];
        let mut alpha = 0u32;
        for dy in 0..2 {
            for dx in 0..2 {
                let pixel = sample.get_pixel(x * 2 + dx, y * 2 + dy);
                let weight = u32::from(pixel[3]);
                alpha += weight;
                for (sum, &value) in premultiplied.iter_mut().zip(&pixel.0) {
                    *sum += u32::from(value) * weight;
                }
            }
        }
        let [r, g, b] = premultiplied.map(|v| ((v + alpha / 2) / alpha.max(1)) as u8);
        Rgba([r, g, b, ((alpha + 2) / 4) as u8])
    })
}

/// Small letterforms drawn directly by CMLauncher for its empty-library badges.
fn glyph(letter: u8) -> [u8; 5] {
    match letter {
        b'A' => [2, 5, 7, 5, 5],
        b'B' => [6, 5, 6, 5, 6],
        b'C' => [3, 4, 4, 4, 3],
        b'D' => [6, 5, 5, 5, 6],
        b'E' => [7, 4, 6, 4, 7],
        b'F' => [7, 4, 6, 4, 4],
        b'G' => [3, 4, 5, 5, 3],
        b'I' => [7, 2, 2, 2, 7],
        b'K' => [5, 5, 6, 5, 5],
        b'L' => [4, 4, 4, 4, 7],
        b'M' => [5, 7, 7, 5, 5],
        b'N' => [5, 7, 7, 7, 5],
        b'O' => [2, 5, 5, 5, 2],
        b'R' => [6, 5, 6, 5, 5],
        b'S' => [3, 4, 2, 1, 6],
        b'T' => [7, 2, 2, 2, 2],
        b'U' => [5, 5, 5, 5, 7],
        b'V' => [5, 5, 5, 5, 2],
        b'W' => [5, 5, 7, 7, 5],
        b'4' => [5, 5, 7, 1, 1],
        _ => [0; 5],
    }
}

pub(super) fn badge(block: &Block) -> RgbaImage {
    let base = block.color.to_be_bytes();
    let mut image = RgbaImage::from_fn(SIZE, SIZE, |x, y| {
        let edge_x = x.min(SIZE - 1 - x);
        let edge_y = y.min(SIZE - 1 - y);
        if edge_x < 3 || edge_y < 3 || edge_x + edge_y < 12 {
            return Rgba([0; 4]);
        }
        // A narrow rim and two initials distinguish a badge from a textured game block.
        let brightness = if edge_x < 5 || edge_y < 5 || edge_x + edge_y < 15 {
            255
        } else {
            175
        };
        let channel = |value: u8| (u16::from(value) * brightness / 255) as u8;
        Rgba([channel(base[1]), channel(base[2]), channel(base[3]), 255])
    });
    for (index, &letter) in block.label.iter().enumerate() {
        for (row, mask) in glyph(letter).iter().enumerate() {
            for col in 0..3 {
                if mask & (4 >> col) != 0 {
                    let left = 18 + index as u32 * 16 + col * 4;
                    let top = 22 + row as u32 * 4;
                    for y in top..top + 4 {
                        for x in left..left + 4 {
                            image.put_pixel(x, y, Rgba([244, 246, 248, 255]));
                        }
                    }
                }
            }
        }
    }
    image
}
