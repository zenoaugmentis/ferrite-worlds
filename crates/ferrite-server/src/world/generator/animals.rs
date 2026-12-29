//! Initial land animals only (`SpawnerAnimals.performWorldGenSpawning`).
//! Java uses the provider RNG for placement, but World.rand for the weighted
//! pick and entity-local randomness for traits. Substitute a repeatable stream
//! per population square for the latter two; never depend on worker order.

use super::biomes::*;
use super::lakes::Columns;
use super::ores::decoration_random;
use crate::world::blocks;
use crate::world::random::JavaRandom;
use fastnbt::Value;
use md5::{Digest, Md5};
use std::collections::HashMap;

#[derive(Clone, Copy)]
struct Entry {
    id: &'static str,
    weight: i32,
    min: i32,
    max: i32,
    health: i16,
}

const fn entry(id: &'static str, weight: i32, min: i32, max: i32, health: i16) -> Entry {
    Entry {
        id,
        weight,
        min,
        max,
        health,
    }
}

const SHEEP: Entry = entry("Sheep", 12, 4, 4, 8);
const PIG: Entry = entry("Pig", 10, 4, 4, 10);
const CHICKEN: Entry = entry("Chicken", 10, 4, 4, 4);
const COW: Entry = entry("Cow", 8, 4, 4, 10);
const COMMON: [Entry; 4] = [SHEEP, PIG, CHICKEN, COW];
const FOREST_LIST: [Entry; 5] = [SHEEP, PIG, CHICKEN, COW, entry("Wolf", 5, 4, 4, 8)];
const TAIGA_LIST: [Entry; 5] = [SHEEP, PIG, CHICKEN, COW, entry("Wolf", 8, 4, 4, 8)];
const PLAINS_LIST: [Entry; 5] = [SHEEP, PIG, CHICKEN, COW, entry("EntityHorse", 5, 2, 6, 15)];
const SAVANNA_LIST: [Entry; 5] = [SHEEP, PIG, CHICKEN, COW, entry("EntityHorse", 1, 2, 6, 15)];
const MUSHROOM_LIST: [Entry; 1] = [entry("MushroomCow", 8, 4, 8, 10)];

fn creatures(biome: u8) -> &'static [Entry] {
    // Mutations inherit the base list except flower forest (forest type 1).
    match i32::from(biome & 127) {
        OCEAN | FROZEN_OCEAN | DEEP_OCEAN | RIVER | FROZEN_RIVER | BEACH | STONE_BEACH
        | COLD_BEACH | DESERT | DESERT_HILLS | ICE_PLAINS | ICE_MOUNTAINS | MESA | MESA_PLATEAU
        | MESA_PLATEAU_F => &[],
        MUSHROOM_ISLAND | MUSHROOM_ISLAND_SHORE => &MUSHROOM_LIST,
        FOREST | FOREST_HILLS if biome < 128 => &FOREST_LIST,
        TAIGA | TAIGA_HILLS | COLD_TAIGA | COLD_TAIGA_HILLS | MEGA_TAIGA | MEGA_TAIGA_HILLS => {
            &TAIGA_LIST
        }
        PLAINS => &PLAINS_LIST,
        SAVANNA | SAVANNA_PLATEAU => &SAVANNA_LIST,
        // Jungle adds a second chicken entry. In 1.7 ocelots are on the monster list.
        JUNGLE | JUNGLE_HILLS | JUNGLE_EDGE => &[SHEEP, PIG, CHICKEN, COW, CHICKEN],
        _ => &COMMON,
    }
}

