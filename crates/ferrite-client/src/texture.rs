use std::io::Cursor;

use image::{ImageFormat, ImageReader, Limits, Rgba, RgbaImage};

use crate::animation::{self, Frame, Playback};
use crate::pack::{self, Pack};

pub struct Texture {
    pub pixels: RgbaImage,
    pub frames: Vec<Frame>,
}

impl Texture {
    pub fn load(asset: &str, packs: &mut [Pack]) -> Result<Self, Box<dyn std::error::Error>> {
        pack::validate_name(asset)?;
        for pack in packs.iter_mut().rev() {
            match read_sprite(asset, pack) {
                Ok(None) => continue,
                Ok(Some(texture)) => {
                    texture.report(asset, &pack.label, "decoded");
                    return Ok(texture);
                }
                Err(reason) => return Ok(Self::placeholder(asset, &pack.label, &reason)),
            }
        }
        Ok(Self::placeholder(asset, "all layers", "asset not found"))
    }

    fn placeholder(asset: &str, layer: &str, reason: &str) -> Self {
        eprintln!("{layer}: {asset}: {reason}");
        let pixels = RgbaImage::from_fn(16, 16, |x, y| {
            if (x / 8 + y / 8) % 2 == 0 {
                Rgba([255, 0, 255, 255])
            } else {
                Rgba([0, 0, 0, 255])
            }
        });
        let result = Self {
            pixels,
            frames: Vec::new(),
        };
        result.report(asset, layer, "placeholder");
        result
    }

    fn report(&self, asset: &str, layer: &str, status: &str) {
        let pixels = &self.pixels;
        for &(index, playback) in &self.frames {
            let first = pixels.get_pixel(0, index * pixels.width()).0;
            match playback {
                Playback::Timed(ticks) => println!("frame={index} ticks={ticks} first={first:?}"),
                Playback::Dynamic(kind) => println!("frame={index} dynamic={kind} first={first:?}"),
            }
        }
        println!(
            "{asset} <- {layer} | {status} | {}x{} | first={:?} last_in_row={:?}",
            pixels.width(),
            pixels.height(),
            pixels.get_pixel(0, 0).0,
            pixels.get_pixel(pixels.width() - 1, 0).0
        );
    }
}

fn read_sprite(asset: &str, pack: &mut Pack) -> Result<Option<Texture>, String> {
    let Some(bytes) = pack.read(asset).map_err(|e| e.to_string())? else {
        return Ok(None);
    };
    let pixels = decode_png(&bytes)?;
    let sidecar = format!("{asset}.mcmeta");
    let frames = match pack.read(&sidecar).map_err(|e| format!("{sidecar}: {e}"))? {
        None => Vec::new(),
        Some(bytes) => {
            let metadata = serde_json::from_slice(&bytes).map_err(|e| format!("{sidecar}: {e}"))?;
            animation::parse(asset, &metadata, pixels.width(), pixels.height())
                .map_err(|e| format!("{sidecar}: {e}"))?
        }
    };
    Ok(Some(Texture { pixels, frames }))
}

fn decode_png(bytes: &[u8]) -> Result<RgbaImage, String> {
    // Limit both decoder allocation and the size after expansion to RGBA8.
    let mut limits = Limits::default();
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    limits.max_alloc = Some(128 * 1024 * 1024);
    let mut reader = ImageReader::with_format(Cursor::new(bytes), ImageFormat::Png);
    reader.limits(limits);
    let decoder = reader.into_decoder().map_err(|e| e.to_string())?;
    let (w, h) = image::ImageDecoder::dimensions(&decoder);
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > 16 * 1024 * 1024 {
        return Err(format!("invalid or oversized PNG {w}x{h}"));
    }
    image::DynamicImage::from_decoder(decoder)
        .map(|image| image.into_rgba8())
        .map_err(|e| e.to_string())
}

pub fn tint(mut rgba: [u8; 4], color: [u8; 4]) -> [u8; 4] {
    for i in 0..3 {
        rgba[i] = (u16::from(rgba[i]) * u16::from(color[i]) / 255) as u8;
    }
    rgba
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tint_preserves_alpha_and_shading() {
        for alpha in [0, 128, 255] {
            assert_eq!(
                tint([148, 201, 87, alpha], [255, 0, 0, 255]),
                [148, 0, 0, alpha]
            );
        }
    }
}
