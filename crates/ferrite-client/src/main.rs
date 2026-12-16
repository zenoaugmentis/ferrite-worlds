mod animation;
mod atlas;
mod pack;

use std::env;
use std::error::Error;
use std::path::PathBuf;

use serde_json::Value;

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = env::args_os().skip(1);
    let usage = "Usage: ferrite-client <asset-path | --atlas <game-dir> <asset1,asset2,...> | --tint-probe <colormap> <asset-path>> [--base <client.jar>] [pack.zip|pack-dir ...]";
    let first = args.next().ok_or(usage)?;
    let (tint_map, first) = if first == "--tint-probe" {
        let map = args.next().ok_or("Missing colormap path")?;
        let texture = args.next().ok_or("Missing texture path")?;
        (Some(map), texture)
    } else {
        (None, first)
    };
    let (game_dir, asset) = if first == "--atlas" {
        let directory = PathBuf::from(args.next().ok_or("Missing game directory after --atlas")?);
        (
            Some(directory),
            args.next()
                .ok_or("Missing comma-separated atlas asset paths")?,
        )
    } else {
        (None, first)
    };
    let asset = asset.to_str().ok_or("Asset path must be UTF-8")?;
    let mut packs = Vec::new();

    let mut args = args.peekable();
    let base = if args.peek().is_some_and(|arg| arg == "--base") {
        args.next();
        Some(PathBuf::from(
            args.next().ok_or("Missing JAR path after --base")?,
        ))
    } else {
        None
    };
    let sources = base
        .into_iter()
        .map(|path| (path, true))
        .chain(args.map(|arg| (PathBuf::from(arg), false)));
    for (path, is_base) in sources {
        let mut source =
            pack::Source::open(&path).map_err(|error| format!("{}: {error}", path.display()))?;
        if is_base {
            packs.push((path, source));
            continue;
        }
        let validation = (|| -> Result<(), String> {
            let bytes = source
                .read("pack.mcmeta")
                .map_err(|error| error.to_string())?
                .ok_or("missing pack.mcmeta")?;
            let metadata: Value =
                serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
            match metadata
                .pointer("/pack/pack_format")
                .and_then(Value::as_u64)
            {
                Some(1 | 2) => Ok(()),
                Some(format) => Err(format!("unsupported pack_format {format}")),
                None => Err("missing or invalid pack_format".into()),
            }
        })();
        if let Err(error) = validation {
            eprintln!("{}: skipping pack: {error}", path.display());
            continue;
        }
        packs.push((path, source));
    }

    if packs.is_empty() {
        return Err(usage.into());
    }

    if let Some(tint_map) = tint_map {
        let tint_map = tint_map.to_str().ok_or("Colormap path must be UTF-8")?;
        let (texture, _) = load_asset(asset, &mut packs)?;
        let (map, _) = load_asset(tint_map, &mut packs)?;
        let original = texture.get_pixel(0, 0).0;
        let color = map.get_pixel(0, 0).0;
        let channel =
            |index: usize| (u16::from(original[index]) * u16::from(color[index]) / 255) as u8;
        let tinted = [channel(0), channel(1), channel(2), original[3]];
        println!("Tint probe (0,0): input={original:?} color={color:?} output={tinted:?}");
    } else if let Some(game_dir) = game_dir {
        let paths: Vec<_> = asset.split(',').collect();
        if paths.iter().any(|path| path.is_empty()) {
            return Err("Atlas asset paths must be nonempty".into());
        }
        let mut sprites = Vec::new();
        let mut entries = Vec::new();
        for path in paths {
            let (pixels, frames) = load_asset(path, &mut packs)?;
            if frames.is_empty() {
                entries.push((path, None, sprites.len()));
                sprites.push(pixels);
                continue;
            }
            let size = pixels.width();
            let mut slots = std::collections::HashMap::new();
            for (index, ticks) in frames {
                let slot = *slots.entry(index).or_insert_with(|| {
                    let slot = sprites.len();
                    sprites.push(
                        image::imageops::crop_imm(&pixels, 0, index * size, size, size).to_image(),
                    );
                    slot
                });
                entries.push((path, Some((index, ticks)), slot));
            }
        }
        let (atlas, regions) = atlas::build_row(&sprites)?;
        let output_dir = game_dir.join("generated");
        std::fs::create_dir_all(&output_dir)?;
        let output = output_dir.join("atlas.png");
        atlas.save(&output)?;
        let mut index_entries = Vec::with_capacity(entries.len());
        for (path, frame, slot) in entries {
            let uv = regions[slot];
            if let Some((index, ticks)) = frame {
                index_entries.push(
                    serde_json::json!({"asset": path, "frame": index, "ticks": ticks, "uv": uv}),
                );
                println!("{path} frame={index} ticks={ticks} uv={uv:?}");
                continue;
            }
            index_entries.push(serde_json::json!({"asset": path, "uv": uv}));
            println!("{path} uv={uv:?}");
        }
        let index = serde_json::json!({
            "width": atlas.width(),
            "height": atlas.height(),
            "entries": index_entries,
        });
        std::fs::write(
            output_dir.join("atlas.json"),
            serde_json::to_vec_pretty(&index)?,
        )?;
        println!(
            "Atlas {}x{} -> {}",
            atlas.width(),
            atlas.height(),
            output.display()
        );
    } else {
        load_asset(asset, &mut packs)?;
    }
    Ok(())
}

type LoadedAsset = (image::RgbaImage, Vec<animation::Frame>);

fn load_asset(
    asset: &str,
    packs: &mut [(PathBuf, pack::Source)],
) -> Result<LoadedAsset, Box<dyn Error>> {
    for (path, source) in packs.iter_mut().rev() {
        let Some(bytes) = source
            .read(asset)
            .map_err(|error| format!("{}: {asset}: {error}", path.display()))?
        else {
            continue;
        };
        let decoded = (|| -> Result<LoadedAsset, String> {
            let pixels = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
                .map_err(|error| error.to_string())?
                .into_rgba8();
            let sidecar = format!("{asset}.mcmeta");
            let Some(metadata) = source
                .read(&sidecar)
                .map_err(|error| format!("{sidecar}: {error}"))?
            else {
                return Ok((pixels, Vec::new()));
            };
            let metadata: Value =
                serde_json::from_slice(&metadata).map_err(|error| format!("{sidecar}: {error}"))?;
            let frames = animation::report(&metadata, &pixels)
                .map_err(|error| format!("{sidecar}: {error}"))?;
            Ok((pixels, frames))
        })();
        let (status, (pixels, frames)) = match decoded {
            Ok(asset) => ("decoded", asset),
            Err(error) => {
                eprintln!("{}: {asset}: {error}", path.display());
                let placeholder = image::RgbaImage::from_fn(16, 16, |x, y| {
                    if (x / 8 + y / 8) % 2 == 0 {
                        image::Rgba([255, 0, 255, 255])
                    } else {
                        image::Rgba([0, 0, 0, 255])
                    }
                });
                ("placeholder", (placeholder, Vec::new()))
            }
        };
        println!(
            "{asset} <- {} | {status} | {}x{} | first={:?} last_in_row={:?}",
            path.display(),
            pixels.width(),
            pixels.height(),
            pixels.get_pixel(0, 0).0,
            pixels.get_pixel(pixels.width() - 1, 0).0
        );
        return Ok((pixels, frames));
    }

    Err(format!("Asset not found: {asset}").into())
}
