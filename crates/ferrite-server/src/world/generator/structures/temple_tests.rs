use super::{Bounds, Columns};
use crate::world::{
    Chunk, Dimension,
    generator::{oracle, ores, structures::Structures},
};
use fastnbt::Value;

#[test]
fn desert_vault_survives_reload_and_respects_map_features() {
    use crate::world::generator::populate::isolated_chunk;
    let generate = |enabled| isolated_chunk(12345, -74, -75, enabled);
    let chunk = generate(true);
    let saved = Chunk::decode(&chunk.encode().unwrap(), Dimension::Overworld, -74, -75).unwrap();
    assert_eq!(saved.block_id(10, 53, 10), 70);
    for x in 9..=11 {
        for z in 9..=11 {
            assert_eq!(saved.block_id(x, 51, z), 46);
        }
    }
    let Value::List(tiles) = &saved.level_rest["TileEntities"] else {
        panic!()
    };
    for (x, z, meta) in [(8, 10, 5), (12, 10, 4), (10, 8, 3), (10, 12, 2)] {
        let block = saved.block(x, 53, z).unwrap();
        assert_eq!((block.id, block.meta), (54, meta));
        assert_eq!(
            tiles
                .iter()
                .filter(|t| matches!(t, Value::Compound(tag)
            if tag["x"]==Value::Int(-74*16+x) && tag["z"]==Value::Int(-75*16+z)
            && tag["y"]==Value::Int(53) && tag["id"]==Value::String("Chest".into())
            && matches!(&tag["Items"],Value::List(items) if !items.is_empty())))
                .count(),
            1
        );
    }
    let bare = generate(false);
    assert_ne!(bare.block_id(10, 53, 10), 70);
    assert_ne!(bare.block_id(10, 51, 10), 46);
}

#[test]
#[ignore = "requires Oracle1710 pyramid"]
fn matches_pyramid() {
    check_temple(oracle::Mode::Pyramid);
}

#[test]
#[ignore = "requires Oracle1710 jungle"]
fn matches_jungle() {
    check_temple(oracle::Mode::Jungle);
}

fn check_temple(mode: oracle::Mode) {
    let path = std::env::var("FERRITE_ORACLE").unwrap();
    let data = std::fs::read(&path).unwrap();
    let seed = std::env::var("FERRITE_GEN_SEED").unwrap().parse().unwrap();
    let dump = oracle::parse(&data, seed).unwrap();
    assert_eq!(dump.mode, mode);
    assert!(dump.structures);
    let (cx, cz) = dump.origin;
    let (nx, nz) = dump.size;
    let mut columns = Columns::with_options(seed, false, true);
    let mut starts = Structures::default();
    for x in cx - 2..cx + nx + 2 {
        for z in cz - 2..cz + nz + 2 {
            columns.generate(x, z);
            starts.prepare(seed, &columns.terrain, x, z);
        }
    }
    let piece = starts.scattered.get_mut(&(cx, cz)).unwrap();
    println!("orientation {}", piece.orientation);
    let mut trace = Vec::new();
    for x in cx - 1..cx + nx {
        for z in cz - 1..cz + nz {
            let mut rng = ores::decoration_random(seed, x, z);
            let clip = Bounds::chunk(x, z);
            if piece.bounds.intersects(clip) {
                piece.generate(&mut columns, &mut rng, clip);
            }
            trace.extend_from_slice(&rng.next_long().to_be_bytes());
        }
    }
    let mut diffs = 0;
    let mut traps = 0;
    let mut chests = std::collections::BTreeMap::new();
    for rec in dump.records {
        let chunk = &columns.chunks[&(rec.cx, rec.cz)];
        rec.assert_heights(chunk);
        assert_eq!(rec.biomes, chunk.biomes());
        for i in 0..oracle::CELLS {
            let (x, y, z) = ((i / 4096) as i32, (i % 256) as i32, ((i / 256) % 16) as i32);
            let block = chunk.block(x, y, z).unwrap();
            if (block.id, block.meta) != (rec.id(i), rec.meta(i)) {
                if diffs < 12 {
                    println!(
                        "{} {y} {} Java {}/{} Rust {}/{}",
                        x + (rec.cx - cx) * 16,
                        z + (rec.cz - cz) * 16,
                        rec.id(i),
                        rec.meta(i),
                        block.id,
                        block.meta
                    );
                }
                diffs += 1;
            }
        }
        let saved = Chunk::decode(
            &chunk.encode().unwrap(),
            Dimension::Overworld,
            rec.cx,
            rec.cz,
        )
        .unwrap();
        let Value::List(tiles) = &saved.level_rest["TileEntities"] else {
            panic!()
        };
        for tile in tiles {
            let Value::Compound(t) = tile else { panic!() };
            let id = match &t["id"] {
                Value::String(name) if name == "Trap" => {
                    traps += 1;
                    23
                }
                Value::String(name) if name == "Chest" => 54,
                other => panic!("unexpected tile {other:?}"),
            };
            let (Value::Int(x), Value::Int(y), Value::Int(z), Value::List(items)) =
                (&t["x"], &t["y"], &t["z"], &t["Items"])
            else {
                panic!()
            };
            assert_eq!(saved.block_id(x & 15, *y, z & 15), id);
            let mut line = format!("{x} {y} {z}");
            oracle::append_items(&mut line, items, true);
            assert!(chests.insert((*x, *z), line).is_none());
        }
    }
    let expected = std::fs::read_to_string(format!("{path}.chests")).unwrap();
    println!(
        "{diffs} differences, {} containers, {traps} dispensers",
        chests.len()
    );
    assert_eq!(traps, if mode == oracle::Mode::Jungle { 2 } else { 0 });
    assert_eq!(chests.len(), 4);
    assert_eq!(
        chests.into_values().collect::<Vec<_>>(),
        expected.lines().collect::<Vec<_>>()
    );
    assert_eq!(trace, std::fs::read(format!("{path}.rng")).unwrap());
    assert_eq!(diffs, 0);
}

