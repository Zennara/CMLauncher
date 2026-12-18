//! Read the three XNA content types used for local launcher artwork.
use anyhow::{bail, ensure, Context, Result};
use image::{codecs::dds::DdsDecoder, DynamicImage, RgbaImage};
use lzxd::{Lzxd, WindowSize};
use std::{borrow::Cow, io::Read};

pub(super) const MAX_BYTES: usize = 64 * 1024 * 1024;
const MAX_SIDE: u32 = 4096;
const TEXTURE: &str = "Microsoft.Xna.Framework.Content.Texture2DReader";
const SHEET: &str = "DNA.Drawing.SpriteManager+SpriteManagerReader";
const ARRAY: &str = "Microsoft.Xna.Framework.Content.ArrayReader";

struct Input<'a>(&'a [u8]);

impl<'a> Input<'a> {
    fn take(&mut self, count: usize) -> Result<&'a [u8]> {
        let (head, tail) = self.0.split_at_checked(count).context("Truncated XNB")?;
        self.0 = tail;
        Ok(head)
    }

    fn integer(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into()?))
    }

    fn varint(&mut self) -> Result<usize> {
        let mut value = 0u32;
        for shift in (0..=28).step_by(7) {
            let byte = self.take(1)?[0];
            ensure!(shift < 28 || byte < 16, "Invalid XNB integer");
            value |= u32::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Ok(value as usize);
            }
        }
        bail!("Invalid XNB integer")
    }

    fn string(&mut self) -> Result<&'a str> {
        let size = self.varint()?;
        ensure!(size <= 4096, "XNB string too long");
        Ok(std::str::from_utf8(self.take(size)?)?)
    }

    fn object<'b>(&mut self, readers: &'b [&str]) -> Result<&'b str> {
        let id = self.varint()?.checked_sub(1).context("Null XNB object")?;
        readers.get(id).copied().context("Invalid XNB type reader")
    }
}

// XNA divides its LZX stream into 32 KiB frames. The extended header gives
// the actual output size of a short frame and the compressed input length.
fn payload(bytes: &[u8]) -> Result<Cow<'_, [u8]>> {
    let mut input = Input(bytes);
    ensure!(
        bytes.len() <= MAX_BYTES && input.take(3)? == b"XNB",
        "Invalid XNB"
    );
    let version = input.take(3)?;
    ensure!(
        matches!(version[1], 4 | 5) && version[2] & !0x81 == 0,
        "Unsupported XNB version or compression"
    );
    ensure!(
        input.integer()? as usize == bytes.len(),
        "XNB size mismatch"
    );
    if version[2] & 0x80 == 0 {
        return Ok(Cow::Borrowed(input.0));
    }
    let size = input.integer()? as usize;
    ensure!(
        size != 0 && size <= MAX_BYTES,
        "Invalid decompressed XNB size"
    );
    let mut decoder = Lzxd::new(WindowSize::KB64);
    let mut body = Vec::with_capacity(size);
    while body.len() < size {
        let mut header = input.take(2)?;
        let mut output_size = (32 * 1024).min(size - body.len());
        if header[0] == 0xff {
            output_size = usize::from(u16::from_be_bytes([header[1], input.take(1)?[0]]));
            header = input.take(2)?;
        }
        let compressed_size = usize::from(u16::from_be_bytes(header.try_into()?));
        ensure!(
            compressed_size > 0
                && (1..=32768).contains(&output_size)
                && output_size <= size - body.len(),
            "Invalid XNB frame"
        );
        let decoded = decoder.decompress_next(input.take(compressed_size)?, output_size)?;
        ensure!(decoded.len() == output_size, "Incomplete XNB frame");
        body.extend_from_slice(decoded);
    }
    Ok(Cow::Owned(body))
}

struct Texture<'a> {
    format: u32,
    width: u32,
    height: u32,
    pixels: &'a [u8],
}

