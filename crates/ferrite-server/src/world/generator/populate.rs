//! Population of an Overworld chunk: `Chunk.populateChunk` and
//! `ChunkProviderGenerate.populate` with optional structure placement.
//!
//! Load order is x in the outer loop and z in the inner loop, the same
//! rectangle `tools/Oracle1710.java` writes. A chunk is populated when the
//! four-way check in `Chunk.populateChunk` first sees its neighbours, and
//! the flag is set before lakes so a nested load cannot enter twice.
//! Structure starts are prepared before population when enabled.

use super::biomes;
use super::decorate::decorate;
use super::dungeons::dungeon;
use super::lakes::{Columns, LAVA, WATER, freeze_and_snow, lake};
use super::ores;
use crate::world::Chunk;
use crate::world::Dimension;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, Weak};

impl Columns {
    /// Generates `count_x` by `count_z` chunks from `(x0, z0)`, x outer, z inner.
    pub fn load_rectangle(&mut self, x0: i32, z0: i32, count_x: i32, count_z: i32) {
        for dx in 0..count_x {
            for dz in 0..count_z {
                self.load_chunk(x0 + dx, z0 + dz);
            }
        }
    }

    /// `ChunkProviderServer.loadChunk`: generate, remember, then the four-way trigger.
    pub(super) fn load_chunk(&mut self, cx: i32, cz: i32) {
        if self.generate(cx, cz) {
            self.trigger(cx, cz);
        }
    }

    fn raw_chunk(&self, cx: i32, cz: i32) -> Chunk {
        let raw = self.terrain.provide(cx, cz);
        Chunk::generated(
            Dimension::Overworld,
            cx,
            cz,
            &raw.blocks,
            &raw.meta,
            raw.biomes,
        )
    }

    pub(super) fn generate(&mut self, cx: i32, cz: i32) -> bool {
        if self.chunks.contains_key(&(cx, cz)) {
            return false;
        }
        let chunk = self.raw_chunk(cx, cz);
        self.chunks.insert((cx, cz), chunk);
        if self.structures {
            self.structure_starts
                .prepare(self.seed, &self.terrain, cx, cz);
        }
        true
    }

    /// `Chunk.populateChunk`. `chunkExists` does not generate. The duplicate
    /// exists-checks in the bytecode do not change the condition.
    fn trigger(&mut self, x: i32, z: i32) {
        if !self.populated(x, z)
            && self.exists(x + 1, z + 1)
            && self.exists(x, z + 1)
            && self.exists(x + 1, z)
        {
            self.populate_at(x, z);
        }
        if self.exists(x - 1, z)
            && !self.populated(x - 1, z)
            && self.exists(x - 1, z + 1)
            && self.exists(x, z + 1)
        {
            self.populate_at(x - 1, z);
        }
        if self.exists(x, z - 1)
            && !self.populated(x, z - 1)
            && self.exists(x + 1, z - 1)
            && self.exists(x + 1, z)
        {
            self.populate_at(x, z - 1);
        }
        if self.exists(x - 1, z - 1)
            && !self.populated(x - 1, z - 1)
            && self.exists(x, z - 1)
            && self.exists(x - 1, z)
        {
            self.populate_at(x - 1, z - 1);
        }
    }

    fn exists(&self, x: i32, z: i32) -> bool {
        self.chunks.contains_key(&(x, z))
    }

    fn populated(&self, x: i32, z: i32) -> bool {
        self.chunks
            .get(&(x, z))
            .is_some_and(|chunk| chunk.terrain_populated)
    }

    fn populate_at(&mut self, cx: i32, cz: i32) {
        {
            let chunk = self
                .chunks
                .get_mut(&(cx, cz))
                .expect("chunk is loaded before populate");
            if chunk.terrain_populated {
                return;
            }
            // `Chunk.func_150809_p` sets the flag before the generator runs.
            chunk.terrain_populated = true;
        }
        let mut random = ores::decoration_random(self.seed, cx, cz);
        let origin_x = cx << 4;
        let origin_z = cz << 4;
        let mut village = false;
        if self.structures {
            let mut starts = std::mem::take(&mut self.structure_starts);
            village = starts.populate_with_villages(self, &mut random, cx, cz).1;
            starts.extend(std::mem::take(&mut self.structure_starts));
            self.structure_starts = starts;
        }
        // The biome object at the origin of chunk (cx + 1, cz + 1). Only the
        // desert and desert-hills objects skip the water roll, and the roll
        // itself is skipped: `nextInt(4)` is not drawn.
        let biome = self.biome_id(origin_x + 16, origin_z + 16);
        let dry = biome == biomes::DESERT as u8 || biome == biomes::DESERT_HILLS as u8;
        if !village && !dry && random.next_int_below(4) == 0 {
            let x = origin_x + random.next_int_below(16) + 8;
            let y = random.next_int_below(256);
            let z = origin_z + random.next_int_below(16) + 8;
            lake(self, &mut random, x, y, z, WATER);
        }
        if !village && random.next_int_below(8) == 0 {
            let x = origin_x + random.next_int_below(16) + 8;
            let band = random.next_int_below(248) + 8;
            let y = random.next_int_below(band);
            let z = origin_z + random.next_int_below(16) + 8;
            if y < 63 || random.next_int_below(10) == 0 {
                lake(self, &mut random, x, y, z, LAVA);
            }
        }
        for _ in 0..8 {
            let x = origin_x + random.next_int_below(16) + 8;
            let y = random.next_int_below(256);
            let z = origin_z + random.next_int_below(16) + 8;
            dungeon(self, &mut random, x, y, z);
        }
        decorate(self, &mut random, origin_x, origin_z, biome);
        super::animals::populate(self, &mut random, origin_x, origin_z, biome);
        freeze_and_snow(self, origin_x, origin_z);
    }
}

/// Ore veins of at most 32 blocks have the largest direct horizontal reach:
/// two chunks from their source. Two further source rings keep the canonical
/// population inputs stable when those neighbours themselves read decoration.
const POPULATION_RADIUS: i32 = 4;
const READ_RADIUS: i32 = 2;

/// Computes one target from raw terrain in a fixed x-outer, z-inner order.
/// Only scratch chunks are mutated, and only the target is returned.
pub(super) fn isolated_chunk(seed: i64, cx: i32, cz: i32, structures: bool) -> Chunk {
    PopulationWorker::new(seed).generate(cx, cz, structures)
}

type RawSlot = OnceLock<Box<Chunk>>;
type RawIndex = HashMap<(i32, i32), Weak<RawSlot>>;

/// Each loader has its own seed and index. Workers retain only the last
/// window they requested, so unused terrain expires without an eviction job.
#[derive(Clone)]
pub(crate) struct TerrainCache {
    seed: i64,
    index: Arc<Mutex<RawIndex>>,
}

