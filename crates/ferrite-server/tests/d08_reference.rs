//! D08 against vanilla 1.7.10: spawn heights recorded on a vanilla server,
//! recomputed from a snapshot of the same world. Needs local data, so it is
//! ignored by default:
//!
//! FERRITE_D08_WORLD  — copy of the world the vanilla server saved;
//! FERRITE_D08_SPAWNS — text file, one "x y z" feet position per line, from
//!                      `tools/probe_d08.py spawns <capture.json>`.

use std::io;
use std::path::PathBuf;

use ferrite_server::world::spawn::spawn_y;
use ferrite_server::world::{Dimension, WorldReader};

#[test]
#[ignore = "requires FERRITE_D08_WORLD and FERRITE_D08_SPAWNS from a vanilla capture"]
fn spawn_heights_match_vanilla() -> io::Result<()> {
    let world = WorldReader::open(PathBuf::from(
        std::env::var_os("FERRITE_D08_WORLD").expect("set FERRITE_D08_WORLD"),
    ))?;
    let spawns = std::fs::read_to_string(
        std::env::var_os("FERRITE_D08_SPAWNS").expect("set FERRITE_D08_SPAWNS"),
    )?;
    let mut checked = 0;
    let mut mismatches = Vec::new();
    for line in spawns.lines().filter(|line| !line.trim().is_empty()) {
        let values: Vec<f64> = line
            .split_whitespace()
            .map(|value| value.parse().expect("number"))
            .collect();
        let (x, y, z) = (
            values[0].floor() as i32,
            values[1] as i32,
            values[2].floor() as i32,
        );
        let chunk = world
            .read_chunk(Dimension::Overworld, x.div_euclid(16), z.div_euclid(16))?
            .expect("spawn chunk exists in the snapshot");
        let ours = spawn_y(&chunk, x.rem_euclid(16), z.rem_euclid(16));
        if ours != y {
            mismatches.push(format!("({x}, {z}): vanilla {y}, ours {ours}"));
        }
        checked += 1;
    }
    println!(
        "D08 spawn heights: {checked} vanilla positions, {} mismatches",
        mismatches.len()
    );
    assert!(checked > 0, "no positions in FERRITE_D08_SPAWNS");
    assert!(mismatches.is_empty(), "{mismatches:#?}");
    Ok(())
}