impl<'a> Texture<'a> {
    fn read(input: &mut Input<'a>, readers: &[&str]) -> Result<Self> {
        ensure!(input.object(readers)? == TEXTURE, "Expected an XNB texture");
        let format = input.integer()?;
        let width = input.integer()?;
        let height = input.integer()?;
        ensure!(
            (1..=MAX_SIDE).contains(&width) && (1..=MAX_SIDE).contains(&height),
            "Invalid XNB dimensions"
        );
        let mips = input.integer()?;
        ensure!(
            (1..=width.max(height).ilog2() + 1).contains(&mips),
            "Invalid XNB mip count"
        );
        let mut first = &[][..];
        for level in 0..mips {
            let w = (width >> level).max(1);
            let h = (height >> level).max(1);
            let bytes = match format {
                0 => w * h * 4,
                4 => w.div_ceil(4) * h.div_ceil(4) * 8,
                5 | 6 => w.div_ceil(4) * h.div_ceil(4) * 16,
                _ => bail!("Unsupported XNA texture format {format}"),
            };
            ensure!(input.integer()? == bytes, "Invalid XNB texture size");
            let pixels = input.take(bytes as usize)?;
            if level == 0 {
                first = pixels;
            }
        }
        Ok(Self {
            format,
            width,
            height,
            pixels: first,
        })
    }

