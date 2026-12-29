mod animation;
mod app;
mod atlas;
mod camera;
mod gpu_trace;
mod output;
mod pack;
mod renderer;
mod texture;

use std::env;
use std::error::Error;
use std::path::PathBuf;

use pack::Pack;
use texture::Texture;

const USAGE: &str = "Usage: ferrite-client [--window] [--backend auto|vulkan|dx12]
       ferrite-client <asset-path | --atlas <game-dir> <asset1,asset2,...> | --tint-probe <colormap> <asset-path> | --tint-preview <game-dir> <colormap> <asset-path>> [--base <client.jar>] [pack.zip|pack-dir ...]";

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = env::args_os().skip(1);
    let Some(first) = args.next() else {
        return app::run(renderer::backends("auto")?);
    };
    if first == "--window" || first == "--backend" {
        if first == "--window" {
            match args.next() {
                None => return app::run(renderer::backends("auto")?),
                Some(flag) if flag == "--backend" => {}
                _ => return Err("--window only accepts --backend auto|vulkan|dx12".into()),
            }
        }
        let mode = args.next().ok_or("Missing backend: auto|vulkan|dx12")?;
        if args.next().is_some() {
            return Err("Unexpected arguments after --backend".into());
        }
        return app::run(renderer::backends(mode.to_str().ok_or("Invalid backend")?)?);
    }
    if first == "--help" || first == "-h" {
        println!("{USAGE}");
        return Ok(());
    }

    let game_dir = if first == "--atlas" || first == "--tint-preview" {
        Some(PathBuf::from(args.next().ok_or("Missing game directory")?))
    } else {
        None
    };
    let tint_map = if first == "--tint-probe" || first == "--tint-preview" {
        Some(args.next().ok_or("Missing colormap path")?)
    } else {
        None
    };
    let asset = if game_dir.is_some() || tint_map.is_some() {
        args.next().ok_or("Missing resource path")?
    } else {
        first
    };
    let asset = asset.to_str().ok_or("Asset path must be UTF-8")?;
    let mut packs = Vec::new();
    let mut args = args.peekable();
    if args.peek().is_some_and(|arg| arg == "--base") {
        args.next();
        let jar = PathBuf::from(args.next().ok_or("Missing JAR path after --base")?);
        packs.push(Pack::open(&jar, true, 0)?);
    }
    for (index, path) in args.map(PathBuf::from).enumerate() {
        let mut pack = match Pack::open(&path, false, index + 1) {
            Ok(pack) => pack,
            Err(error) => {
                eprintln!("skipping pack: {error}");
                continue;
            }
        };
        if let Err(error) = pack.validate_metadata() {
            eprintln!("{}: skipping pack: pack.mcmeta: {error}", pack.label);
            continue;
        }
        packs.push(pack);
    }
    if packs.is_empty() {
        return Err("No usable resource packs or base JAR".into());
    }

    if let Some(tint_map) = tint_map {
        let tint_map = tint_map.to_str().ok_or("Colormap path must be UTF-8")?;
        let mut texture = Texture::load(asset, &mut packs)?.pixels;
        let map = Texture::load(tint_map, &mut packs)?.pixels;
        let original = texture.get_pixel(0, 0).0;
        let color = map.get_pixel(0, 0).0;
        let tinted = texture::tint(original, color);
        if let Some(dir) = game_dir {
            output::save_pair(&dir, ["original.png", "tinted.png"], |first, second| {
                texture.save(first)?;
                for pixel in texture.pixels_mut() {
                    pixel.0 = texture::tint(pixel.0, color);
                }
                texture.save(second)?;
                Ok(())
            })?;
            println!("Tint preview saved to generated/original.png and generated/tinted.png");
        }
        println!("Tint probe (0,0): input={original:?} color={color:?} output={tinted:?}");
    } else if let Some(game_dir) = game_dir {
        let (atlas, index) = atlas::build(asset, &mut packs)?;
        output::save_pair(&game_dir, ["atlas.png", "atlas.json"], |png, json| {
            atlas.save(png)?;
            serde_json::to_writer_pretty(std::fs::File::create(json)?, &index)?;
            Ok(())
        })?;
        println!(
            "Atlas {}x{} -> generated/atlas.png",
            atlas.width(),
            atlas.height()
        );
    } else {
        Texture::load(asset, &mut packs)?;
    }
    Ok(())
}
