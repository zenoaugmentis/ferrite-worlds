//! Population of an Overworld chunk: `Chunk.populateChunk` and
//! `ChunkProviderGenerate.populate` with `mapFeatures` off.
//!
//! Load order is x in the outer loop and z in the inner loop, the same
//! rectangle `tools/Oracle1710.java` writes. A chunk is populated when the
//! four-way check in `Chunk.populateChunk` first sees its neighbours, and
//! the flag is set before lakes so a nested load cannot enter twice.
//! Structures are not placed: a piece that intersects the chunk would draw
//! from this random, and the pieces are not ported yet.

use super::biomes;
use super::decorate::decorate;
use super::dungeons::dungeon;
use super::lakes::{freeze_and_snow, lake, Columns, LAVA, WATER};
use super::ores;
use crate::world::Chunk;
use crate::world::Dimension;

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
        if self.chunks.contains_key(&(cx, cz)) {
            return;
        }
        let raw = self.terrain.provide(cx, cz);
        let chunk = Chunk::generated(Dimension::Overworld, cx, cz, &raw.blocks, &raw.meta, raw.biomes);
        self.chunks.insert((cx, cz), chunk);
        self.trigger(cx, cz);
    }

    /// `Chunk.populateChunk`. `chunkExists` does not generate. The duplicate
    /// exists-checks in the bytecode do not change the condition.
    fn trigger(&mut self, x: i32, z: i32) {
        if !self.populated(x, z) && self.exists(x + 1, z + 1) && self.exists(x, z + 1) && self.exists(x + 1, z)
        {
            self.populate_at(x, z);
        }
        if self.exists(x - 1, z) && !self.populated(x - 1, z) && self.exists(x - 1, z + 1) && self.exists(x, z + 1)
        {
            self.populate_at(x - 1, z);
        }
        if self.exists(x, z - 1) && !self.populated(x, z - 1) && self.exists(x + 1, z - 1) && self.exists(x + 1, z)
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
        self.chunks.get(&(x, z)).is_some_and(|chunk| chunk.terrain_populated)
    }

    fn populate_at(&mut self, cx: i32, cz: i32) {
        {
            let chunk = self.chunks.get_mut(&(cx, cz)).expect("chunk is loaded before populate");
            if chunk.terrain_populated {
                return;
            }
            // `Chunk.func_150809_p` sets the flag before the generator runs.
            chunk.terrain_populated = true;
        }
        assert!(
            !self.structures,
            "structure pieces are not in the population random yet"
        );
        let mut random = ores::decoration_random(self.seed, cx, cz);
        let origin_x = cx << 4;
        let origin_z = cz << 4;
        // The biome object at the origin of chunk (cx + 1, cz + 1). Only the
        // desert and desert-hills objects skip the water roll, and the roll
        // itself is skipped: `nextInt(4)` is not drawn.
        let biome = self.biome_id(origin_x + 16, origin_z + 16);
        let dry = biome == biomes::DESERT as u8 || biome == biomes::DESERT_HILLS as u8;
        if !dry && random.next_int_below(4) == 0 {
            let x = origin_x + random.next_int_below(16) + 8;
            let y = random.next_int_below(256);
            let z = origin_z + random.next_int_below(16) + 8;
            lake(self, &mut random, x, y, z, WATER);
        }
        if random.next_int_below(8) == 0 {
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
        place_ores(self, &mut random, origin_x, origin_z);
        decorate(self, &mut random, origin_x, origin_z, biome);
        freeze_and_snow(self, origin_x, origin_z);
    }
}