impl TerrainCache {
    pub(crate) fn new(seed: i64) -> Self {
        Self {
            seed,
            index: Default::default(),
        }
    }

    pub(crate) fn worker(&self) -> PopulationWorker {
        PopulationWorker {
            cache: self.clone(),
            raw: HashMap::new(),
        }
    }
}

pub(crate) struct PopulationWorker {
    cache: TerrainCache,
    raw: HashMap<(i32, i32), Arc<RawSlot>>,
}

impl PopulationWorker {
    pub(crate) fn new(seed: i64) -> Self {
        TerrainCache::new(seed).worker()
    }

    fn reserve(&mut self, cx: i32, cz: i32) {
        let radius = POPULATION_RADIUS + READ_RADIUS;
        self.raw.retain(|&(x, z), _| {
            x.abs_diff(cx) <= radius as u32 && z.abs_diff(cz) <= radius as u32
        });
        let mut index = self.cache.index.lock().expect("terrain index poisoned");
        index.retain(|_, slot| slot.strong_count() != 0);
        for x in cx - radius..=cx + radius {
            for z in cz - radius..=cz + radius {
                self.raw.entry((x, z)).or_insert_with(|| {
                    let weak = index.entry((x, z)).or_default();
                    weak.upgrade().unwrap_or_else(|| {
                        let slot = Arc::new(OnceLock::new());
                        *weak = Arc::downgrade(&slot);
                        slot
                    })
                });
            }
        }
    }

    pub(crate) fn generate(&mut self, cx: i32, cz: i32, structures: bool) -> Chunk {
        self.populate(cx, cz, structures, None)
    }

    /// Run decoration against the saved terrain, not a replacement column.
    /// A cell different from the seed's raw terrain may already contain a
    /// player's edit or neighbouring decoration. Never overwrite such cells.
    pub(crate) fn finish(&mut self, cx: i32, cz: i32, structures: bool, mut saved: Chunk) -> Chunk {
        use fastnbt::Value;
        let mut scratch = saved.clone();
        for name in ["Entities", "TileEntities"] {
            scratch
                .level_rest
                .insert(name.into(), Value::List(Vec::new()));
        }
        scratch.generate_skylight_map(true);
        let mut decorated = self.populate(cx, cz, structures, Some(scratch));
        let raw = self.raw[&(cx, cz)].get().expect("reserved raw target");
        let position = |v: &Value| match v {
            Value::Compound(t) => match (t.get("x"), t.get("y"), t.get("z")) {
                (Some(Value::Int(x)), Some(Value::Int(y)), Some(Value::Int(z))) => {
                    ((*x >> 4, *z >> 4) == (cx, cz)).then_some((*x & 15, *y, *z & 15))
                }
                _ => None,
            },
            _ => None,
        };
        let mut protected = std::collections::HashSet::new();
        for key in ["TileEntities", "TileTicks"] {
            if let Some(Value::List(entries)) = saved.level_rest.get(key) {
                protected.extend(entries.iter().filter_map(position));
            }
        }
        // Vanilla tick lists overlap neighbouring chunks. Protect only updates
        // that actually belong to this column, not their wrapped coordinates.
        for tick in &saved.tile_ticks {
            if (tick.x >> 4, tick.z >> 4) == (cx, cz) {
                protected.insert((tick.x & 15, tick.y, tick.z & 15));
            }
        }
        for x in 0..16 {
            for z in 0..16 {
                for y in 0..256 {
                    let cell = |c: &Chunk| {
                        let b = c.block(x, y, z).unwrap();
                        (b.id, b.meta)
                    };
                    let before = cell(&saved);
                    let after = cell(&decorated);
                    if before != after && before == cell(raw) && !protected.contains(&(x, y, z)) {
                        saved.set_block(x, y, z, after.0, after.1);
                    }
                }
            }
        }
        for name in ["TileEntities", "Entities"] {
            let Some(Value::List(new)) = decorated.level_rest.remove(name) else {
                continue;
            };
            let mut existing = match saved.level_rest.get_mut(name) {
                Some(Value::List(list)) => std::mem::take(list),
                None => Vec::new(),
                _ => continue,
            };
            for entry in new {
                if name == "TileEntities" {
                    let Some((x, y, z)) = position(&entry) else {
                        continue;
                    };
                    if protected.contains(&(x, y, z))
                        || saved.block_id(x, y, z) != decorated.block_id(x, y, z)
                    {
                        continue;
                    }
                } else if let Value::Compound(t) = &entry {
                    let uuid = |tag: &crate::world::Compound| match (
                        tag.get("UUIDMost"),
                        tag.get("UUIDLeast"),
                    ) {
                        (Some(Value::Long(high)), Some(Value::Long(low))) => Some((*high, *low)),
                        _ => None,
                    };
                    if uuid(t).is_some_and(|id| {
                        existing
                            .iter()
                            .any(|old| matches!(old, Value::Compound(o) if uuid(o) == Some(id)))
                    }) {
                        continue;
                    }
                }
                existing.push(entry);
            }
            saved.level_rest.insert(name.into(), Value::List(existing));
        }
        saved.terrain_populated = true;
        saved.light_populated = false;
        saved.needs_initial_save = true;
        saved.generate_skylight_map(true);
        saved
    }

    fn populate(&mut self, cx: i32, cz: i32, structures: bool, target: Option<Chunk>) -> Chunk {
        // Test-only phase timing, enabled by FERRITE_D12_TIMING. Every
        // measurement is compiled out of production builds via #[cfg(test)],
        // so release code carries no timing overhead at all.
        #[cfg(test)]
        let timing = std::env::var_os("FERRITE_D12_TIMING").is_some();
        #[cfg(test)]
        let t0 = timing.then(std::time::Instant::now);
        self.reserve(cx, cz);
        #[cfg(test)]
        let t_reserve = timing.then(std::time::Instant::now);
        let mut columns = Columns::with_options(self.cache.seed, structures, true);
        columns.chunks.reserve(self.raw.len());
        #[cfg(test)]
        let t_columns = timing.then(std::time::Instant::now);
        // No index lock during expensive work. Terrain depends only on the
        // seed and coordinates. Population still uses canonical x/z order.
        #[cfg(test)]
        let mut raw_calls = 0u64;
        for (&(x, z), slot) in &self.raw {
            let raw = slot.get_or_init(|| {
                #[cfg(test)]
                {
                    raw_calls += 1;
                }
                Box::new(columns.raw_chunk(x, z))
            });
            columns.chunks.insert((x, z), raw.as_ref().clone());
        }
        if let Some(target) = target {
            columns.chunks.insert((cx, cz), target);
        }
        #[cfg(test)]
        let t_raw = timing.then(std::time::Instant::now);
        if structures {
            columns.structure_starts.prepare_window(
                self.cache.seed,
                &columns.terrain,
                cx,
                cz,
                POPULATION_RADIUS + READ_RADIUS,
            );
        }
        #[cfg(test)]
        let t_prepare = timing.then(std::time::Instant::now);
        for dx in -POPULATION_RADIUS..=POPULATION_RADIUS {
            for dz in -POPULATION_RADIUS..=POPULATION_RADIUS {
                columns.populate_at(cx + dx, cz + dz);
            }
        }
        #[cfg(test)]
        let t_populate = timing.then(std::time::Instant::now);
        let chunk = columns
            .chunks
            .remove(&(cx, cz))
            .expect("the target was generated");
        #[cfg(test)]
        if let (
            Some(t0),
            Some(t_reserve),
            Some(t_columns),
            Some(t_raw),
            Some(t_prepare),
            Some(t_populate),
        ) = (t0, t_reserve, t_columns, t_raw, t_prepare, t_populate)
        {
            let ms = |a: std::time::Instant, b: std::time::Instant| (b - a).as_secs_f64() * 1000.0;
            println!(
                "timing ({cx},{cz}) structures={structures} reserve {:.2} ms, columns {:.2} ms, raw {:.2} ms ({} new), prepare_window {:.2} ms, population {:.2} ms",
                ms(t0, t_reserve),
                ms(t_reserve, t_columns),
                ms(t_columns, t_raw),
                raw_calls,
                ms(t_raw, t_prepare),
                ms(t_prepare, t_populate),
            );
        }
        chunk
    }
}

