use image::RgbaImage;

pub fn build_row(sprites: &[RgbaImage]) -> Result<(RgbaImage, Vec<[f32; 4]>), String> {
    let mut width = 0u32;
    let mut height = 0u32;
    for sprite in sprites {
        if sprite.width() == 0 || sprite.height() == 0 {
            return Err("atlas sprite is empty".into());
        }
        width = width
            .checked_add(sprite.width())
            .ok_or("atlas width overflow")?;
        height = height.max(sprite.height());
    }
    if sprites.is_empty() {
        return Err("atlas needs at least one sprite".into());
    }
    let mut atlas = RgbaImage::new(width, height);
    let mut regions = Vec::with_capacity(sprites.len());
    let mut x = 0;
    for sprite in sprites {
        image::imageops::replace(&mut atlas, sprite, i64::from(x), 0);
        let right = x + sprite.width();
        regions.push([
            x as f32 / width as f32,
            0.0,
            right as f32 / width as f32,
            sprite.height() as f32 / height as f32,
        ]);
        x = right;
    }
    Ok((atlas, regions))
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
