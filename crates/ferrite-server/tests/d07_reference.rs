use std::io;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use ferrite_server::world::loading::{ChunkKey, ChunkLoader, ChunkState, RequestStatus};
use ferrite_server::world::tick::run_ticks;
use ferrite_server::world::{Dimension, WorldReader};

#[test]
#[ignore = "requires the local S06 vanilla snapshot in FERRITE_D07_WORLD"]
fn publishes_s06_reference_chunk() -> io::Result<()> {
    let path = PathBuf::from(
        std::env::var_os("FERRITE_D07_WORLD")
            .expect("set FERRITE_D07_WORLD to the S06 vanilla snapshot"),
    );
    let key = ChunkKey {
        dimension: Dimension::Overworld,
        x: -25,
        z: -8,
    };

    let world = WorldReader::open(path)?;
    assert!(world.level_data().is_some(), "expected S06 level.dat");
    let expected = world
        .read_chunk(key.dimension, key.x, key.z)?
        .expect("expected the D06 reference chunk (-25, -8)");
    let expected_sections: Vec<_> = expected.section_ys().collect();
    assert!(!expected_sections.is_empty());
    let samples = [
        (0, 0, 0),
        (0, 1, 0),
        (8, 32, 8),
        (8, 64, 8),
        (15, 70, 15),
        (15, 255, 15),
    ];

    let mut loader = ChunkLoader::new(world, 2, 1)?;
    assert_eq!(loader.request(key)?, RequestStatus::Queued);
    assert!(matches!(loader.state(key), Some(ChunkState::Loading)));

    let (shutdown_tx, shutdown_rx) = mpsc::channel();
    let deadline = Instant::now() + Duration::from_secs(5);
    run_ticks(shutdown_rx, || {
        loader.publish_ready(1);
        let result = match loader.state(key) {
            Some(ChunkState::Ready(chunk)) => {
                let actual_sections: Vec<_> = chunk.section_ys().collect();
                assert_eq!(actual_sections, expected_sections);
                for (x, y, z) in samples {
                    assert_eq!(chunk.block(x, y, z), expected.block(x, y, z));
                    assert_eq!(chunk.biome(x, z), expected.biome(x, z));
                }
                println!(
                    "D07 S06 vanilla 1.7.10 Overworld: published chunk ({}, {}), {} sections, {} block/biome samples matched",
                    key.x,
                    key.z,
                    actual_sections.len(),
                    samples.len()
                );
                Ok(())
            }
            Some(ChunkState::Loading) if Instant::now() < deadline => return,
            Some(ChunkState::Loading) => Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "reference chunk was not published within five seconds",
            )),
            Some(ChunkState::Failed(error)) => Err(io::Error::new(error.kind(), error.to_string())),
            Some(ChunkState::Missing) | None => Err(io::Error::new(
                io::ErrorKind::NotFound,
                "reference chunk is missing from the loader",
            )),
        };
        shutdown_tx.send(result).unwrap();
    })
}
