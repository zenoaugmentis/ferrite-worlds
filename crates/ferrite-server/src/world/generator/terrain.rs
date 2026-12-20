//! `ChunkProviderGenerate.provideChunk`: the terrain of one chunk before it is
//! populated (noise, the biomes' surface, caves and ravines). It depends on
//! the seed and the coordinates only, so any thread may make any chunk.

use super::biomes::{self, Biome, Kind};
use super::caves;
use super::layers::BiomeLayers;
use super::noise::{OctaveNoise, PerlinNoise};
use crate::world::random::JavaRandom;

pub const STONE: u16 = 1;
pub const GRASS: u16 = 2;
pub const DIRT: u16 = 3;
pub const BEDROCK: u16 = 7;
pub const FLOWING_WATER: u16 = 8;
pub const WATER: u16 = 9;
pub const FLOWING_LAVA: u16 = 10;
pub const LAVA: u16 = 11;
pub const SAND: u16 = 12;
pub const GRAVEL: u16 = 13;
pub const SANDSTONE: u16 = 24;
pub const ICE: u16 = 79;
pub const WATERLILY: u16 = 111;
pub const STAINED_HARDENED_CLAY: u16 = 159;
pub const HARDENED_CLAY: u16 = 172;

/// Blocks and metadata in `provideChunk`'s layout: `(x * 16 + z) * 256 + y`.
pub struct RawChunk {
    pub blocks: Vec<u16>,
    pub meta: Vec<u8>,
    /// Biome IDs, `z * 16 + x`, as the chunk stores them.
    pub biomes: [u8; 256],
}

/// The terrain generator of one world seed (`ChunkProviderGenerate`).
pub struct Terrain {
    seed: i64,
    layers: BiomeLayers,
    low: OctaveNoise,
    high: OctaveNoise,
    selector: OctaveNoise,
    surface: PerlinNoise,
    depth: OctaveNoise,
    parabolic: [f32; 25],
    mesa: Mesa,
}

impl Terrain {
    pub fn new(seed: i64) -> Self {
        let mut random = JavaRandom::new(seed);
        let low = OctaveNoise::new(&mut random, 16);
        let high = OctaveNoise::new(&mut random, 16);
        let selector = OctaveNoise::new(&mut random, 8);
        let surface = PerlinNoise::new(&mut random, 4);
        // noiseGen5 is made (and draws) but never used.
        let _noise5 = OctaveNoise::new(&mut random, 10);
        let depth = OctaveNoise::new(&mut random, 16);
        let mut parabolic = [0.0; 25];
        for dx in -2i32..=2 {
            for dz in -2i32..=2 {
                let weight = 10.0 / ((dx * dx + dz * dz) as f32 + 0.2).sqrt();
                parabolic[(dx + 2 + (dz + 2) * 5) as usize] = weight;
            }
        }
        Self {
            seed,
            layers: BiomeLayers::new(seed),
            low,
            high,
            selector,
            surface,
            depth,
            parabolic,
            mesa: Mesa::new(seed),
        }
    }

    pub fn seed(&self) -> i64 {
        self.seed
    }

    pub fn layers(&self) -> &BiomeLayers {
        &self.layers
    }

    /// `provideChunk` without structures (they place no blocks here).
    pub fn provide(&self, cx: i32, cz: i32) -> RawChunk {
        let mut random = JavaRandom::new(0);
        random.set_seed(
            i64::from(cx).wrapping_mul(341_873_128_712)
                + i64::from(cz).wrapping_mul(132_897_987_541),
        );
        let mut blocks = vec![0u16; 65536];
        let mut meta = vec![0u8; 65536];
        self.shape(cx, cz, &mut blocks);
        let biome_ids = self.layers.blocks(cx * 16, cz * 16, 16, 16);
        let tops = self.surface_blocks(cx, cz, &mut random, &mut blocks, &mut meta, &biome_ids);
        let top_at = |x: i32, z: i32| {
            // The biome at a column of this chunk, with the top block the
            // biome object had after replaceBlocksForBiome.
            let biome = biomes::get(biome_ids[((z & 15) * 16 + (x & 15)) as usize]);
            tops.top_of(biome)
        };
        caves::caves(self.seed, cx, cz, &mut blocks, &top_at);
        caves::ravines(self.seed, cx, cz, &mut blocks, &top_at);
        let mut biome_array = [0u8; 256];
        for (index, &id) in biome_ids.iter().enumerate() {
            // The chunk stores the biome object's biomeID: 161 is 160's object.
            biome_array[index] = biomes::get(id).object;
        }
        RawChunk {
            blocks,
            meta,
            biomes: biome_array,
        }
    }