/// The two callbacks run one at a time and return nothing borrowed, including
/// when a vein loads a neighbour and that load populates another chunk.
fn place_ores(columns: &mut Columns, random: &mut crate::world::random::JavaRandom, origin_x: i32, origin_z: i32) {
    let world = columns as *mut Columns;
    ores::generate_ores(
        random,
        origin_x,
        origin_z,
        |x, y, z| {
            // SAFETY: `world` is the columns this call owns. `generate_ores`
            // does not hold a reference across the two callbacks.
            unsafe { (*world).block(x, y, z).0 == 1 }
        },
        |x, y, z, id| {
            // SAFETY: same pointer, and this callback does not overlap the other.
            unsafe { (*world).set(x, y, z, id, 0) }
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `tools/Oracle1710.java pop`, structures off. The file is not committed.
    /// `FERRITE_ORACLE` is the dump and `FERRITE_GEN_SEED` is its seed.
    #[test]
    #[ignore]
    fn matches_oracle_population() {
        let path = std::env::var("FERRITE_ORACLE").expect("FERRITE_ORACLE");
        let seed: i64 = std::env::var("FERRITE_GEN_SEED").expect("FERRITE_GEN_SEED").parse().unwrap();
        let data = std::fs::read(&path).unwrap();
        let mut world = Columns::open(seed);
        let mut rest = data.as_slice();
        let mut coords = Vec::new();
        while !rest.is_empty() {
            let cx = i32::from_be_bytes(rest[0..4].try_into().unwrap());
            let cz = i32::from_be_bytes(rest[4..8].try_into().unwrap());
            coords.push((cx, cz, rest[8]));
            rest = &rest[9 + 65536 * 3 + 256..];
        }
        let (min_x, max_x) = coords.iter().fold((i32::MAX, i32::MIN), |(lo, hi), c| (lo.min(c.0), hi.max(c.0)));
        let (min_z, max_z) = coords.iter().fold((i32::MAX, i32::MIN), |(lo, hi), c| (lo.min(c.1), hi.max(c.1)));
        world.load_rectangle(min_x, min_z, max_x - min_x + 1, max_z - min_z + 1);

        let mut rest = data.as_slice();
        let (mut deep, mut high) = (0, 0);
        let mut populated = 0;
        let mut biome_diffs = 0;
        let mut pairs: std::collections::BTreeMap<(u16, u16), (u32, u32)> = std::collections::BTreeMap::new();
        while !rest.is_empty() {
            let cx = i32::from_be_bytes(rest[0..4].try_into().unwrap());
            let cz = i32::from_be_bytes(rest[4..8].try_into().unwrap());
            let was_populated = rest[8] == 1;
            rest = &rest[9..];
            let ours = world.chunks.get(&(cx, cz)).expect("rectangle covers the dump");
            assert_eq!(ours.terrain_populated, was_populated, "populated flag ({cx},{cz})");
            if ours.terrain_populated {
                populated += 1;
            }
            for index in 0..65536 {
                let id = u16::from_be_bytes([rest[index * 3], rest[index * 3 + 1]]);
                let meta = rest[index * 3 + 2];
                let x = (index / (16 * 256)) as i32;
                let z = ((index / 256) % 16) as i32;
                let y = (index % 256) as i32;
                let sample = ours.block(x, y, z).unwrap();
                if sample.id != id || (id != 0 && sample.meta != meta) {
                    let slot = pairs.entry((id, sample.id)).or_insert((0, 0));
                    if y < 32 {
                        deep += 1;
                        slot.0 += 1;
                    } else {
                        high += 1;
                        slot.1 += 1;
                    }
                    if deep + high <= 12 {
                        println!("({cx},{cz}) ({x},{y},{z}) vanilla {id}/{meta} ferrite {}/{}", sample.id, sample.meta);
                    }
                }
            }
            let biomes = &rest[65536 * 3..65536 * 3 + 256];
            for lz in 0..16 {
                for lx in 0..16 {
                    let got = ours.biome(lx, lz).unwrap();
                    if biomes[(lz * 16 + lx) as usize] != got {
                        biome_diffs += 1;
                    }
                }
            }
            rest = &rest[65536 * 3 + 256..];
        }
        let mut ranked: Vec<_> = pairs.into_iter().collect();
        ranked.sort_by_key(|(_, (low, above))| std::cmp::Reverse(low + above));
        for ((vanilla, ferrite), (low, above)) in ranked.iter().take(16) {
            println!("vanilla {vanilla} ferrite {ferrite}: y<32 {low}, y>=32 {above}");
        }
        println!("seed {seed}: populated {populated}, diffs y<32 {deep}, y>=32 {high}, biome diffs {biome_diffs}");
        assert_eq!(deep + high, 0, "block diffs against the Java dump");
        assert_eq!(biome_diffs, 0, "biome diffs against the Java dump");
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
}
