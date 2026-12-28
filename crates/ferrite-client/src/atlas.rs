use image::RgbaImage;

use std::collections::HashMap;
use std::error::Error;

use crate::animation::{MAX_FRAMES, Playback};
use crate::pack::Pack;
use crate::texture::Texture;
use serde_json::{Value, json};

// 256 MiB of RGBA8 data. Check both the source sprites and the padded rectangle.
const MAX_ATLAS_PIXELS: u64 = 64 * 1024 * 1024;

pub fn build(asset_list: &str, packs: &mut [Pack]) -> Result<(RgbaImage, Value), Box<dyn Error>> {
    let mut sprites = Vec::new();
    let mut entries = Vec::new();
    let mut pixel_count = 0u64;
    for path in asset_list.split(',') {
        if path.is_empty() {
            return Err("Atlas asset paths must be nonempty".into());
        }
        let Texture { pixels, frames } = Texture::load(path, packs)?;
        if entries.len() + frames.len().max(1) > MAX_FRAMES {
            return Err("too many atlas entries".into());
        }
        let size = pixels.width();
        if frames.is_empty() {
            pixel_count += u64::from(size) * u64::from(pixels.height());
            if pixel_count > MAX_ATLAS_PIXELS {
                return Err("atlas sprite budget exceeded".into());
            }
            entries.push((path, None, sprites.len()));
            sprites.push(pixels);
            continue;
        }
        let mut slots = HashMap::new();
        for (index, playback) in frames {
            let slot = match slots.entry(index) {
                std::collections::hash_map::Entry::Occupied(entry) => *entry.get(),
                std::collections::hash_map::Entry::Vacant(entry) => {
                    pixel_count += u64::from(size) * u64::from(size);
                    if pixel_count > MAX_ATLAS_PIXELS {
                        return Err("atlas sprite budget exceeded".into());
                    }
                    let slot = sprites.len();
                    sprites.push(
                        image::imageops::crop_imm(&pixels, 0, index * size, size, size).to_image(),
                    );
                    *entry.insert(slot)
                }
            };
            entries.push((path, Some((index, playback)), slot));
        }
    }
    let (atlas, regions) = build_row(&sprites)?;
    drop(sprites);
    let mut index_entries = Vec::with_capacity(entries.len());
    for (path, frame, slot) in entries {
        let uv = regions[slot];
        let mut entry = json!({"asset":path,"uv":uv});
        match frame {
            Some((index, Playback::Timed(ticks))) => {
                entry["frame"] = json!(index);
                entry["ticks"] = json!(ticks);
                println!("{path} frame={index} ticks={ticks} uv={uv:?}");
            }
            Some((index, Playback::Dynamic(kind))) => {
                entry["frame"] = json!(index);
                entry["dynamic"] = json!(kind);
                println!("{path} frame={index} dynamic={kind} uv={uv:?}");
            }
            None => println!("{path} uv={uv:?}"),
        }
        index_entries.push(entry);
    }
    let mut index = json!({"width":atlas.width(),"height":atlas.height()});
    index["entries"] = Value::Array(index_entries);
    Ok((atlas, index))
}

const DEFAULT_ROW_WIDTH: u32 = 1024;

pub fn build_row(sprites: &[RgbaImage]) -> Result<(RgbaImage, Vec<[f32; 4]>), String> {
    if sprites.is_empty() {
        return Err("atlas needs at least one sprite".into());
    }
    let row_limit = sprites
        .iter()
        .map(RgbaImage::width)
        .max()
        .unwrap_or(0)
        .max(DEFAULT_ROW_WIDTH);
    let mut positions = Vec::with_capacity(sprites.len());
    let (mut x, mut y, mut row_height, mut width) = (0u32, 0u32, 0u32, 0u32);
    for sprite in sprites {
        let (w, h) = sprite.dimensions();
        if w == 0 || h == 0 {
            return Err("atlas sprite is empty".into());
        }
        if x > row_limit - w {
            y = y.checked_add(row_height).ok_or("atlas height overflow")?;
            x = 0;
            row_height = 0;
        }
        positions.push((x, y));
        x += w;
        width = width.max(x);
        row_height = row_height.max(h);
    }
    let height = y.checked_add(row_height).ok_or("atlas height overflow")?;
    if u64::from(width) * u64::from(height) > MAX_ATLAS_PIXELS {
        return Err("atlas dimensions exceed memory budget".into());
    }
    let mut atlas = RgbaImage::new(width, height);
    let mut regions = Vec::with_capacity(sprites.len());
    for (sprite, (x, y)) in sprites.iter().zip(positions) {
        image::imageops::replace(&mut atlas, sprite, i64::from(x), i64::from(y));
        regions.push([
            x as f32 / width as f32,
            y as f32 / height as f32,
            (x + sprite.width()) as f32 / width as f32,
            (y + sprite.height()) as f32 / height as f32,
        ]);
    }
    Ok((atlas, regions))
}

#[test]
fn wraps_sprite_and_updates_vertical_uv() {
    let first = RgbaImage::from_pixel(1024, 16, image::Rgba([255, 0, 0, 255]));
    let second = RgbaImage::from_pixel(16, 16, image::Rgba([0, 255, 0, 255]));
    let (atlas, uv) = build_row(&[first, second]).unwrap();
    assert_eq!(atlas.dimensions(), (1024, 32));
    assert_eq!(uv, [[0.0, 0.0, 1.0, 0.5], [0.0, 0.5, 0.015625, 1.0]]);
    assert_eq!(atlas.get_pixel(0, 16).0, [0, 255, 0, 255]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    #[test]
    fn places_two_sprites_and_preserves_rgba() {
        let red = Rgba([255, 0, 0, 255]);
        let transparent_green = Rgba([0, 255, 0, 0]);
        let sprites = [
            RgbaImage::from_pixel(16, 16, red),
            RgbaImage::from_pixel(16, 16, transparent_green),
        ];
        let (atlas, uv) = build_row(&sprites).unwrap();
        assert_eq!(atlas.dimensions(), (32, 16));
        assert_eq!(uv, [[0.0, 0.0, 0.5, 1.0], [0.5, 0.0, 1.0, 1.0]]);
        assert_eq!(*atlas.get_pixel(15, 0), red);
        assert_eq!(*atlas.get_pixel(16, 0), transparent_green);
    }
}