    /// `func_147424_a`: stone, water and air from the noise field.
    fn shape(&self, cx: i32, cz: i32, blocks: &mut [u16]) {
        let sea = 63;
        let generation = self.layers.generation(cx * 4 - 2, cz * 4 - 2, 10, 10);
        let field = self.field(cx * 4, 0, cz * 4, &generation);
        for x in 0..4 {
            let x0 = x * 5;
            let x1 = (x + 1) * 5;
            for z in 0..4 {
                let c00 = (x0 + z) * 33;
                let c01 = (x0 + z + 1) * 33;
                let c10 = (x1 + z) * 33;
                let c11 = (x1 + z + 1) * 33;
                for y in 0..32 {
                    let step_y = 0.125;
                    let mut v00 = field[c00 + y];
                    let mut v01 = field[c01 + y];
                    let mut v10 = field[c10 + y];
                    let mut v11 = field[c11 + y];
                    let d00 = (field[c00 + y + 1] - v00) * step_y;
                    let d01 = (field[c01 + y + 1] - v01) * step_y;
                    let d10 = (field[c10 + y + 1] - v10) * step_y;
                    let d11 = (field[c11 + y + 1] - v11) * step_y;
                    for dy in 0..8 {
                        let step_x = 0.25;
                        let mut a = v00;
                        let mut b = v01;
                        let da = (v10 - v00) * step_x;
                        let db = (v11 - v01) * step_x;
                        for dx in 0..4 {
                            let mut index =
                                ((dx + x * 4) << 12 | (z * 4) << 8 | (y * 8 + dy)) as isize;
                            index -= 256;
                            let step_z = 0.25;
                            let dd = (b - a) * step_z;
                            let mut density = a - dd;
                            for _ in 0..4 {
                                index += 256;
                                density += dd;
                                blocks[index as usize] = if density > 0.0 {
                                    STONE
                                } else if y * 8 + dy < sea {
                                    WATER
                                } else {
                                    0
                                };
                            }
                            a += da;
                            b += db;
                        }
                        v00 += d00;
                        v01 += d01;
                        v10 += d10;
                        v11 += d11;
                    }
                }
            }
        }
    }

