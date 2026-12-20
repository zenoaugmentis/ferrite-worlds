//! List candidate chunks without generating or changing a saved world.
use ferrite_server::world::generator::{Generator, structures::StructureLocator};
use std::io;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let usage = || {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "usage: structure_starts <seed> <center-chunk-x> <center-chunk-z> <radius-in-chunks> [--valid-villages]",
        )
    };
    let mut args = std::env::args().skip(1);
    let seed: i64 = args.next().ok_or_else(usage)?.parse()?;
    let cx: i32 = args.next().ok_or_else(usage)?.parse()?;
    let cz: i32 = args.next().ok_or_else(usage)?.parse()?;
    let radius: i32 = args.next().ok_or_else(usage)?.parse()?;
    let villages_only = match args.next().as_deref() {
        Some("--valid-villages") => true,
        None => false,
        _ => return Err(usage().into()),
    };
    if args.next().is_some()
        || radius < 0
        || [cx, cz].iter().any(|&v| {
            i64::from(v) - i64::from(radius) < -1_875_000
                || i64::from(v) + i64::from(radius) >= 1_875_000
        })
    {
        return Err(usage().into());
    }
    let generator = Generator::new(seed);
    let locator = StructureLocator::new(&generator);
    if villages_only {
        println!("chunk_x,chunk_z,well_min_x,well_min_z,pieces");
    } else {
        println!("candidate,chunk_x,chunk_z,center_block_x,center_block_z");
    }
    for x in cx - radius..=cx + radius {
        for z in cz - radius..=cz + radius {
            if villages_only {
                if let Some(plan) = locator.village_plan(x, z).filter(|v| v.valid()) {
                    let well = plan.pieces[0].bounds;
                    println!(
                        "{x},{z},{},{},{}",
                        well.min_x,
                        well.min_z,
                        plan.pieces.len()
                    );
                }
                continue;
            }
            for feature in locator.candidates(x, z) {
                println!("{feature:?},{x},{z},{},{}", x * 16 + 8, z * 16 + 8);
            }
        }
    }
    Ok(())
}