/// The two callbacks run one at a time and return nothing borrowed, including
/// when a vein loads a neighbour and that load populates another chunk.
pub(super) fn place_ores(
    columns: &mut Columns,
    random: &mut crate::world::random::JavaRandom,
    origin_x: i32,
    origin_z: i32,
) {
    let world = std::cell::RefCell::new(columns);
    ores::generate_ores(
        random,
        origin_x,
        origin_z,
        |x, y, z| world.borrow_mut().block(x, y, z).0 == 1,
        |x, y, z, id| world.borrow_mut().set(x, y, z, id, 0),
    );
}

#[cfg(test)]
mod tests {
    use super::super::oracle;
    use super::*;

    #[test]
    fn dungeon_spawners_loot_and_next_draw_match_java() {
        use crate::world::random::JavaRandom;
        use fastnbt::Value;
        // Oracle1710 dungeons, one doorway through either possible wall.
        let mut world = Columns::with_options(1, false, true);
        let mut actual = String::new();
        use std::fmt::Write;
        for seed in 0..64 {
            let x = seed * 16 + 8;
            for dx in -4..=4 {
                for z in 4..=12 {
                    for y in 158..=164 {
                        let door = dx >= 3 && z == 8 && matches!(y, 160 | 161);
                        world.set(x + dx, y, z, u16::from(!door), 0);
                    }
                }
            }
            let mut rng = JavaRandom::new(seed as i64);
            assert!(dungeon(&mut world, &mut rng, x, 160, 8));
            let next = rng.next_long();
            let data = world.chunks[&(seed, 0)].encode().unwrap();
            let chunk = Chunk::decode(&data, Dimension::Overworld, seed, 0).unwrap();
            let Value::List(tiles) = &chunk.level_rest["TileEntities"] else {
                panic!("no tiles")
            };
            let tag = tiles
                .iter()
                .find_map(|tile| match tile {
                    Value::Compound(tag) if tag["id"] == Value::String("MobSpawner".into()) => {
                        Some(tag)
                    }
                    _ => None,
                })
                .expect("missing dungeon spawner");
            let Value::String(mob) = &tag["EntityId"] else {
                panic!()
            };
            writeln!(actual, "room {seed} {mob} {next}").unwrap();
            assert_eq!(tag["x"], Value::Int(x));
            for (field, value) in [
                ("Delay", 20),
                ("MinSpawnDelay", 200),
                ("MaxSpawnDelay", 800),
                ("SpawnCount", 4),
                ("MaxNearbyEntities", 6),
                ("RequiredPlayerRange", 16),
                ("SpawnRange", 4),
            ] {
                assert_eq!(tag[field], Value::Short(value));
            }
            let mut rows = std::collections::BTreeMap::new();
            for tile in tiles {
                let Value::Compound(chest) = tile else {
                    panic!()
                };
                if chest["id"] != Value::String("Chest".into()) {
                    continue;
                }
                let (Value::Int(cx), Value::Int(cz), Value::List(items)) =
                    (&chest["x"], &chest["z"], &chest["Items"])
                else {
                    panic!()
                };
                assert_eq!(chest["y"], Value::Int(160));
                assert_eq!(chunk.block_id(cx & 15, 160, cz & 15), 54);
                let mut row = format!("chest {cx} {cz}");
                oracle::append_items(&mut row, items, false);
                assert!(rows.insert((*cx, *cz), row).is_none());
            }
            for row in rows.values() {
                writeln!(actual, "{row}").unwrap();
            }
        }
        let expected = include_str!("../../../data/dungeons-1.7.10.txt");
        assert_eq!(actual.lines().count(), expected.lines().count());
        for (i, (a, b)) in actual.lines().zip(expected.lines()).enumerate() {
            assert_eq!(a, b, "dungeon fixture line {}", i + 1);
        }
    }