    fn decode(&self) -> Result<RgbaImage> {
        if self.format == 0 {
            return RgbaImage::from_raw(self.width, self.height, self.pixels.to_vec())
                .context("Invalid RGBA texture");
        }
        // Supply the DDS decoder with a top-level DXT surface. Its input
        // dimensions must be whole blocks, even for smaller edge mips.
        let w = self.width.next_multiple_of(4);
        let h = self.height.next_multiple_of(4);
        let fourcc = match self.format {
            4 => b"DXT1",
            5 => b"DXT3",
            6 => b"DXT5",
            _ => bail!("Unsupported DXT format"),
        };
        let mut header = [0u8; 128];
        header[..4].copy_from_slice(b"DDS ");
        for (offset, value) in [
            (4, 124),
            (8, 0x81007),
            (12, h),
            (16, w),
            (20, self.pixels.len() as u32),
            (76, 32),
            (80, 4),
            (108, 0x1000),
        ] {
            header[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        }
        header[84..88].copy_from_slice(fourcc);
        let decoder = DdsDecoder::new(header.as_slice().chain(self.pixels))?;
        let mut rgba = DynamicImage::from_decoder(decoder)?.into_rgba8();
        // The image crate returns RGB for DXT1, including its transparent
        // selector. Restore XNA's BC1 alpha for cutout blocks and sprites.
        if self.format == 4 {
            for (index, block) in self.pixels.chunks_exact(8).enumerate() {
                let a = u16::from_le_bytes([block[0], block[1]]);
                let b = u16::from_le_bytes([block[2], block[3]]);
                if a <= b {
                    let selectors = u32::from_le_bytes(block[4..8].try_into()?);
                    let x = index as u32 % (w / 4) * 4;
                    let y = index as u32 / (w / 4) * 4;
                    for i in 0..16 {
                        if (selectors >> (2 * i)) & 3 == 3 {
                            rgba.put_pixel(x + i % 4, y + i / 4, image::Rgba([0; 4]));
                        }
                    }
                }
            }
        }
        if w != self.width || h != self.height {
            rgba = image::imageops::crop_imm(&rgba, 0, 0, self.width, self.height).to_image();
        }
        Ok(rgba)
    }
}

fn object(body: &[u8]) -> Result<(Vec<&str>, Input<'_>)> {
    let mut input = Input(body);
    let count = input.varint()?;
    ensure!((1..=64).contains(&count), "Invalid XNB reader count");
    let mut readers = Vec::with_capacity(count);
    for _ in 0..count {
        let name = input.string()?;
        readers.push(name.split(',').next().unwrap_or(name));
        input.integer()?;
    }
    ensure!(input.varint()? == 0, "Unexpected shared XNB resources");
    Ok((readers, input))
}

pub(super) fn texture(bytes: &[u8]) -> Result<RgbaImage> {
    let body = payload(bytes)?;
    let (readers, mut input) = object(&body)?;
    let texture = Texture::read(&mut input, &readers)?;
    ensure!(input.0.is_empty(), "Trailing texture data");
    texture.decode()
}

pub(super) fn sprite(bytes: &[u8], key: &str) -> Result<RgbaImage> {
    let body = payload(bytes)?;
    let (readers, mut input) = object(&body)?;
    ensure!(
        input.object(&readers)? == SHEET,
        "Expected a named sprite sheet"
    );
    let texture = Texture::read(&mut input, &readers)?;
    let count = input.integer()?;
    ensure!(count <= 4096, "Invalid sprite count");
    let mut selected = None;
    for _ in 0..count {
        let name = input.string()?;
        let x = input.integer()?;
        let y = input.integer()?;
        let w = input.integer()?;
        let h = input.integer()?;
        if name == key {
            ensure!(
                w > 0
                    && h > 0
                    && x.checked_add(w).is_some_and(|v| v <= texture.width)
                    && y.checked_add(h).is_some_and(|v| v <= texture.height),
                "Invalid sprite rectangle"
            );
            selected = Some((x, y, w, h));
        }
    }
    ensure!(input.0.is_empty(), "Trailing sprite data");
    let (x, y, w, h) = selected.context("Sprite absent from sheet")?;
    let image = texture.decode()?;
    let mut sprite = image::imageops::crop_imm(&image, x, y, w, h).to_image();
    // SpriteBatch uses premultiplied color. Our UI accepts straight RGBA.
    for pixel in sprite.pixels_mut() {
        let a = u32::from(pixel[3]);
        if (1..255).contains(&a) {
            for c in &mut pixel.0[..3] {
                *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    Ok(sprite)
}

pub(crate) fn terrain_diffuse(bytes: &[u8]) -> Result<RgbaImage> {
    Ok(terrain_atlas(bytes, false)?.0)
}

pub(crate) fn terrain_atlas(bytes: &[u8], lighting: bool) -> Result<(RgbaImage, Option<RgbaImage>)> {
    let body = payload(bytes)?;
    let (readers, mut input) = object(&body)?;
    ensure!(
        input.object(&readers)?.starts_with(ARRAY),
        "Expected a terrain texture array"
    );
    let count = input.integer()?;
    ensure!((1..=64).contains(&count), "Invalid terrain texture count");
    // Terrain element zero is the color/alpha atlas; the following maps
    // contain material channels and lower-resolution atlases.
    let diffuse = Texture::read(&mut input, &readers)?.decode()?;
    let lights = if lighting {
        ensure!(count >= 3, "Missing Warfare material maps");
        Texture::read(&mut input, &readers)?;
        Some(Texture::read(&mut input, &readers)?.decode()?)
    } else {
        None
    };
    Ok((diffuse, lights))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sheet(x: u32) -> Vec<u8> {
        let mut data = vec![2];
        for name in [SHEET, TEXTURE] {
            data.push(name.len() as u8);
            data.extend_from_slice(name.as_bytes());
            data.extend_from_slice(&0u32.to_le_bytes());
        }
        data.extend_from_slice(&[0, 1, 2]); // Shared resources, sheet reader, texture reader.
        for field in [0u32, 2, 1, 1, 8] {
            data.extend_from_slice(&field.to_le_bytes());
        }
        data.extend_from_slice(&[0, 0, 0, 0, 30, 10, 0, 64]);
        data.extend_from_slice(&1u32.to_le_bytes());
        data.extend_from_slice(b"\x04Logo");
        for field in [x, 0, 1, 1] {
            data.extend_from_slice(&field.to_le_bytes());
        }
        let mut file = b"XNBw\x05\x00".to_vec();
        file.extend_from_slice(&(10u32 + data.len() as u32).to_le_bytes());
        file.extend(data);
        file
    }

    #[test]
    fn looks_up_named_rect_and_converts_xna_alpha() {
        let logo = sprite(&sheet(1), "Logo").unwrap();
        assert_eq!(logo.dimensions(), (1, 1));
        assert_eq!(logo.get_pixel(0, 0).0, [120, 40, 0, 64]);
        assert!(sprite(&sheet(1), "Missing").is_err());
        assert!(sprite(&sheet(u32::MAX), "Logo").is_err());
    }

    #[test]
    fn rejects_oversized_or_incomplete_xnb_before_allocation() {
        let mut bad = b"XNBw\x05\x80\x0e\x00\x00\x00\xff\xff\xff\xff".to_vec();
        assert!(payload(&bad).is_err());
        bad[10..14].copy_from_slice(&1u32.to_le_bytes());
        assert!(payload(&bad).is_err());
        assert!(sprite(&sheet(1)[..10], "Logo").is_err());
    }

    #[test]
    fn decodes_transparent_bc1_edge() {
        let texture = Texture {
            format: 4,
            width: 3,
            height: 2,
            pixels: &[0, 0, 0xff, 0xff, 0b00000111, 0, 0, 0],
        };
        let rgba = texture.decode().unwrap();
        assert_eq!(rgba.dimensions(), (3, 2));
        assert_eq!(rgba.get_pixel(0, 0).0, [0; 4]);
        assert_eq!(rgba.get_pixel(1, 0).0, [255; 4]);
    }
}
