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
        let metadata = source
            .read("pack.mcmeta")
            .map_err(|error| format!("{}: pack.mcmeta: {error}", path.display()))?
            .ok_or_else(|| format!("{}: missing pack.mcmeta", path.display()))?;
        let metadata: Value = serde_json::from_slice(&metadata)
            .map_err(|error| format!("{}: pack.mcmeta: {error}", path.display()))?;
        if metadata
            .pointer("/pack/pack_format")
            .and_then(Value::as_u64)
            != Some(1)
        {
            return Err(format!("{}: expected pack_format=1", path.display()).into());
        }
        packs.push((path, source));
    }

    if packs.is_empty() {
        return Err(usage.into());
    }

    if let Some(tint_map) = tint_map {
        let tint_map = tint_map.to_str().ok_or("Colormap path must be UTF-8")?;
        let texture = load_asset(asset, &mut packs)?;
        let map = load_asset(tint_map, &mut packs)?;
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
        let sprites = paths
            .iter()
            .map(|path| load_asset(path, &mut packs))
            .collect::<Result<Vec<_>, _>>()?;
        let (atlas, regions) = atlas::build_row(&sprites)?;
        let output_dir = game_dir.join("generated");
        std::fs::create_dir_all(&output_dir)?;
        let output = output_dir.join("atlas.png");
        atlas.save(&output)?;
        for (path, uv) in paths.iter().zip(regions) {
            println!("{path} uv={uv:?}");
        }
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

fn load_asset(
    asset: &str,
    packs: &mut [(PathBuf, pack::Source)],
) -> Result<image::RgbaImage, Box<dyn Error>> {
    for (path, source) in packs.iter_mut().rev() {
        let Some(bytes) = source
            .read(asset)
            .map_err(|error| format!("{}: {asset}: {error}", path.display()))?
        else {
            continue;
        };
        let decoded = (|| -> Result<image::RgbaImage, String> {
            let pixels = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
                .map_err(|error| error.to_string())?
                .into_rgba8();
            let sidecar = format!("{asset}.mcmeta");
            let Some(metadata) = source
                .read(&sidecar)
                .map_err(|error| format!("{sidecar}: {error}"))?
            else {
                return Ok(pixels);
            };
            let metadata: Value =
                serde_json::from_slice(&metadata).map_err(|error| format!("{sidecar}: {error}"))?;
            animation::report(&metadata, &pixels).map_err(|error| format!("{sidecar}: {error}"))?;
            Ok(pixels)
        })();
        let (status, pixels) = match decoded {
            Ok(pixels) => ("decoded", pixels),
            Err(error) => {
                eprintln!("{}: {asset}: {error}", path.display());
                let placeholder = image::RgbaImage::from_fn(16, 16, |x, y| {
                    if (x / 8 + y / 8) % 2 == 0 {
                        image::Rgba([255, 0, 255, 255])
                    } else {
                        image::Rgba([0, 0, 0, 255])
                    }
                });
                ("placeholder", placeholder)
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
        return Ok(pixels);
    }

    Err(format!("Asset not found: {asset}").into())
}
