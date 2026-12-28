use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Playback {
    Timed(u64),
    Dynamic(&'static str),
}

pub type Frame = (u32, Playback);
pub const MAX_FRAMES: usize = 65536;

pub fn parse(asset: &str, metadata: &Value, width: u32, height: u32) -> Result<Vec<Frame>, String> {
    let root = metadata.as_object().ok_or("metadata must be an object")?;
    let Some(animation) = root.get("animation") else {
        return Ok(Vec::new());
    };
    if !animation.is_object() {
        return Err("animation must be an object".into());
    }
    if width == 0 || height == 0 || !height.is_multiple_of(width) {
        return Err(format!("invalid animation dimensions {width}x{height}"));
    }
    let count = height / width;
    let default_ticks = duration(animation.get("frametime"), 1)?;
    let mut frames = Vec::new();
    if let Some(value) = animation.get("frames") {
        let entries = value.as_array().ok_or("frames must be an array")?;
        if entries.len() > MAX_FRAMES {
            return Err("too many animation frames".into());
        }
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
            if index >= u64::from(count) {
                return Err(format!(
                    "frame index {index} out of range for {count} frames"
                ));
            }
            frames.push((index as u32, Playback::Timed(ticks)));
        }
    }

    // The world and player choose a physical frame for these two registered item sprites.
    // Keep every slot in the index, including those absent from an explicit timeline.
    let dynamic = match asset {
        "assets/minecraft/textures/items/clock.png" => Some("clock"),
        "assets/minecraft/textures/items/compass.png" => Some("compass"),
        _ => None,
    };
    if let Some(kind) = dynamic {
        return Ok((0..count).map(|i| (i, Playback::Dynamic(kind))).collect());
    }
    if frames.is_empty() {
        frames.extend((0..count).map(|i| (i, Playback::Timed(default_ticks))));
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn honors_order_repetitions_and_inherited_time() {
        let meta =
            json!({"animation":{"frametime":40,"frames":[1,1,{"index":0,"time":10},{"index":1}]}});
        assert_eq!(
            parse("apple", &meta, 16, 32).unwrap(),
            [
                (1, Playback::Timed(40)),
                (1, Playback::Timed(40)),
                (0, Playback::Timed(10)),
                (1, Playback::Timed(40))
            ]
        );
    }

    #[test]
    fn rejects_invalid_animation_metadata() {
        for animation in [
            json!(false),
            json!({"frames":[2]}),
            json!({"frames":[-1]}),
            json!({"frametime":0}),
            json!({"frames":[{"index":1,"time":0}]}),
            json!({"frames":{}}),
        ] {
            assert!(parse("apple", &json!({"animation":animation}), 16, 32).is_err());
        }
        assert!(parse("apple", &json!({"animation":{}}), 16, 31).is_err());
        assert!(parse("apple", &json!([]), 16, 16).is_err());
    }

    #[test]
    fn only_vanilla_clock_and_compass_use_dynamic_frames() {
        let meta = json!({"animation":{}});
        for name in ["clock", "compass"] {
            let path = format!("assets/minecraft/textures/items/{name}.png");
            assert_eq!(
                parse(&path, &meta, 16, 32).unwrap(),
                [(0, Playback::Dynamic(name)), (1, Playback::Dynamic(name))]
            );
        }
        assert_eq!(
            parse("assets/example/textures/items/clock.png", &meta, 16, 32).unwrap(),
            [(0, Playback::Timed(1)), (1, Playback::Timed(1))]
        );
    }
}
