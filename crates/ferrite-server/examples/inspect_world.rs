use std::io;
use std::path::PathBuf;

use fastnbt::Value;
use ferrite_server::world::{Dimension, WorldReader};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    let path = PathBuf::from(args.next().ok_or_else(usage)?);
    let dimension = match args.next().as_deref().and_then(|value| value.to_str()) {
        Some("overworld") => Dimension::Overworld,
        Some("nether") => Dimension::Nether,
        Some("end") => Dimension::End,
        _ => return Err(usage().into()),
    };
    let mut coordinates = [0; 3];
    for coordinate in &mut coordinates {
        *coordinate = args
            .next()
            .as_deref()
            .and_then(|value| value.to_str())
            .ok_or_else(usage)?
            .parse::<i32>()?;
    }
    let [x, y, z] = coordinates;
    if args.next().is_some() || !(0..256).contains(&y) {
        return Err(usage().into());
    }

    let world = WorldReader::open(path)?;
    if let Some(root) = world.level_data() {
        if let Some(Value::Compound(data)) = root.get("Data") {
            for key in [
                "version",
                "RandomSeed",
                "generatorName",
                "generatorVersion",
                "generatorOptions",
                "MapFeatures",
            ] {
                if let Some(value) = data.get(key) {
                    println!("{key}={value:?}");
                }
            }
        }
        println!("FML={}", root.contains_key("FML"));
    }
    let (chunk_x, chunk_z) = (x.div_euclid(16), z.div_euclid(16));
    let chunk = world
        .read_chunk(dimension, chunk_x, chunk_z)?
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                format!("missing chunk ({chunk_x}, {chunk_z})"),
            )
        })?;
    let (local_x, local_z) = (x.rem_euclid(16), z.rem_euclid(16));
    let block = chunk
        .block(local_x, y, local_z)
        .expect("validated block coordinates");
    let biome = chunk
        .biome(local_x, local_z)
        .expect("validated column coordinates");
    println!(
        "chunk={chunk_x},{chunk_z} sections={:?}",
        chunk.section_ys().collect::<Vec<_>>()
    );
    println!(
        "id={} meta={} block_light={} sky_light={} biome={biome}",
        block.id, block.meta, block.block_light, block.sky_light
    );
    Ok(())
}

fn usage() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "usage: inspect_world <world-dir> <overworld|nether|end> <block-x> <block-y: 0..255> <block-z>",
    )
}
