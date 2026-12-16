use image::RgbaImage;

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