pub(super) fn populate(c: &mut Columns, r: &mut JavaRandom, ox: i32, oz: i32, biome: u8) {
    let list = creatures(biome);
    if list.is_empty() || r.next_float() >= 0.1 {
        return;
    }
    let mut world = decoration_random(c.seed ^ 0x616e_696d_616c, ox >> 4, oz >> 4);
    let (left, top) = (ox + 8, oz + 8);
    let mut serial = 0;
    loop {
        let mut roll = world.next_int_below(list.iter().map(|e| e.weight).sum());
        let animal = *list
            .iter()
            .find(|e| {
                roll -= e.weight;
                roll < 0
            })
            .unwrap();
        let count = animal.min + r.next_int_below(animal.max - animal.min + 1);
        let x0 = left + r.next_int_below(16);
        let z0 = top + r.next_int_below(16);
        let (mut x, mut z) = (x0, z0);
        let mut herd = None;
        for _ in 0..count {
            for _ in 0..4 {
                let y = c.top_solid(x, z);
                let success = can_spawn(c, x, y, z);
                if success {
                    let yaw = r.next_float() * 360.0;
                    // A walk may revisit a block. Include the ordinal in the UUID.
                    let name = format!("ferrite:overworld:animal:{}:{x}:{y}:{z}:{serial}", c.seed);
                    serial += 1;
                    let mob = entity(animal, [x, y, z], yaw, &name, &mut herd);
                    let chunk = c.chunks.get_mut(&(x >> 4, z >> 4)).unwrap();
                    let Some(Value::List(entities)) = chunk.level_rest.get_mut("Entities") else {
                        unreachable!("generated chunks initialize Entities")
                    };
                    entities.push(mob);
                }
                // Even a successful final attempt advances the walk. Out-of-bounds
                // retries use the original group centre, not the last position.
                let step = |r: &mut JavaRandom| r.next_int_below(5) - r.next_int_below(5);
                x += step(r);
                z += step(r);
                while !(left..left + 16).contains(&x) || !(top..top + 16).contains(&z) {
                    x = x0 + step(r);
                    z = z0 + step(r);
                }
                if success {
                    break;
                }
            }
        }
        if r.next_float() >= 0.1 {
            break;
        }
    }
}

fn can_spawn(c: &mut Columns, x: i32, y: i32, z: i32) -> bool {
    if !(1..256).contains(&y) {
        return false;
    }
    // World.doesBlockHaveSolidTopSurface, including top slabs and upside-down stairs.
    let (floor, meta) = c.block(x, y - 1, z);
    // Rendering opacity alone is insufficient: leaves and glowstone have
    // translucent materials for both support and spawn clearance in 1.7.10.
    let normal_cube =
        |id| !matches!(id, 18 | 89 | 161) && blocks::info(id).is_some_and(|b| b.opaque_cube);
    let supported = match floor {
        7 => false, // bedrock
        44 | 126 => meta & 8 != 0,
        53 | 67 | 108 | 109 | 114 | 128 | 134..=136 | 156 | 163 | 164 => meta & 4 != 0,
        78 => meta == 7,
        154 => true,
        _ => normal_cube(floor),
    };
    let feet = c.block(x, y, z).0;
    supported
        && !super::lakes::is_liquid(feet)
        && !normal_cube(feet)
        && !normal_cube(c.block(x, y + 1, z).0)
}

fn fleece(r: &mut JavaRandom) -> i8 {
    match r.next_int_below(100) {
        0..=4 => 15,
        5..=9 => 7,
        10..=14 => 8,
        15..=17 => 12,
        _ if r.next_int_below(500) == 0 => 6,
        _ => 0,
    }
}