    /// `func_147423_a`: the 5×33×5 density field.
    fn field(&self, x: i32, y: i32, z: i32, generation: &[i32]) -> Vec<f64> {
        let mut depth = Vec::new();
        let mut selector = Vec::new();
        let mut low = Vec::new();
        let mut high = Vec::new();
        self.depth
            .generate_2d(&mut depth, (x, z), (5, 5), (200.0, 200.0));
        self.selector.generate(
            &mut selector,
            (x, y, z),
            (5, 33, 5),
            (
                8.555_150_000_000_001,
                4.277_575_000_000_001,
                8.555_150_000_000_001,
            ),
        );
        self.low
            .generate(&mut low, (x, y, z), (5, 33, 5), (684.412, 684.412, 684.412));
        self.high.generate(
            &mut high,
            (x, y, z),
            (5, 33, 5),
            (684.412, 684.412, 684.412),
        );
        let mut field = vec![0.0; 825];
        let mut index = 0;
        let mut depth_index = 0;
        for i in 0..5 {
            for k in 0..5 {
                let mut variation = 0.0f32;
                let mut root = 0.0f32;
                let mut total = 0.0f32;
                let centre = biomes::get(generation[i + 2 + (k + 2) * 10]);
                for dx in -2i32..=2 {
                    for dz in -2i32..=2 {
                        let biome = biomes::get(
                            generation[(i as i32 + dx + 2 + (k as i32 + dz + 2) * 10) as usize],
                        );
                        let min = biome.min_height;
                        let max = biome.max_height;
                        let mut weight =
                            self.parabolic[(dx + 2 + (dz + 2) * 5) as usize] / (min + 2.0);
                        if biome.min_height > centre.min_height {
                            weight /= 2.0;
                        }
                        variation += max * weight;
                        root += min * weight;
                        total += weight;
                    }
                }
                variation /= total;
                root /= total;
                variation = variation * 0.9 + 0.1;
                root = (root * 4.0 - 1.0) / 8.0;
                let mut noise = depth[depth_index] / 8000.0;
                if noise < 0.0 {
                    noise = -noise * 0.3;
                }
                noise = noise * 3.0 - 2.0;
                if noise < 0.0 {
                    noise /= 2.0;
                    if noise < -1.0 {
                        noise = -1.0;
                    }
                    noise /= 1.4;
                    noise /= 2.0;
                } else {
                    if noise > 1.0 {
                        noise = 1.0;
                    }
                    noise /= 8.0;
                }
                depth_index += 1;
                let mut base = f64::from(root);
                let scale = f64::from(variation);
                base += noise * 0.2;
                base = base * 8.5 / 8.0;
                let centre_y = 8.5 + base * 4.0;
                for cell in 0..33 {
                    let mut falloff = (f64::from(cell) - centre_y) * 12.0 * 128.0 / 256.0 / scale;
                    if falloff < 0.0 {
                        falloff *= 4.0;
                    }
                    let a = low[index] / 512.0;
                    let b = high[index] / 512.0;
                    let t = (selector[index] / 10.0 + 1.0) / 2.0;
                    let mut value = denormalize_clamp(a, b, t) - falloff;
                    if cell > 29 {
                        let top = f64::from((cell - 29) as f32 / 3.0);
                        value = value * (1.0 - top) + -10.0 * top;
                    }
                    field[index] = value;
                    index += 1;
                }
            }
        }
        field
    }

    /// `replaceBlocksForBiome`: each biome's `genTerrainBlocks`, with
    /// vanilla's swapped x and z (the biome and noise of column (a, b) go to
    /// the column (b, a), whose blocks the biome writes).
    fn surface_blocks(
        &self,
        cx: i32,
        cz: i32,
        random: &mut JavaRandom,
        blocks: &mut [u16],
        meta: &mut [u8],
        biome_ids: &[i32],
    ) -> Tops {
        let mut stone_noise = Vec::new();
        self.surface.grid(
            &mut stone_noise,
            (f64::from(cx * 16), f64::from(cz * 16)),
            (16, 16),
            (0.0625, 0.0625),
            1.0,
        );
        let mut tops = Tops::default();
        for a in 0..16 {
            for b in 0..16 {
                let biome = biomes::get(biome_ids[b + a * 16]);
                let noise = stone_noise[b + a * 16];
                let x = cx * 16 + a as i32;
                let z = cz * 16 + b as i32;
                self.gen_terrain(biome, random, blocks, meta, x, z, noise, &mut tops);
            }
        }
        tops
    }

