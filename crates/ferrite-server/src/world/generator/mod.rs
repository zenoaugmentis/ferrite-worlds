//! Vanilla 1.7.10's Overworld generator (D12): `ChunkProviderGenerate` for
//! the default world type.
//!
//! The terrain of a chunk ([`terrain::Terrain::provide`]) depends on the seed
//! and the chunk's coordinates only, so loader threads make it in any order.

mod animals;
pub mod biomes;
pub mod caves;
pub mod decorate;
pub mod dungeons;
pub mod lakes;
pub mod layers;
pub mod noise;
#[cfg(test)]
mod oracle;
pub mod ores;
pub mod populate;
pub mod structures;
pub mod terrain;

use super::{Chunk, Dimension};

/// The Overworld generator of one world seed.
pub struct Generator {
    seed: i64,
    terrain: terrain::Terrain,
}

impl Generator {
    pub fn new(seed: i64) -> Self {
        Self {
            seed,
            terrain: terrain::Terrain::new(seed),
        }
    }

    pub fn terrain(&self) -> &terrain::Terrain {
        &self.terrain
    }

    /// `provideChunk`: a new chunk, neither populated nor lit.
    pub fn chunk(&self, x: i32, z: i32) -> Chunk {
        let raw = self.terrain.provide(x, z);
        Chunk::generated(
            Dimension::Overworld,
            x,
            z,
            &raw.blocks,
            &raw.meta,
            raw.biomes,
        )
    }

    /// A populated chunk computed in scratch storage, without changing its
    /// neighbours. D13 lights it after the world installs it.
    pub fn populated_chunk(&self, x: i32, z: i32) -> Chunk {
        populate::isolated_chunk(self.seed, x, z, false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Compares with a dump of vanilla's own generator
    /// (`tools/GenDump1710.java`):
    /// `FERRITE_GEN_DUMP=dump.bin FERRITE_GEN_SEED=123 cargo test --release
    /// -p ferrite-server --lib matches_a_vanilla_dump -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn matches_a_vanilla_dump() {
        let path = std::env::var("FERRITE_GEN_DUMP").expect("FERRITE_GEN_DUMP");
        let seed: i64 = std::env::var("FERRITE_GEN_SEED")
            .expect("FERRITE_GEN_SEED")
            .parse()
            .unwrap();
        let data = std::fs::read(path).unwrap();
        let terrain = terrain::Terrain::new(seed);
        let record = 1 + 8 + 256 + 131_072 + 65_536;
        assert!(!data.is_empty(), "vanilla dump contains no chunks");
        assert_eq!(data.len() % record, 0, "truncated vanilla dump");
        let (mut chunks, mut bad_chunks) = (0, 0);
        for chunk in data.chunks(record) {
            let cx = i32::from_be_bytes(chunk[1..5].try_into().unwrap());
            let cz = i32::from_be_bytes(chunk[5..9].try_into().unwrap());
            let raw = terrain.provide(cx, cz);
            chunks += 1;
            let mut problems = Vec::new();
            let biome_diff = (0..256).filter(|&i| raw.biomes[i] != chunk[9 + i]).count();
            if biome_diff > 0 {
                problems.push(format!("{biome_diff} biomes"));
            }
            let (mut block_diff, mut meta_diff, mut first) = (0, 0, None);
            for y in 0..256 {
                for z in 0..16 {
                    for x in 0..16 {
                        let n = (y * 256 + z * 16 + x) as usize;
                        let id = u16::from_be_bytes([chunk[265 + 2 * n], chunk[266 + 2 * n]]);
                        let meta = chunk[265 + 131_072 + n];
                        let index = (x * 16 + z) * 256 + y;
                        if raw.blocks[index] != id {
                            block_diff += 1;
                            first.get_or_insert((x, y, z, id, raw.blocks[index]));
                        } else if id != 0 && raw.meta[index] != meta {
                            meta_diff += 1;
                        }
                    }
                }
            }
            if block_diff > 0 {
                problems.push(format!(
                    "{block_diff} blocks (first (x, y, z, vanilla, ferrite) {first:?})"
                ));
            }
            if meta_diff > 0 {
                problems.push(format!("{meta_diff} metadata"));
            }
            if !problems.is_empty() {
                bad_chunks += 1;
                if bad_chunks <= 10 {
                    println!("chunk ({cx}, {cz}): {}", problems.join(", "));
                }
            }
        }
        println!("seed {seed}: {chunks} chunks, {bad_chunks} differ");
        assert_eq!(bad_chunks, 0);
    }

    /// `tools/Oracle1710.java` raw mode. The file is not committed; point
    /// `FERRITE_ORACLE` at it and pass the same seed in `FERRITE_GEN_SEED`.
    #[test]
    #[ignore]
    fn matches_oracle_raw() {
        let path = std::env::var("FERRITE_ORACLE").expect("FERRITE_ORACLE");
        let seed: i64 = std::env::var("FERRITE_GEN_SEED")
            .expect("FERRITE_GEN_SEED")
            .parse()
            .unwrap();
        let data = std::fs::read(path).unwrap();
        let dump = oracle::parse(&data, seed).unwrap();
        assert_eq!(dump.mode, oracle::Mode::Raw);
        let terrain = terrain::Terrain::new(seed);
        let mut bad_chunks = 0;
        for record in &dump.records {
            let raw = terrain.provide(record.cx, record.cz);
            let chunk = Chunk::generated(
                Dimension::Overworld,
                record.cx,
                record.cz,
                &raw.blocks,
                &raw.meta,
                raw.biomes,
            );
            record.assert_heights(&chunk);
            let mut problems = Vec::new();
            let (mut block_diff, mut meta_diff, mut first) = (0, 0, None);
            for index in 0..oracle::CELLS {
                let id = record.id(index);
                let meta = record.meta(index);
                if raw.blocks[index] != id {
                    block_diff += 1;
                    if first.is_none() {
                        let x = index / (16 * 256);
                        let z = (index / 256) % 16;
                        let y = index % 256;
                        first = Some((x, y, z, id, raw.blocks[index]));
                    }
                } else if raw.meta[index] != meta {
                    meta_diff += 1;
                }
            }
            let biome_diff = (0..256)
                .filter(|&i| raw.biomes[i] != record.biomes[i])
                .count();
            if biome_diff > 0 {
                problems.push(format!("{biome_diff} biomes"));
            }
            if block_diff > 0 {
                problems.push(format!(
                    "{block_diff} blocks (first (x, y, z, vanilla, ferrite) {first:?})"
                ));
            }
            if meta_diff > 0 {
                problems.push(format!("{meta_diff} metadata"));
            }
            if !problems.is_empty() {
                bad_chunks += 1;
                if bad_chunks <= 8 {
                    println!(
                        "chunk ({},{}): {}",
                        record.cx,
                        record.cz,
                        problems.join(", ")
                    );
                }
            }
        }
        println!(
            "seed {}: {} chunks, {bad_chunks} differ",
            dump.seed,
            dump.records.len()
        );
        assert_eq!(bad_chunks, 0);
    }

    #[test]
    fn a_generated_chunk_is_unlit_and_will_be_relit() {
        let chunk = Generator::new(1).chunk(0, 0);
        assert!(!chunk.ready_for_client());
        assert!(!chunk.terrain_populated);
        assert_eq!(chunk.light.relight_checks, 0);
        assert_eq!(chunk.block(0, 0, 0).unwrap().id, 7);
    }
}