fn entity(
    animal: Entry,
    [x, y, z]: [i32; 3],
    yaw: f32,
    name: &str,
    herd: &mut Option<(i32, i32)>,
) -> Value {
    use Value::{Byte, Compound, Double, Float, Int, List, Long, Short, String};
    let mut uuid = Md5::digest(name.as_bytes());
    uuid[6] = uuid[6] & 0x0f | 0x30;
    uuid[8] = uuid[8] & 0x3f | 0x80;
    let most = i64::from_be_bytes(uuid[..8].try_into().unwrap());
    let least = i64::from_be_bytes(uuid[8..].try_into().unwrap());
    let mut r = JavaRandom::new(most ^ least);
    let mut health = animal.health;
    let mut tags = HashMap::from([
        ("id".into(), String(animal.id.into())),
        ("UUIDMost".into(), Long(most)),
        ("UUIDLeast".into(), Long(least)),
        (
            "Pos".into(),
            List(vec![
                Double(f64::from(x) + 0.5),
                Double(f64::from(y)),
                Double(f64::from(z) + 0.5),
            ]),
        ),
        ("Motion".into(), List(vec![Double(0.0); 3])),
        ("Rotation".into(), List(vec![Float(yaw), Float(0.0)])),
        ("FallDistance".into(), Float(0.0)),
        ("Fire".into(), Short(0)),
        ("Air".into(), Short(300)),
        ("OnGround".into(), Byte(0)),
        ("Dimension".into(), Int(0)),
        ("Invulnerable".into(), Byte(0)),
        ("PortalCooldown".into(), Int(0)),
        ("PersistenceRequired".into(), Byte(0)),
        ("HurtTime".into(), Short(0)),
        ("DeathTime".into(), Short(0)),
        ("AttackTime".into(), Short(0)),
        ("AbsorptionAmount".into(), Float(0.0)),
        ("CanPickUpLoot".into(), Byte(0)),
        ("CustomName".into(), String(Default::default())),
        ("CustomNameVisible".into(), Byte(0)),
        (
            "Equipment".into(),
            List(vec![Compound(Default::default()); 5]),
        ),
        ("DropChances".into(), List(vec![Float(0.085); 5])),
        ("Leashed".into(), Byte(0)),
        ("Age".into(), Int(0)),
        ("InLove".into(), Int(0)),
    ]);
    match animal.id {
        "Sheep" => {
            tags.insert("Color".into(), Byte(fleece(&mut r)));
            tags.insert("Sheared".into(), Byte(0));
        }
        "Pig" => {
            tags.insert("Saddle".into(), Byte(0));
        }
        "Chicken" => {
            tags.insert("IsChickenJockey".into(), Byte(0));
        }
        "Wolf" => {
            tags.insert("OwnerUUID".into(), String(Default::default()));
            tags.insert("Sitting".into(), Byte(0));
            tags.insert("Angry".into(), Byte(0));
            tags.insert("CollarColor".into(), Byte(14));
        }
        "EntityHorse" => {
            let &(kind, coat) = &*herd.get_or_insert_with(|| {
                if r.next_int_below(10) == 0 {
                    (1, 0)
                } else {
                    (0, r.next_int_below(7))
                }
            });
            let variant = if kind == 0 {
                coat | (r.next_int_below(5) << 8)
            } else {
                0
            };
            if r.next_int_below(5) == 0 {
                tags.insert("Age".into(), Int(-24000));
            }
            tags.insert("Type".into(), Int(kind));
            tags.insert("Variant".into(), Int(variant));
            tags.insert("Tame".into(), Byte(0));
            tags.insert("Temper".into(), Int(0));
            health += (r.next_int_below(8) + r.next_int_below(9)) as i16;
            let attribute = |key: &str, value| {
                Compound(HashMap::from([
                    ("Name".into(), String(key.into())),
                    ("Base".into(), Double(value)),
                ]))
            };
            let mut average = || (r.next_double() + r.next_double() + r.next_double()) / 3.0;
            let jump = if kind == 0 {
                0.4 + average() * 0.6
            } else {
                0.5
            };
            let speed = if kind == 0 {
                0.1125 + average() * 0.225
            } else {
                0.175
            };
            tags.insert(
                "Attributes".into(),
                List(vec![
                    attribute("generic.maxHealth", f64::from(health)),
                    attribute("horse.jumpStrength", jump),
                    attribute("generic.movementSpeed", speed),
                ]),
            );
        }
        _ => {}
    }
    tags.insert("Health".into(), Short(health));
    tags.insert("HealF".into(), Float(f32::from(health)));
    Compound(tags)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::{Chunk, Dimension};
    use std::collections::HashSet;

    #[test]
    fn creature_lists_and_empty_roll() {
        let mut c = Columns::open(0);
        let mut r = JavaRandom::new(4096);
        populate(&mut c, &mut r, 0, 0, DESERT as u8);
        assert_eq!(r.next_int(), JavaRandom::new(4096).next_int());
        assert!(c.chunks.is_empty());
        assert_eq!(creatures(FOREST as u8).last().unwrap().id, "Wolf");
        assert_eq!(creatures(132).len(), 4);
        assert_eq!(creatures(129).last().unwrap().id, "EntityHorse");
    }

    const ANIMALS: &str = include_str!("../../../data/animals-1.7.10.txt");

    #[test]
    fn animal_surfaces_match_java() {
        let mut c = Columns::with_options(12345, false, true);
        c.generate(0, 0);
        let mut probes = 0;
        let mut differences = Vec::new();
        for row in ANIMALS.lines().filter(|s| s.starts_with("surface ")) {
            let mut fields = row.split_whitespace().skip(1);
            let id = fields.next().unwrap().parse::<u16>().unwrap();
            let meta = fields.next().unwrap().parse::<u8>().unwrap();
            for (layer, expected) in fields.next().unwrap().chars().enumerate() {
                if expected == '-' {
                    continue;
                }
                for y in 159..=161 {
                    c.set(4, y, 4, if y == 159 { 2 } else { 0 }, 0);
                }
                c.set(4, 159 + layer as i32, 4, id, meta);
                if can_spawn(&mut c, 4, 160, 4) != (expected == '1') {
                    differences.push((id, meta, layer, expected));
                }
                probes += 1;
            }
        }
        assert!(differences.is_empty(), "{differences:?}");
        assert_eq!(probes, 39 * 4 * 3);
    }

    #[test]
    fn initial_herds_match_java_on_grass() {
        use std::fmt::Write;
        let mut blocks = vec![0; 65536];
        for column in blocks.chunks_exact_mut(256) {
            column[159] = 2;
        }
        let mut biomes = HashSet::new();
        let mut runs = 0;
        for row in ANIMALS.lines().filter(|s| !s.starts_with("surface ")) {
            let mut fields = row.split_whitespace();
            let kind = fields.next().unwrap();
            let biome = fields.next().unwrap().parse::<u8>().unwrap();
            let mut actual = format!("{kind} {biome}");
            if kind == "biome" {
                assert!(biomes.insert(biome));
                for entry in creatures(biome) {
                    write!(
                        actual,
                        " {}:{}:{}:{}",
                        entry.id, entry.weight, entry.min, entry.max
                    )
                    .unwrap();
                }
            } else {
                assert_eq!(kind, "spawn");
                let seed = fields.next().unwrap().parse::<i64>().unwrap();
                let mut c = Columns::with_options(seed, false, true);
                for x in 0..2 {
                    for z in 0..2 {
                        c.chunks.insert(
                            (x, z),
                            Chunk::generated(
                                Dimension::Overworld,
                                x,
                                z,
                                &blocks,
                                &vec![0; 65536],
                                [biome; 256],
                            ),
                        );
                    }
                }
                let mut placement = JavaRandom::new(4096);
                populate(&mut c, &mut placement, 0, 0, biome);
                write!(actual, " {seed} {}", placement.next_long()).unwrap();
                let mut animals = Vec::new();
                for chunk in c.chunks.values() {
                    let Value::List(entries) = &chunk.level_rest["Entities"] else {
                        panic!()
                    };
                    for mob in entries {
                        let Value::Compound(tag) = mob else { panic!() };
                        let Value::String(id) = &tag["id"] else {
                            panic!()
                        };
                        let Value::List(pos) = &tag["Pos"] else {
                            panic!()
                        };
                        let [Value::Double(x), Value::Double(y), Value::Double(z)] = pos.as_slice()
                        else {
                            panic!()
                        };
                        animals.push(format!("{id}:{x:?}:{y:?}:{z:?}"));
                    }
                }
                animals.sort();
                for animal in animals {
                    write!(actual, " {animal}").unwrap();
                }
                runs += 1;
            }
            assert_eq!(actual, row);
        }
        assert_eq!(biomes.len(), 59);
        assert_eq!(runs, biomes.len() + 10);
    }

    fn flat_run(floor: u16) -> Vec<Value> {
        let mut c = Columns::open(12345);
        let mut blocks = vec![0; 65536];
        for column in blocks.chunks_exact_mut(256) {
            column[63] = floor;
        }
        for x in -1..=0 {
            for z in -1..=0 {
                let chunk = Chunk::generated(
                    Dimension::Overworld,
                    x,
                    z,
                    &blocks,
                    &vec![0; 65536],
                    [14; 256],
                );
                c.chunks.insert((x, z), chunk);
            }
        }
        // java.util.Random(4096) starts below the 0.1 group threshold.
        populate(&mut c, &mut JavaRandom::new(4096), -16, -16, 14);
        let mut result = Vec::new();
        let mut ids = HashSet::new();
        for x in -1..=0 {
            for z in -1..=0 {
                let bytes = c.chunks[&(x, z)].encode().unwrap();
                let saved = Chunk::decode(&bytes, Dimension::Overworld, x, z).unwrap();
                let Value::List(entries) = &saved.level_rest["Entities"] else {
                    panic!()
                };
                for mob in entries {
                    let Value::Compound(t) = mob else { panic!() };
                    assert_eq!(t["id"], Value::String("MushroomCow".into()));
                    let Value::List(pos) = &t["Pos"] else {
                        panic!()
                    };
                    let [Value::Double(px), Value::Double(64.0), Value::Double(pz)] =
                        pos.as_slice()
                    else {
                        panic!()
                    };
                    assert!((-8.0..8.0).contains(px) && (-8.0..8.0).contains(pz));
                    assert_eq!((px.floor() as i32 >> 4, pz.floor() as i32 >> 4), (x, z));
                    let (Value::Long(a), Value::Long(b)) = (&t["UUIDMost"], &t["UUIDLeast"]) else {
                        panic!()
                    };
                    assert!(ids.insert((*a, *b)));
                    result.push(mob.clone());
                }
            }
        }
        result
    }

    #[test]
    fn herd_is_repeatable_owned_by_destination_and_survives_reload() {
        let herd = flat_run(110);
        assert!(herd.len() >= 4);
        assert_eq!(herd, flat_run(110));
        assert!(flat_run(7).is_empty());
    }
}