    /// `BiomeGenBase.genTerrainBlocks` and its overrides.
    #[allow(clippy::too_many_arguments)]
    fn gen_terrain(
        &self,
        biome: &Biome,
        random: &mut JavaRandom,
        blocks: &mut [u16],
        meta: &mut [u8],
        x: i32,
        z: i32,
        noise: f64,
        tops: &mut Tops,
    ) {
        let column = Column { x, z, noise };
        match biome.kind {
            Kind::Mutated | Kind::ForestBirchM | Kind::ForestM => {
                let base = biomes::get(i32::from(biome.base.expect("mutated biome has a base")));
                self.gen_terrain(base, random, blocks, meta, x, z, noise, tops);
            }
            Kind::Hills => {
                let mode = biome.variant;
                let (top, filler) = if (noise < -1.0 || noise > 2.0) && mode == 2 {
                    (GRAVEL, GRAVEL)
                } else if noise > 1.0 && mode != 1 {
                    (STONE, STONE)
                } else {
                    (GRASS, DIRT)
                };
                tops.set(biome, top);
                column.biome_terrain(biome, random, blocks, meta, (top, 0, filler));
            }
            Kind::Taiga if biome.variant == 1 || biome.variant == 2 => {
                let (top, top_meta) = if noise > 1.75 {
                    (DIRT, 1)
                } else if noise > -0.95 {
                    (DIRT, 2)
                } else {
                    (GRASS, 0)
                };
                tops.set(biome, top);
                column.biome_terrain(biome, random, blocks, meta, (top, top_meta, DIRT));
            }
            Kind::SavannaM => {
                let (top, top_meta, filler) = if noise > 1.75 {
                    (STONE, 0, STONE)
                } else if noise > -0.5 {
                    (DIRT, 1, DIRT)
                } else {
                    (GRASS, 0, DIRT)
                };
                tops.set(biome, top);
                column.biome_terrain(biome, random, blocks, meta, (top, top_meta, filler));
            }
            Kind::Swamp => {
                // BiomeGenSwamp looks for the top block with
                // `block == null || material != air`: an empty cell passes,
                // so the loop stops at y 255 and no water or lily is ever
                // placed here (the noise has no side effect).
                column.biome_terrain(
                    biome,
                    random,
                    blocks,
                    meta,
                    (biome.top, biome.top_meta, biome.filler),
                );
            }
            Kind::Mesa => self.mesa.terrain(biome, &column, random, blocks, meta),
            _ => column.biome_terrain(
                biome,
                random,
                blocks,
                meta,
                (biome.top, biome.top_meta, biome.filler),
            ),
        }
    }
}

/// `MathHelper.denormalizeClamp`.
fn denormalize_clamp(a: f64, b: f64, t: f64) -> f64 {
    if t < 0.0 {
        a
    } else if t > 1.0 {
        b
    } else {
        a + (b - a) * t
    }
}

/// The top block each biome object holds after `replaceBlocksForBiome`:
/// hills, mega taigas and mutated savannas set theirs per column, and caves
/// read it (`getBiomeGenForCoords(...).topBlock`).
#[derive(Default)]
struct Tops {
    last: Vec<(u8, u16)>,
}

impl Tops {
    fn set(&mut self, biome: &Biome, top: u16) {
        match self
            .last
            .iter_mut()
            .find(|(object, _)| *object == biome.object)
        {
            Some(slot) => slot.1 = top,
            None => self.last.push((biome.object, top)),
        }
    }

    fn top_of(&self, biome: &Biome) -> u16 {
        self.last
            .iter()
            .find(|(object, _)| *object == biome.object)
            .map_or(biome.top, |&(_, top)| top)
    }
}

/// One `genTerrainBlocks` call: the coordinates vanilla passes (swapped)
/// and the surface noise.
struct Column {
    x: i32,
    z: i32,
    noise: f64,
}

impl Column {
    /// The array index of the column this call writes (vanilla indexes
    /// `(z * 16 + x) * 256 + y` with its swapped x and z).
    fn base(&self) -> usize {
        ((self.z & 15) * 16 + (self.x & 15)) as usize * 256
    }

