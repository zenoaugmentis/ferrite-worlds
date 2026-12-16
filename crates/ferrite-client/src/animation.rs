use serde_json::Value;

pub type Frame = (u32, u64);

pub fn report(metadata: &Value, pixels: &image::RgbaImage) -> Result<Vec<Frame>, String> {
    let Some(animation) = metadata.get("animation") else {
        return Ok(Vec::new());
    };
    if !animation.is_object() {
        return Err("animation must be an object".into());
    }
    let width = pixels.width();
    let height = pixels.height();
    if width == 0 || height == 0 || height % width != 0 {
        return Err(format!("invalid animation dimensions {width}x{height}"));
    }
    let count = u64::from(height / width);
    let default_ticks = duration(animation.get("frametime"), 1)?;
    let mut frames = Vec::new();
    if let Some(value) = animation.get("frames") {
        let entries = value.as_array().ok_or("frames must be an array")?;
        for entry in entries {
            let (index, ticks) = if entry.is_object() {
                (
                    entry.get("index").and_then(Value::as_u64),
                    duration(entry.get("time"), default_ticks)?,
                )
            } else {
                (entry.as_u64(), default_ticks)
            };
            let index = index.ok_or("invalid frame index")?;
            if index >= count {
                return Err(format!(
                    "frame index {index} out of range for {count} frames"
                ));
            }
            frames.push((index as u32, ticks));
        }
    }
    if frames.is_empty() {
        frames.extend((0..count).map(|index| (index as u32, default_ticks)));
    }
    for &(index, ticks) in &frames {
        let y = index * width;
        println!(
            "frame={index} ticks={ticks} first={:?}",
            pixels.get_pixel(0, y).0
        );
    }
    Ok(frames)
}

fn duration(value: Option<&Value>, default: u64) -> Result<u64, String> {
    match value {
        None => Ok(default),
        Some(value) => value
            .as_u64()
            .filter(|ticks| *ticks > 0)
            .ok_or_else(|| "invalid frame duration".into()),
    }
}