#[test]
fn jungle_temple_and_canopy_survive_reload() {
    use crate::world::generator::populate::isolated_chunk;
    let chunk = isolated_chunk(1, 46, 3, true);
    let saved = Chunk::decode(&chunk.encode().unwrap(), Dimension::Overworld, 46, 3).unwrap();
    // Java 1.7.10, rotated temple on sloping terrain.
    for (x, y, z, id, meta) in [
        (1, 67, 3, 23, 5),
        (3, 67, 9, 23, 2),
        (3, 66, 8, 54, 3),
        (10, 66, 9, 54, 4),
        (1, 66, 7, 131, 7),
        (8, 67, 10, 29, 2),
        (10, 67, 10, 93, 3),
        (9, 74, 15, 106, 8),
        (10, 71, 12, 17, 3),
        (11, 77, 0, 18, 11),
        (1, 68, 12, 31, 2),
    ] {
        let block = saved.block(x, y, z).unwrap();
        assert_eq!((block.id, block.meta), (id, meta), "at {x},{y},{z}");
    }
    let Value::List(tiles) = &saved.level_rest["TileEntities"] else {
        panic!()
    };
    let mut arrows = Vec::new();
    for tile in tiles {
        let Value::Compound(tag) = tile else { panic!() };
        if tag["id"] == Value::String("Trap".into()) {
            let Value::List(items) = &tag["Items"] else {
                panic!()
            };
            let mut row = String::new();
            oracle::append_items(&mut row, items, true);
            arrows.push(row);
        }
    }
    arrows.sort();
    assert_eq!(arrows, [" 0:262:4:0 7:262:2:0", " 1:262:4:0 6:262:4:0"]);
}

#[test]
fn jungle_generation_does_not_leak_between_worker_requests() {
    use crate::world::generator::populate::PopulationWorker;
    let mut worker = PopulationWorker::new(1);
    let first = worker.generate(82, -18, false);
    worker.generate(81, -18, true);
    let again = worker.generate(82, -18, false);
    for x in 0..16 {
        for z in 0..16 {
            for y in 0..256 {
                let a = first.block(x, y, z).unwrap();
                let b = again.block(x, y, z).unwrap();
                assert_eq!((a.id, a.meta), (b.id, b.meta), "at {x},{y},{z}");
            }
        }
    }
    let leaf = again.block(3, 69, 6).unwrap();
    assert_eq!((leaf.id, leaf.meta), (18, 8));
}