    #[test]
    fn mine_spawner_survives_reload_and_is_removed_when_broken() {
        use fastnbt::Value;
        let chunk = isolated_chunk(12345, -88, -3, true);
        let bytes = chunk.encode().unwrap();
        let mut saved = Chunk::decode(&bytes, Dimension::Overworld, -88, -3).unwrap();
        assert_eq!(saved.block_id(0, 43, 15), 52);
        let Value::List(tiles) = &saved.level_rest["TileEntities"] else {
            panic!("missing tiles")
        };
        let matching = tiles
            .iter()
            .filter_map(|entry| match entry {
                Value::Compound(t)
                    if t["x"] == Value::Int(-1408)
                        && t["z"] == Value::Int(-33)
                        && t["y"] == Value::Int(43) =>
                {
                    Some(t)
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(matching.len(), 1);
        assert_eq!(matching[0]["id"], Value::String("MobSpawner".into()));
        assert_eq!(matching[0]["EntityId"], Value::String("CaveSpider".into()));
        assert_eq!(matching[0]["Delay"], Value::Short(20));
        let count = tiles.len();
        saved.set_block(0, 43, 15, 0, 0).unwrap();
        let Value::List(remaining) = &saved.level_rest["TileEntities"] else {
            panic!("missing list")
        };
        assert_eq!(remaining.len(), count - 1);
    }
    #[test]
    fn stronghold_spawner_respects_map_features() {
        use fastnbt::Value;
        let chunk = isolated_chunk(12345, -46, 59, true);
        assert_eq!(chunk.block_id(11, 38, 12), 52);
        let bytes = chunk.encode().unwrap();
        let saved = Chunk::decode(&bytes, Dimension::Overworld, -46, 59).unwrap();
        let Value::List(tiles) = &saved.level_rest["TileEntities"] else {
            panic!("missing tiles")
        };
        let matching = tiles
            .iter()
            .filter_map(|entry| match entry {
                Value::Compound(t)
                    if t["x"] == Value::Int(-725)
                        && t["z"] == Value::Int(956)
                        && t["y"] == Value::Int(38) =>
                {
                    Some(t)
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(matching.len(), 1);
        assert_eq!(matching[0]["id"], Value::String("MobSpawner".into()));
        assert_eq!(matching[0]["EntityId"], Value::String("Silverfish".into()));
        let disabled = isolated_chunk(12345, -46, 59, false);
        assert_ne!(disabled.block_id(11, 38, 12), 52);
    }
    #[test]
    fn smithy_villager_respects_map_features() {
        use fastnbt::Value;
        let chunk = isolated_chunk(12345, 81, -81, true);
        let bytes = chunk.encode().unwrap();
        let saved = Chunk::decode(&bytes, Dimension::Overworld, 81, -81).unwrap();
        let Value::List(entities) = &saved.level_rest["Entities"] else {
            panic!("missing entities")
        };
        let villagers = entities
            .iter()
            .filter_map(|entry| match entry {
                Value::Compound(t) if t["id"] == Value::String("Villager".into()) => Some(t),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert!(
            villagers.iter().any(|t| t["Profession"] == Value::Int(3)),
            "chunk (81,-81) has no smithy villager"
        );
        let disabled = isolated_chunk(12345, 81, -81, false);
        let disabled_bytes = disabled.encode().unwrap();
        let disabled_saved = Chunk::decode(&disabled_bytes, Dimension::Overworld, 81, -81).unwrap();
        let Value::List(disabled_entities) = &disabled_saved.level_rest["Entities"] else {
            panic!("missing entities")
        };
        assert!(
            disabled_entities
                .iter()
                .all(|entry| !matches!(entry, Value::Compound(t) if t["id"] == Value::String("Villager".into()))),
            "disabled chunk (81,-81) still has villagers"
        );
        // A second reload of the same chunk reproduces the full Entities list,
        // including UUIDs, byte-for-byte.
        let again = isolated_chunk(12345, 81, -81, true);
        let again_bytes = again.encode().unwrap();
        let again_saved = Chunk::decode(&again_bytes, Dimension::Overworld, 81, -81).unwrap();
        assert_eq!(
            again_saved.level_rest["Entities"],
            saved.level_rest["Entities"]
        );
    }
    /// `tools/Oracle1710.java pop`, using the structures flag in the header. The file is not committed.
    /// `FERRITE_ORACLE` is the dump and `FERRITE_GEN_SEED` is its seed.
    #[test]
    #[ignore]
    fn matches_oracle_population() {
        let path = std::env::var("FERRITE_ORACLE").expect("FERRITE_ORACLE");
        let seed: i64 = std::env::var("FERRITE_GEN_SEED")
            .expect("FERRITE_GEN_SEED")
            .parse()
            .unwrap();
        let data = std::fs::read(&path).unwrap();
        let dump = oracle::parse(&data, seed).unwrap();
        assert_eq!(dump.mode, oracle::Mode::Population);
        let mut world = Columns::with_options(seed, dump.structures, false);
        world.load_rectangle(dump.origin.0, dump.origin.1, dump.size.0, dump.size.1);

        let (mut deep, mut high) = (0, 0);
        let mut populated = 0;
        let mut biome_diffs = 0;
        let mut pairs: std::collections::BTreeMap<(u16, u16), (u32, u32)> =
            std::collections::BTreeMap::new();
        for record in &dump.records {
            let (cx, cz) = (record.cx, record.cz);
            let ours = world
                .chunks
                .get(&(cx, cz))
                .expect("rectangle covers the dump");
            assert_eq!(
                ours.terrain_populated, record.populated,
                "populated flag ({cx},{cz})"
            );
            record.assert_heights(ours);
            if ours.terrain_populated {
                populated += 1;
            }
            for index in 0..oracle::CELLS {
                let id = record.id(index);
                let meta = record.meta(index);
                let x = (index / (16 * 256)) as i32;
                let z = ((index / 256) % 16) as i32;
                let y = (index % 256) as i32;
                let sample = ours.block(x, y, z).unwrap();
                if sample.id != id || sample.meta != meta {
                    let slot = pairs.entry((id, sample.id)).or_insert((0, 0));
                    if y < 32 {
                        deep += 1;
                        slot.0 += 1;
                    } else {
                        high += 1;
                        slot.1 += 1;
                    }
                    if deep + high <= 12 {
                        println!(
                            "({cx},{cz}) ({x},{y},{z}) vanilla {id}/{meta} ferrite {}/{}",
                            sample.id, sample.meta
                        );
                    }
                }
            }
            for lz in 0..16 {
                for lx in 0..16 {
                    let got = ours.biome(lx, lz).unwrap();
                    if record.biomes[(lz * 16 + lx) as usize] != got {
                        biome_diffs += 1;
                    }
                }
            }
        }
        let mut ranked: Vec<_> = pairs.into_iter().collect();
        ranked.sort_by_key(|(_, (low, above))| std::cmp::Reverse(low + above));
        for ((vanilla, ferrite), (low, above)) in ranked.iter().take(16) {
            println!("vanilla {vanilla} ferrite {ferrite}: y<32 {low}, y>=32 {above}");
        }
        println!(
            "seed {}: structures {}, populated {populated}, diffs y<32 {deep}, y>=32 {high}, biome diffs {biome_diffs}",
            dump.seed, dump.structures
        );
        assert_eq!(deep + high, 0, "block diffs against the Java dump");
        assert_eq!(biome_diffs, 0, "biome diffs against the Java dump");
    }

    fn witches(chunk: &Chunk, cx: i32, cz: i32) -> Vec<(String, i64, i64)> {
        use fastnbt::Value::*;
        let saved = Chunk::decode(&chunk.encode().unwrap(), Dimension::Overworld, cx, cz).unwrap();
        let List(entries) = &saved.level_rest["Entities"] else {
            panic!()
        };
        let mut result = Vec::new();
        for entry in entries {
            let Compound(t) = entry else { panic!() };
            if t["id"] != String("Witch".into()) {
                continue;
            }
            let List(pos) = &t["Pos"] else { panic!() };
            let [Double(x), Double(y), Double(z)] = pos.as_slice() else {
                panic!()
            };
            assert_eq!((x.floor() as i32 >> 4, z.floor() as i32 >> 4), (cx, cz));
            assert_eq!(t["HealF"], Float(26.0));
            let (Short(h), Byte(p), Long(a), Long(b)) = (
                &t["Health"],
                &t["PersistenceRequired"],
                &t["UUIDMost"],
                &t["UUIDLeast"],
            ) else {
                panic!()
            };
            result.push((format!("Witch {x:.1} {y:.1} {z:.1} {h} {p}"), *a, *b));
        }
        result.sort();
        result
    }
    #[test]
    fn hut_witch_survives_reload_and_respects_map_features() {
        let mut ids = std::collections::HashSet::new();
        for (x, z) in [(-26, 49), (49, -18)] {
            let run = |enabled| witches(&isolated_chunk(12345, x, z, enabled), x, z);
            let rows = run(true);
            assert_eq!(rows.len(), 1);
            assert_eq!(rows, run(true));
            assert!(ids.insert((rows[0].1, rows[0].2)));
            assert!(run(false).is_empty());
        }
    }
    fn isolated_differences(
        seed: i64,
        structures: bool,
        path: &str,
        record: &oracle::Record<'_>,
    ) -> usize {
        let chunk = isolated_chunk(seed, record.cx, record.cz, structures);
        if let Ok(expected) = std::fs::read_to_string(format!("{path}.witches")) {
            assert_eq!(
                witches(&chunk, record.cx, record.cz)
                    .into_iter()
                    .map(|row| row.0)
                    .collect::<Vec<_>>(),
                expected.lines().collect::<Vec<_>>()
            );
        }
        if let Ok(expected) = std::fs::read_to_string(format!("{path}.chests")) {
            assert_eq!(
                oracle::containers(&chunk, record.cx, record.cz),
                expected.lines().collect::<Vec<_>>()
            );
        }
        if let Ok(expected) = std::fs::read_to_string(format!("{path}.villagers")) {
            assert_eq!(
                oracle::villagers(&chunk, record.cx, record.cz),
                expected.lines().collect::<Vec<_>>()
            );
        }
        assert!(chunk.terrain_populated);
        assert!(!chunk.light_populated);
        let mut differences = 0;
        for index in 0..oracle::CELLS {
            let x = (index / (16 * 256)) as i32;
            let z = ((index / 256) % 16) as i32;
            let y = (index % 256) as i32;
            let sample = chunk.block(x, y, z).unwrap();
            if sample.id != record.id(index) || sample.meta != record.meta(index) {
                if differences < 8 {
                    println!(
                        "({x},{y},{z}) vanilla {}/{} ferrite {}/{}",
                        record.id(index),
                        record.meta(index),
                        sample.id,
                        sample.meta
                    );
                }
                differences += 1;
            }
        }
        record.assert_heights(&chunk);
        differences
            + (0..256)
                .filter(|&index| {
                    chunk
                        .biome((index % 16) as i32, (index / 16) as i32)
                        .unwrap()
                        != record.biomes[index]
                })
                .count()
    }

    /// Java runs the identical raw halo and canonical population order.
    #[test]
    #[ignore]
    fn matches_isolated_oracle_population() {
        let path = std::env::var("FERRITE_ORACLE").expect("FERRITE_ORACLE");
        let seed: i64 = std::env::var("FERRITE_GEN_SEED")
            .expect("FERRITE_GEN_SEED")
            .parse()
            .unwrap();
        let data = std::fs::read(&path).unwrap();
        let dump = oracle::parse(&data, seed).unwrap();
        assert_eq!(dump.mode, oracle::Mode::Population);
        assert_eq!(dump.size, (1, 1));
        assert_eq!(dump.records.len(), 1);
        assert!(dump.records[0].populated);
        let differences = isolated_differences(seed, dump.structures, &path, &dump.records[0]);
        println!("seed {seed}: isolated population differences {differences}");
        if let Ok(path) = std::env::var("FERRITE_ORACLE_WITHOUT_STRUCTURES") {
            let data = std::fs::read(path).unwrap();
            let baseline = oracle::parse(&data, seed).unwrap();
            assert!(!baseline.structures);
            assert!(dump.structures);
            assert_eq!(baseline.mode, dump.mode);
            assert_eq!(baseline.origin, dump.origin);
            assert_eq!(baseline.size, dump.size);
            assert!(baseline.records[0].populated);
            let vanilla = &dump.records[0];
            let plain = &baseline.records[0];
            let ours = isolated_chunk(seed, vanilla.cx, vanilla.cz, true);
            let mut structure_cells = 0;
            let mut structure_differences = 0;
            for index in 0..oracle::CELLS {
                if vanilla.id(index) == plain.id(index) && vanilla.meta(index) == plain.meta(index)
                {
                    continue;
                }
                let x = (index / (16 * 256)) as i32;
                let z = ((index / 256) % 16) as i32;
                let y = (index % 256) as i32;
                structure_cells += 1;
                let sample = ours.block(x, y, z).unwrap();
                if sample.id != vanilla.id(index) || sample.meta != vanilla.meta(index) {
                    println!(
                        "structure ({x},{y},{z}) vanilla {}/{} ferrite {}/{}",
                        vanilla.id(index),
                        vanilla.meta(index),
                        sample.id,
                        sample.meta
                    );
                    structure_differences += 1;
                }
            }
            assert!(
                structure_cells > 0,
                "Java pair contains no structure changes"
            );
            println!("structure-only differences {structure_differences} of {structure_cells}");
            assert_eq!(structure_differences, 0);
        }
        assert_eq!(differences, 0);
    }

    #[test]
    #[ignore]
    fn benchmark_population_windows() {
        use std::time::Instant;
        let cache = TerrainCache::new(12345);
        let mut a = cache.worker();
        let mut b = cache.worker();

        let cold = Instant::now();
        let cold_chunk = a.generate(-46, 59, true);
        let cold_ms = cold.elapsed().as_secs_f64() * 1000.0;

        let warm = Instant::now();
        let warm_chunk = a.generate(-46, 59, true);
        let warm_ms = warm.elapsed().as_secs_f64() * 1000.0;

        assert_eq!(
            fingerprint(&cold_chunk),
            fingerprint(&warm_chunk),
            "cold and warm fingerprints differ"
        );

        let adjacent = Instant::now();
        let _ = b.generate(-45, 59, true);
        let adjacent_ms = adjacent.elapsed().as_secs_f64() * 1000.0;
        let adjacent_live = cache
            .index
            .lock()
            .unwrap()
            .values()
            .filter(|slot| slot.strong_count() > 0)
            .count();

        let distant = Instant::now();
        let _ = a.generate(81, -81, true);
        let distant_ms = distant.elapsed().as_secs_f64() * 1000.0;
        let distant_live = cache
            .index
            .lock()
            .unwrap()
            .values()
            .filter(|slot| slot.strong_count() > 0)
            .count();

        println!(
            "cold {cold_ms:.2} ms, warm {warm_ms:.2} ms, adjacent {adjacent_ms:.2} ms, distant {distant_ms:.2} ms"
        );
        println!("raw a {} slots, raw b {} slots", a.raw.len(), b.raw.len());
        println!("live slots after adjacent {adjacent_live}, after distant {distant_live}");
        assert_eq!(adjacent_live, 182, "live slots after adjacent");
        assert_eq!(distant_live, 338, "live slots after distant");

        drop(a);
        drop(b);
        let live = cache
            .index
            .lock()
            .unwrap()
            .values()
            .filter(|slot| slot.strong_count() > 0)
            .count();
        assert_eq!(live, 0, "live slots remain after dropping workers");
    }
    #[test]
    fn neighbouring_workers_share_only_immutable_terrain() {
        let cache = TerrainCache::new(12345);
        let mut a = cache.worker();
        let mut b = cache.worker();
        let (left, right) = std::thread::scope(|scope| {
            let task = scope.spawn(|| a.generate(-26, 49, true));
            let right = b.generate(-25, 49, true);
            (task.join().unwrap(), right)
        });
        let side = (2 * (POPULATION_RADIUS + READ_RADIUS) + 1) as usize;
        assert_eq!(cache.index.lock().unwrap().len(), side * (side + 1));
        let mut shared = 0;
        for (key, slot) in &a.raw {
            if let Some(other) = b.raw.get(key) {
                assert!(Arc::ptr_eq(slot, other));
                assert!(slot.get().is_some());
                shared += 1;
            }
        }
        assert_eq!(shared, side * (side - 1));
        assert_eq!(
            fingerprint(&left),
            fingerprint(&isolated_chunk(12345, -26, 49, true))
        );
        assert_eq!(
            fingerprint(&right),
            fingerprint(&isolated_chunk(12345, -25, 49, true))
        );
        let old = Arc::downgrade(&a.raw[&(-26, 49)]);
        drop(b);
        a.reserve(200, 200);
        assert!(old.upgrade().is_none());
        assert_eq!(cache.index.lock().unwrap().len(), side * side);
    }

    #[test]
    fn pending_tick_protects_raw_stone_from_an_actual_ore_vein() {
        use crate::world::ticks::TileTick;
        let mut worker = PopulationWorker::new(12345);
        let mut raw = Columns::with_options(12345, false, true).raw_chunk(0, 0);
        let decorated = worker.generate(0, 0, false);
        let (x, y, z) = (0..16)
            .flat_map(|x| (0..16).flat_map(move |z| (1..64).map(move |y| (x, y, z))))
            .find(|&(x, y, z)| {
                raw.block_id(x, y, z) == 1 && matches!(decorated.block_id(x, y, z), 14..=16)
            })
            .expect("seed has an ore replacing stone");
        raw.set_tile_ticks(vec![TileTick {
            block: 1,
            x,
            y,
            z,
            t: 99,
            p: 2,
        }]);
        let mut finished = worker.finish(0, 0, false, raw);
        assert_eq!(finished.block_id(x, y, z), 1);
        assert_eq!(finished.take_tile_ticks()[0].t, 99);
    }

    #[test]
    fn finish_preserves_saved_data_and_actually_decorates_raw_stone() {
        use fastnbt::Value;
        let mut worker = PopulationWorker::new(12345);
        let mut stored = Columns::with_options(12345, false, true).raw_chunk(0, 0);
        assert!(!stored.terrain_populated && !stored.light_populated);
        stored.set_block(8, 12, 8, 3000, 7).unwrap();
        let pending = Value::Compound(crate::world::Compound::from([
            ("i".into(), Value::Int(1)),
            ("x".into(), Value::Int(8)),
            ("y".into(), Value::Int(12)),
            ("z".into(), Value::Int(8)),
            ("t".into(), Value::Int(17)),
            ("ForgeData".into(), Value::Long(42)),
        ]));
        stored
            .level_rest
            .insert("TileTicks".into(), Value::List(vec![pending.clone()]));
        let entity = Value::Compound(crate::world::Compound::from([
            ("id".into(), Value::String("ModEntity".into())),
            ("Inventory".into(), Value::List(vec![pending.clone()])),
        ]));
        stored
            .level_rest
            .insert("Entities".into(), Value::List(vec![entity.clone()]));
        let tile = Value::Compound(crate::world::Compound::from([
            ("x".into(), Value::Int(8)),
            ("y".into(), Value::Int(12)),
            ("z".into(), Value::Int(8)),
            ("id".into(), Value::String("ModMachine".into())),
        ]));
        stored
            .level_rest
            .insert("TileEntities".into(), Value::List(vec![tile.clone()]));
        stored
            .level_rest
            .insert("CustomTag".into(), Value::Long(123));
        let stored = Chunk::decode(&stored.encode().unwrap(), Dimension::Overworld, 0, 0).unwrap();
        let mut done = worker.finish(0, 0, false, stored);
        assert!(done.needs_initial_light() && done.take_initial_save());
        let done = Chunk::decode(&done.encode().unwrap(), Dimension::Overworld, 0, 0).unwrap();
        let block = done.block(8, 12, 8).unwrap();
        assert_eq!((block.id, block.meta), (3000, 7));
        assert_eq!(done.level_rest["CustomTag"], Value::Long(123));
        assert_eq!(done.level_rest["TileTicks"], Value::List(vec![pending]));
        assert!(done.tile_ticks.is_empty());
        assert!(
            matches!(&done.level_rest["Entities"], Value::List(list) if list.contains(&entity))
        );
        assert!(
            matches!(&done.level_rest["TileEntities"], Value::List(list) if list.contains(&tile))
        );
        assert!(
            (0..16).any(
                |x| (0..16).any(|z| (1..64).any(|y| matches!(done.block_id(x, y, z), 14..=16)))
            )
        );
    }

    #[test]
    fn cached_terrain_stays_raw_after_neighbour_population() {
        let mut worker = PopulationWorker::new(12345);
        worker.generate(-25, 49, false);
        let cached = worker.generate(-26, 49, true);
        assert_eq!(
            fingerprint(&cached),
            fingerprint(&isolated_chunk(12345, -26, 49, true))
        );
        assert_eq!(
            worker.raw.len(),
            ((POPULATION_RADIUS + READ_RADIUS) * 2 + 1).pow(2) as usize
        );
        assert!(worker.raw.values().all(|slot| {
            slot.get()
                .is_some_and(|chunk| !chunk.terrain_populated && !chunk.light_populated)
        }));
        assert_eq!(cached.block(1, 66, 1).unwrap().id, 85);
        assert_eq!(cached.block(1, 66, 5).unwrap().id, 85);
    }

    #[test]
    fn mine_blocks_and_forest_canopy_match_java_without_external_fixtures() {
        let chunk = isolated_chunk(12345, -96, -65, true);
        for (x, y, z, id, meta) in [
            (0, 20, 12, 85, 0), // support
            (0, 22, 12, 5, 0),
            (13, 22, 12, 30, 0),
            (14, 20, 9, 66, 0),
            (0, 69, 0, 18, 8), // overlapping canopies
            (8, 73, 5, 18, 10),
            (13, 68, 0, 175, 5), // double plant
            (13, 69, 0, 175, 8),
        ] {
            let block = chunk.block(x, y, z).unwrap();
            assert_eq!((block.id, block.meta), (id, meta), "at {x},{y},{z}");
        }
    }

    #[test]
    fn adjacent_requests_keep_the_isolated_structure_at_seed_42() {
        // Oracle1710 isolated 42 182 -103 1 1 1: a single combined window
        // for this pair loses 1129 structure changes, in either request order.
        let mut first = None;
        for order in [[-104, -103], [-103, -104]] {
            let mut worker = PopulationWorker::new(42);
            for z in order {
                let c = worker.generate(182, z, true);
                if z == -103 {
                    for (y, meta) in [(67, 0), (68, 0), (69, 0), (70, 0), (71, 2)] {
                        let block = c.block(0, y, 0).unwrap();
                        assert_eq!((block.id, block.meta), (3, meta));
                    }
                    let result = fingerprint(&c);
                    if let Some(previous) = &first {
                        assert!(&result == previous, "request order changed NBT");
                    } else {
                        first = Some(result);
                    }
                }
            }
        }
    }

    #[test]
    fn overlapping_swamp_crowns_preserve_java_heights_and_decay_bits() {
        // Oracle1710 isolated 98765 26 38 1 1 0: the small-oak replacement
        // rule used to leave the last column at 63 and flip decay bits.
        let chunk = isolated_chunk(98765, 26, 38, false);
        assert_eq!(chunk.height_value(13, 9), 67);
        for (x, y, z, meta) in [(7, 65, 4, 0), (8, 67, 2, 8), (9, 66, 1, 0)] {
            let block = chunk.block(x, y, z).unwrap();
            assert_eq!((block.id, block.meta), (18, meta), "at {x},{y},{z}");
        }
    }

    #[test]
    fn swamp_hut_supports_reach_the_ground() {
        let chunk = isolated_chunk(12345, 49, -18, true);
        for (x, z, base) in [(2, 1, 62), (2, 5, 61), (7, 1, 61), (7, 5, 60)] {
            for y in base..=67 {
                let block = chunk.block(x, y, z).unwrap();
                assert_eq!((block.id, block.meta), (17, 0), "support at {x},{y},{z}");
            }
        }
        let floor = chunk.block(0, 65, 2).unwrap();
        assert_eq!((floor.id, floor.meta), (5, 1));
    }

    fn fingerprint(chunk: &Chunk) -> (u64, fastnbt::Value) {
        use std::hash::{Hash, Hasher};
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        chunk.terrain_populated.hash(&mut hash);
        chunk.light_populated.hash(&mut hash);
        for lx in 0..16 {
            for lz in 0..16 {
                chunk.biome(lx, lz).hash(&mut hash);
                for y in 0..256 {
                    let sample = chunk.block(lx, y, lz).unwrap();
                    (sample.id, sample.meta).hash(&mut hash);
                }
            }
        }
        let nbt = fastnbt::from_bytes(&chunk.encode().unwrap()).unwrap();
        (hash.finish(), nbt)
    }

    #[test]
    fn isolated_population_ignores_order_and_worker_count() {
        use std::sync::{Arc, Mutex, mpsc};
        let coordinates = [(0, 0), (-2, -3), (3, -2), (1, 1)];
        let generator = Arc::new(crate::world::generator::Generator::new(12345));
        let expected: Vec<(u64, fastnbt::Value)> = coordinates
            .iter()
            .rev()
            .map(|&(x, z)| fingerprint(&generator.populated_chunk(x, z)))
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();

        for workers in [1, 2, 4, 8] {
            let (jobs_tx, jobs_rx) = mpsc::channel();
            let (results_tx, results_rx) = mpsc::channel();
            let jobs_rx = Arc::new(Mutex::new(jobs_rx));
            let mut handles = Vec::new();
            for _ in 0..workers {
                let generator = Arc::clone(&generator);
                let jobs_rx = Arc::clone(&jobs_rx);
                let results_tx = results_tx.clone();
                handles.push(std::thread::spawn(move || {
                    loop {
                        let job = jobs_rx.lock().unwrap().recv();
                        let Ok((index, x, z)) = job else { break };
                        let hash = fingerprint(&generator.populated_chunk(x, z));
                        results_tx.send((index, hash)).unwrap();
                    }
                }));
            }
            drop(results_tx);
            for (index, &(x, z)) in coordinates.iter().enumerate() {
                jobs_tx.send((index, x, z)).unwrap();
            }
            drop(jobs_tx);
            let mut actual: Vec<Option<(u64, fastnbt::Value)>> = vec![None; coordinates.len()];
            for (index, hash) in results_rx {
                actual[index] = Some(hash);
            }
            let actual: Vec<(u64, fastnbt::Value)> =
                actual.into_iter().map(Option::unwrap).collect();
            for handle in handles {
                handle.join().unwrap();
            }
            assert_eq!(actual, expected, "{workers} workers");
        }
    }

    #[test]
    fn structure_results_survive_worker_reuse_and_reversed_requests() {
        // Compare shared cache workers with independently generated chunks.
        let jobs = [
            (-26, 49),
            (-25, 49),
            (49, -18),
            (49, -17),
            (-46, 59),
            (-45, 59),
        ];
        assert_worker_reuse(12345, jobs);
    }

    /// D12 acceptance run: all eight lanes get distinct targets in both
    /// passes, including negative coordinates and both signed seed limits.
    #[test]
    #[ignore]
    fn signed_seed_limits_match_across_workers() {
        let jobs = [
            (-1, -1),
            (-1, 0),
            (0, -1),
            (0, 0),
            (1, 0),
            (0, 1),
            (1, 1),
            (-2, -2),
        ];
        for seed in [i64::MIN, i64::MAX] {
            assert_worker_reuse(seed, jobs);
        }
    }

    fn assert_worker_reuse<const N: usize>(seed: i64, jobs: [(i32, i32); N]) {
        let reference = jobs.map(|(x, z)| fingerprint(&isolated_chunk(seed, x, z, true)));
        for workers in [1, 2, 4, 8] {
            let cache = TerrainCache::new(seed);
            let reference = &reference;
            std::thread::scope(|scope| {
                for lane in 0..workers {
                    let mut worker = cache.worker();
                    scope.spawn(move || {
                        for request in (lane..jobs.len() * 2).step_by(workers) {
                            let i = if request < jobs.len() {
                                jobs.len() - 1 - request
                            } else {
                                request - jobs.len()
                            };
                            let (x, z) = jobs[i];
                            assert_eq!(
                                fingerprint(&worker.generate(x, z, true)),
                                reference[i],
                                "seed {seed}, chunk ({x},{z}) on worker {lane} of {workers}"
                            );
                        }
                    });
                }
            });
        }
    }

    /// Two runs of the same rectangle place the same blocks. The load order
    /// is the canonical one: x in the outer loop, z in the inner loop.
    #[test]
    fn population_repeat_matches() {
        let mut first = Columns::open(12345);
        let mut second = Columns::open(12345);
        first.load_rectangle(0, 0, 4, 4);
        second.load_rectangle(0, 0, 4, 4);
        for cx in 0..4 {
            for cz in 0..4 {
                let a = first.chunks.get(&(cx, cz)).expect("loaded");
                let b = second.chunks.get(&(cx, cz)).expect("loaded");
                assert_eq!(a.terrain_populated, b.terrain_populated);
                for lx in 0..16 {
                    for lz in 0..16 {
                        for y in 0..256 {
                            let (left, right) = (a.block(lx, y, lz), b.block(lx, y, lz));
                            assert_eq!(
                                left.as_ref().map(|sample| (sample.id, sample.meta)),
                                right.as_ref().map(|sample| (sample.id, sample.meta)),
                                "({cx},{cz}) ({lx},{y},{lz})"
                            );
                        }
                    }
                }
            }
        }
    }
    /// The NBT fingerprint must catch content the block hash misses: a chest's
    /// inventory, tile entities, height map and light data. Mutating a chest
    /// item changes the encoded NBT but not the block/meta/biome hash, so the
    /// structural `Value` comparison is what detects the difference.
    #[test]
    fn fingerprint_catches_chest_contents() {
        let mut chunk = isolated_chunk(12345, 0, 0, true);
        let before = fingerprint(&chunk);
        // Mutate only the NBT (a chest inventory), leaving every block,
        // biome and flag untouched, so the block hash is unchanged while the
        // structural NBT comparison must detect the difference.
        let mut level = chunk.level_rest.clone();
        let mut items = Vec::new();
        items.push(fastnbt::Value::Compound(
            [("id".to_string(), fastnbt::Value::Short(1))]
                .into_iter()
                .collect(),
        ));
        let chest = fastnbt::Value::Compound(
            [
                ("id".into(), fastnbt::Value::String("Chest".into())),
                ("Items".into(), fastnbt::Value::List(items)),
            ]
            .into_iter()
            .collect(),
        );
        level.insert("TileEntities".into(), fastnbt::Value::List(vec![chest]));
        chunk.level_rest = level;
        let after = fingerprint(&chunk);
        assert_eq!(before.0, after.0, "block hash must not change");
        assert_ne!(before.1, after.1, "NBT must catch the chest contents");
    }
    /// Benchmark comparing independent per-target generation against one
    /// larger shared population window for adjacent targets. Mirrors
    /// `generate` (raw_chunk + prepare_window + populate_at) so the two
    /// strategies are measured on the same work. Runs eight seed/coordinate
    /// pairs, each with structures off and on.
    #[test]
    #[ignore]
    fn bench_shared_window_vs_independent() {
        let mut pairs = vec![
            (12345i64, 0, 0),
            (12345, -46, 59),
            (12345, -26, 49),
            (12345, 36, 16),
            (0, -24, -10),
            (-42, -58, 66),
            (1, -182, 94),
            (42, 182, -104),
        ];
        // Preserve the original +X benchmark for historical comparisons.
        // Extended mode includes both axes and both orders of each pair.
        let extended = std::env::var_os("FERRITE_D12_EXTENDED").is_some();
        let mut directions = vec![(1_i32, 0_i32)];
        if extended {
            directions.extend([(-1, 0), (0, 1), (0, -1)]);
            pairs.extend([
                (i64::MIN, -1, -1),
                (i64::MAX, 0, 0),
                (98765, 26, 38),
                (12345, -96, -65),
            ]);
        }
        let mut mismatches = Vec::new();
        for structures in [false, true] {
            let mut total_independent = std::time::Duration::ZERO;
            let mut total_shared = std::time::Duration::ZERO;
            let mut compared = 0usize;
            for &(dx, dz) in &directions {
                for &(seed, x, z) in &pairs {
                    let end = (x + dx.abs(), z + dz.abs());
                    let mut targets = [(x, z), end];
                    if dx < 0 || dz < 0 {
                        targets.reverse();
                    }
                    let start = std::time::Instant::now();
                    let cache = TerrainCache::new(seed);
                    let mut worker = cache.worker();
                    let expected = targets.map(|(tx, tz)| worker.generate(tx, tz, structures));
                    total_independent += start.elapsed();

                    let start = std::time::Instant::now();
                    let mut columns = Columns::with_options(seed, structures, true);
                    let radius = POPULATION_RADIUS + READ_RADIUS;
                    for wx in x - radius..=end.0 + radius {
                        for wz in z - radius..=end.1 + radius {
                            let raw = columns.raw_chunk(wx, wz);
                            columns.chunks.insert((wx, wz), raw);
                        }
                    }
                    if structures {
                        for (tx, tz) in targets {
                            columns.structure_starts.prepare_window(
                                seed,
                                &columns.terrain,
                                tx,
                                tz,
                                radius,
                            );
                        }
                    }
                    for wx in x - POPULATION_RADIUS..=end.0 + POPULATION_RADIUS {
                        for wz in z - POPULATION_RADIUS..=end.1 + POPULATION_RADIUS {
                            columns.populate_at(wx, wz);
                        }
                    }
                    total_shared += start.elapsed();

                    for (pos, chunk) in targets.iter().zip(&expected) {
                        if fingerprint(chunk) != fingerprint(&columns.chunks[pos]) {
                            let shared = &columns.chunks[pos];
                            let mut cells = 0;
                            for x in 0..16 {
                                for z in 0..16 {
                                    for y in 0..256 {
                                        let a = chunk.block(x, y, z).unwrap();
                                        let b = shared.block(x, y, z).unwrap();
                                        if (a.id, a.meta) != (b.id, b.meta) {
                                            cells += 1;
                                        }
                                    }
                                }
                            }
                            eprintln!("seed={seed} target={pos:?}: {cells} block differences");
                            mismatches.push((structures, seed, targets, *pos));
                        }
                        compared += 1;
                    }
                }
            }
            assert_eq!(compared, pairs.len() * directions.len() * 2);
            println!(
                "structures={structures} independent {total_independent:?}, shared {total_shared:?}, compared {compared}"
            );
        }
        assert!(
            mismatches.is_empty(),
            "(structures, seed, request order, target): {mismatches:?}"
        );
    }
}
