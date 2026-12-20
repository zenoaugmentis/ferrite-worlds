use super::super::{Bounds, Columns, JavaRandom, StructureLocator};
use crate::world::generator::Generator;

#[test]
#[ignore]
fn stronghold_portal_java() {
    compare(false, false, false);
}
#[test]
#[ignore]
fn stronghold_passages_java() {
    compare(true, false, false);
}
#[test]
#[ignore]
fn stronghold_stairs_java() {
    compare(true, true, false);
}
#[test]
#[ignore]
fn stronghold_stronghold_java() {
    compare(false, false, true);
}
fn compare(passages: bool, stairs: bool, full: bool) {
    let env = |k| std::env::var(k).unwrap();
    let path = env("FERRITE_PORTAL");
    let seed: i64 = env("FERRITE_SEED").parse().unwrap();
    let cx: i32 = env("FERRITE_CX").parse().unwrap();
    let cz: i32 = env("FERRITE_CZ").parse().unwrap();
    let g = Generator::new(seed);
    let locator = StructureLocator::new(&g);
    let mut plan = super::plan(seed, locator.multipliers, cx, cz);
    let p = plan
        .pieces
        .iter()
        .copied()
        .find(|p| p.id == "SHPR")
        .unwrap();
    let mut active: Vec<super::Piece> = plan
        .pieces
        .iter()
        .copied()
        .filter(|p| {
            if stairs {
                matches!(p.id, "SHStart" | "SHSD" | "SHSSD" | "SH5C" | "SHPH")
            } else {
                matches!(p.id, "SHS" | "SHLT" | "SHFC")
            }
        })
        .collect();
    let mut c = Columns::with_options(seed, true, true);
    let mut r = JavaRandom::new(seed);
    let mx = r.next_long() / 2 * 2 + 1;
    let mz = r.next_long() / 2 * 2 + 1;
    let trace = std::fs::read(format!("{path}.rng")).unwrap();
    assert_eq!(trace.len(), 512);
    let mut t = trace.chunks_exact(8);
    let mut rng_diffs: Vec<(i32, i32, i64, i64)> = Vec::new();
    for x in cx - 4..=cx + 3 {
        for z in cz - 4..=cz + 3 {
            let mut rng = JavaRandom::new(
                (mx.wrapping_mul(x as i64)
                    .wrapping_add(mz.wrapping_mul(z as i64)))
                    ^ seed,
            );
            let clip = Bounds::chunk(x, z);
            if full {
                plan.place(&mut c, &mut rng, clip);
            } else if !passages && p.bounds.intersects(clip) {
                super::portal::place(p, &mut c, &mut rng, clip);
            }
            if passages {
                active.retain(|&piece| {
                    !piece.bounds.intersects(clip)
                        || super::passages::place(piece, &mut c, &mut rng, clip)
                });
            }
            let rust = rng.next_long();
            let java = i64::from_be_bytes(t.next().unwrap().try_into().unwrap());
            if rust != java {
                rng_diffs.push((x, z, rust, java));
            }
        }
    }
    let data = std::fs::read(&path).unwrap();
    let mut i = data.len() - 49 * (9 + 65536 * 3 + 256);
    let mut diffs: Vec<(i32, i32, i32, (u16, u8), (u16, u8))> = Vec::new();
    for z in cz - 3..=cz + 3 {
        for x in cx - 3..=cx + 3 {
            assert_eq!(&data[i..i + 4], &x.to_be_bytes());
            assert_eq!(&data[i + 4..i + 8], &z.to_be_bytes());
            i += 9;
            for a in x * 16..x * 16 + 16 {
                for b in z * 16..z * 16 + 16 {
                    for y in 0..256 {
                        let rust = c.block(a, y, b);
                        let java = (u16::from_be_bytes([data[i], data[i + 1]]), data[i + 2]);
                        if rust != java && diffs.len() < 12 {
                            diffs.push((a, y, b, rust, java));
                        }
                        i += 3;
                    }
                }
            }
            for b in z * 16..z * 16 + 16 {
                for a in x * 16..x * 16 + 16 {
                    assert_eq!(c.biome_id(a, b), data[i]);
                    i += 1;
                }
            }
        }
    }
    assert_eq!(i, data.len());
    if full {
        let mut chests: Vec<String> = Vec::new();
        for x in cx - 3..=cx + 3 {
            for z in cz - 3..=cz + 3 {
                chests.extend(crate::world::generator::oracle::containers(
                    &c.chunks[&(x, z)],
                    x,
                    z,
                ));
            }
        }
        chests.sort();
        let expected = std::fs::read_to_string(format!("{path}.chests")).unwrap();
        let mut expected: Vec<_> = expected.lines().collect();
        expected.sort();
        if chests != expected {
            let first = chests
                .iter()
                .zip(expected.iter())
                .find(|(a, b)| a != b)
                .map(|(a, b)| ((*a).to_string(), (*b).to_string()))
                .or_else(|| {
                    if chests.len() != expected.len() {
                        Some((
                            chests
                                .get(chests.len().min(expected.len()))
                                .cloned()
                                .unwrap_or_default(),
                            expected
                                .get(chests.len().min(expected.len()))
                                .map(|s| (*s).to_string())
                                .unwrap_or_default(),
                        ))
                    } else {
                        None
                    }
                });
            if let Some((a, b)) = first {
                eprintln!(
                    "chests first mismatch actual={a:?} expected={b:?} seed={seed} cx={cx} cz={cz}"
                );
            }
        }
        assert_eq!(chests, expected);
    }
    if !rng_diffs.is_empty() {
        for (x, z, rust, java) in &rng_diffs {
            println!(
                "rng diff ({x} {z}) rust={rust} java={java} seed={seed} cx={cx} cz={cz} stairs={stairs} full={full}"
            );
        }
    }
    assert!(
        rng_diffs.is_empty(),
        "{} rng diffs seed={seed} cx={cx} cz={cz} stairs={stairs} full={full}",
        rng_diffs.len()
    );
    if !diffs.is_empty() {
        for (a, y, b, rust, java) in &diffs {
            println!(
                "block diff ({a} {y} {b}) rust={rust:?} java={java:?} seed={seed} cx={cx} cz={cz} stairs={stairs} full={full}"
            );
            for piece in &plan.pieces {
                if piece.bounds.contains(*a, *y, *b) {
                    let (lx, lz) = match piece.orientation {
                        0 => (*a - piece.bounds.min_x, *b - piece.bounds.min_z),
                        1 => (*b - piece.bounds.min_z, piece.bounds.max_x - *a),
                        2 => (*a - piece.bounds.min_x, piece.bounds.max_z - *b),
                        _ => (*b - piece.bounds.min_z, *a - piece.bounds.min_x),
                    };
                    println!(
                        "  piece id={} variant={} orientation={} local=({lx} {y} {lz}) bounds=({} {} {} .. {} {} {})",
                        piece.id,
                        piece.variant,
                        piece.orientation,
                        piece.bounds.min_x,
                        piece.bounds.min_y,
                        piece.bounds.min_z,
                        piece.bounds.max_x,
                        piece.bounds.max_y,
                        piece.bounds.max_z
                    );
                }
            }
        }
    }
    assert!(
        diffs.is_empty(),
        "{} block diffs (first 12 listed above) seed={seed} cx={cx} cz={cz} stairs={stairs} full={full}",
        diffs.len()
    );
    if passages {
        return;
    }
    let mob = std::fs::read_to_string(format!("{path}.mob")).unwrap();
    let mut fields = mob.split_whitespace();
    let mut coord = || fields.next().unwrap().parse::<i32>().unwrap();
    let (x, y, z) = (coord(), coord(), coord());
    assert_eq!(c.block(x, y, z), (52, 0));
    assert_eq!(fields.next(), Some("Silverfish"));
    check_saved(&c, x, y, z);
}