    /// `BiomeGenBase.genBiomeTerrain`.
    fn biome_terrain(
        &self,
        biome: &Biome,
        random: &mut JavaRandom,
        blocks: &mut [u16],
        meta: &mut [u8],
        (biome_top, biome_top_meta, biome_filler): (u16, u8, u16),
    ) {
        let sea = 63;
        let mut top = biome_top;
        let mut top_meta = biome_top_meta;
        let mut filler = biome_filler;
        let mut run = -1;
        let depth = (self.noise / 3.0 + 3.0 + random.next_double() * 0.25) as i32;
        let base = self.base();
        for y in (0..256).rev() {
            let index = base + y as usize;
            if y <= random.next_int_below(5) {
                blocks[index] = BEDROCK;
                continue;
            }
            let block = blocks[index];
            if block == 0 {
                run = -1;
            } else if block == STONE {
                if run == -1 {
                    if depth <= 0 {
                        top = 0;
                        top_meta = 0;
                        filler = STONE;
                    } else if (59..=64).contains(&y) {
                        top = biome_top;
                        top_meta = biome_top_meta;
                        filler = biome_filler;
                    }
                    if y < sea && top == 0 {
                        // getFloatTemperature below y 64 is the biome's own.
                        if biome.temperature < 0.15 {
                            top = ICE;
                        } else {
                            top = WATER;
                        }
                        top_meta = 0;
                    }
                    run = depth;
                    if y >= sea - 1 {
                        blocks[index] = top;
                        meta[index] = top_meta;
                    } else if y < 56 - depth {
                        top = 0;
                        filler = STONE;
                        blocks[index] = GRAVEL;
                    } else {
                        blocks[index] = filler;
                    }
                } else if run > 0 {
                    run -= 1;
                    blocks[index] = filler;
                    if run == 0 && filler == SAND {
                        run = random.next_int_below(4) + (y - 63).max(0);
                        filler = SANDSTONE;
                    }
                }
            }
        }
    }
}

/// `BiomeGenMesa`'s state: its clay bands and noises come from the seed.
struct Mesa {
    bands: [u8; 64],
    band_noise: PerlinNoise,
    pillar_noise: PerlinNoise,
    pillar_roof: PerlinNoise,
}

impl Mesa {
    /// `func_150619_a` and the two noises of `genTerrainBlocks`.
    fn new(seed: i64) -> Self {
        let mut bands = [16u8; 64];
        let mut random = JavaRandom::new(seed);
        let band_noise = PerlinNoise::new(&mut random, 1);
        let mut i = 0;
        while i < 64 {
            i += random.next_int_below(5) + 1;
            if i < 64 {
                bands[i as usize] = 1;
            }
            i += 1;
        }
        for (color, width, extra) in [(4, 3, 1), (12, 3, 2), (14, 3, 1)] {
            let count = random.next_int_below(4) + 2;
            for _ in 0..count {
                let length = random.next_int_below(width) + extra;
                let start = random.next_int_below(64);
                let mut k = 0;
                while start + k < 64 && k < length {
                    bands[(start + k) as usize] = color;
                    k += 1;
                }
            }
        }
        let lines = random.next_int_below(3) + 3;
        let mut start = 0;
        for _ in 0..lines {
            let length = 1;
            start += random.next_int_below(16) + 4;
            let mut k = 0;
            while start + k < 64 && k < length {
                bands[(start + k) as usize] = 0;
                if start + k > 1 && random.next_boolean() {
                    bands[(start + k - 1) as usize] = 8;
                }
                if start + k < 63 && random.next_boolean() {
                    bands[(start + k + 1) as usize] = 8;
                }
                k += 1;
            }
        }
        // genTerrainBlocks seeds these from field_150622_aD before it first
        // sets it to the world's seed: always 0 in a server's only world.
        let mut pillars = JavaRandom::new(0);
        let pillar_noise = PerlinNoise::new(&mut pillars, 4);
        let pillar_roof = PerlinNoise::new(&mut pillars, 1);
        Self {
            bands,
            band_noise,
            pillar_noise,
            pillar_roof,
        }
    }

    /// `func_150618_d` (vanilla passes x twice to the noise).
    fn band(&self, x: i32, y: i32) -> u8 {
        let offset = java_round(
            self.band_noise
                .value(f64::from(x) / 512.0, f64::from(x) / 512.0)
                * 2.0,
        ) as i32;
        self.bands[(y + offset + 64).rem_euclid(64) as usize]
    }

    /// `BiomeGenMesa.genTerrainBlocks`.
    fn terrain(
        &self,
        biome: &Biome,
        column: &Column,
        random: &mut JavaRandom,
        blocks: &mut [u16],
        meta: &mut [u8],
    ) {
        let (x, z, noise) = (column.x, column.z, column.noise);
        let bryce = biome.variant & 2 != 0;
        let forest = biome.variant & 1 != 0;
        let mut pillar = 0.0;
        if bryce {
            let px = (x & -16) + (z & 15);
            let pz = (z & -16) + (x & 15);
            let height = noise.abs().min(
                self.pillar_noise
                    .value(f64::from(px) * 0.25, f64::from(pz) * 0.25),
            );
            if height > 0.0 {
                let roof = self
                    .pillar_roof
                    .value(f64::from(px) * 0.001_953_125, f64::from(pz) * 0.001_953_125)
                    .abs();
                pillar = height * height * 2.5;
                let limit = (roof * 50.0).ceil() + 14.0;
                if pillar > limit {
                    pillar = limit;
                }
                pillar += 64.0;
            }
        }
        let mut filler = biome.filler;
        let depth = (noise / 3.0 + 3.0 + random.next_double() * 0.25) as i32;
        let cos_positive = (noise / 3.0 * std::f64::consts::PI).cos() > 0.0;
        let mut run = -1;
        let mut sand_on_top = false;
        let base = column.base();
        for y in (0..256).rev() {
            let index = base + y as usize;
            if blocks[index] == 0 && y < pillar as i32 {
                blocks[index] = STONE;
            }
            if y <= random.next_int_below(5) {
                blocks[index] = BEDROCK;
                continue;
            }
            let block = blocks[index];
            if block == 0 {
                run = -1;
            } else if block == STONE {
                if run == -1 {
                    sand_on_top = false;
                    // Vanilla also picks a top block here and never places it.
                    if depth <= 0 {
                        filler = STONE;
                    } else if (59..=64).contains(&y) {
                        filler = biome.filler;
                    }
                    run = depth + (y - 63).max(0);
                    if y >= 62 {
                        if forest && y > 86 + depth * 2 {
                            if cos_positive {
                                blocks[index] = DIRT;
                                meta[index] = 1;
                            } else {
                                blocks[index] = GRASS;
                            }
                        } else if y > 66 + depth {
                            let color = if !(64..=127).contains(&y) {
                                1
                            } else if !cos_positive {
                                self.band(x, y)
                            } else {
                                16
                            };
                            if color < 16 {
                                blocks[index] = STAINED_HARDENED_CLAY;
                                meta[index] = color;
                            } else {
                                blocks[index] = HARDENED_CLAY;
                            }
                        } else {
                            blocks[index] = biome.top;
                            meta[index] = biome.top_meta;
                            sand_on_top = true;
                        }
                    } else {
                        blocks[index] = filler;
                        if filler == STAINED_HARDENED_CLAY {
                            meta[index] = 1;
                        }
                    }
                } else if run > 0 {
                    run -= 1;
                    if sand_on_top {
                        blocks[index] = STAINED_HARDENED_CLAY;
                        meta[index] = 1;
                    } else {
                        let color = self.band(x, y);
                        if color < 16 {
                            blocks[index] = STAINED_HARDENED_CLAY;
                            meta[index] = color;
                        } else {
                            blocks[index] = HARDENED_CLAY;
                        }
                    }
                }
            }
        }
    }
}

/// Java 8's `Math.round(double)`.
fn java_round(value: f64) -> i64 {
    if value == 0.499_999_999_999_999_94 {
        0
    } else {
        (value + 0.5).floor() as i64
    }
}