#[test]
fn passage_torch_faces_support() {
    let seed = 12345;
    let g = Generator::new(seed);
    let locator = StructureLocator::new(&g);
    let mut pieces = super::plan(seed, locator.multipliers, -44, 59).pieces;
    pieces.retain(|p| matches!(p.id, "SHS" | "SHLT" | "SHFC"));
    let mut c = Columns::with_options(seed, true, true);
    let mut r = JavaRandom::new(seed);
    let mx = r.next_long() / 2 * 2 + 1;
    let mz = r.next_long() / 2 * 2 + 1;
    for x in -48..=-41 {
        for z in 55..=62 {
            let clip = Bounds::chunk(x, z);
            let mut rng = JavaRandom::new(
                mx.wrapping_mul(x as i64)
                    .wrapping_add(mz.wrapping_mul(z as i64))
                    ^ seed,
            );
            pieces.retain(|&piece| {
                !piece.bounds.intersects(clip)
                    || super::passages::place(piece, &mut c, &mut rng, clip)
            });
        }
    }
    assert_eq!(c.block(-693, 31, 925), (50, 4));
}
fn check_saved(c: &Columns, x: i32, y: i32, z: i32) {
    use crate::world::{Chunk, Dimension};
    use fastnbt::Value;
    let bytes = c.chunks[&(x >> 4, z >> 4)].encode().unwrap();
    let saved = Chunk::decode(&bytes, Dimension::Overworld, x >> 4, z >> 4).unwrap();
    assert_eq!(saved.block_id(x & 15, y, z & 15), 52);
    let Value::List(tiles) = &saved.level_rest["TileEntities"] else {
        panic!("missing tiles")
    };
    let found = tiles
        .iter()
        .filter_map(|entry| match entry {
            Value::Compound(t)
                if t["x"] == Value::Int(x)
                    && t["y"] == Value::Int(y)
                    && t["z"] == Value::Int(z) =>
            {
                Some(t)
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0]["id"], Value::String("MobSpawner".into()));
    assert_eq!(found[0]["EntityId"], Value::String("Silverfish".into()));
    assert_eq!(found[0]["Delay"], Value::Short(20));
}

#[test]
fn portal_spawner_roundtrip() {
    use super::super::{Bounds, StructureLocator};
    use crate::world::generator::Generator;
    let g = Generator::new(12345);
    let locator = StructureLocator::new(&g);
    let p = super::plan(12345, locator.multipliers, -44, 59)
        .pieces
        .into_iter()
        .find(|p| p.id == "SHPR")
        .unwrap();
    let mut c = Columns::with_options(12345, true, true);
    super::portal::place(p, &mut c, &mut JavaRandom::new(1), Bounds::chunk(-46, 59));
    check_saved(&c, -725, 38, 956);
}
