//! Vanilla 1.7.10's biome layers (`GenLayer` and its subclasses), built as
//! `GenLayer.initializeAllBiomeGenerators` builds them for the default world
//! type.
//!
//! Layers are kept in an arena: vanilla shares some layers between chains,
//! and the seeds come from `initWorldGenSeed` walking parents only. Two zoom
//! layers over the river seeds (`GenLayerHills`' second input) are never
//! reached that way and keep a world seed of 0, as in vanilla.

use super::biomes::{self, Temperature};

const MULTIPLIER: i64 = 6_364_136_223_846_793_005;
const INCREMENT: i64 = 1_442_695_040_888_963_407;

fn step(seed: i64, add: i64) -> i64 {
    seed.wrapping_mul(seed.wrapping_mul(MULTIPLIER).wrapping_add(INCREMENT))
        .wrapping_add(add)
}

#[derive(Clone, Copy, Debug)]
enum Kind {
    Island,
    FuzzyZoom,
    Zoom,
    AddIsland,
    RemoveTooMuchOcean,
    AddSnow,
    EdgeCoolWarm,
    EdgeHeatIce,
    EdgeSpecial,
    AddMushroomIsland,
    DeepOcean,
    RiverInit,
    Biome,
    BiomeEdge,
    /// Its second input: the river seeds.
    Hills(usize),
    River,
    Smooth,
    RareBiome,
    Shore,
    /// Its second input: the rivers.
    RiverMix(usize),
    VoronoiZoom,
}

#[derive(Clone, Debug)]
struct Layer {
    kind: Kind,
    base_seed: i64,
    world_seed: i64,
    parent: Option<usize>,
}

/// The per-call state of one layer: `chunkSeed` and the world seed.
struct Draw {
    chunk_seed: i64,
    world_seed: i64,
}

impl Draw {
    /// `initChunkSeed`.
    fn at(world_seed: i64, x: i64, z: i64) -> Self {
        let mut seed = world_seed;
        seed = step(seed, x);
        seed = step(seed, z);
        seed = step(seed, x);
        seed = step(seed, z);
        Self {
            chunk_seed: seed,
            world_seed,
        }
    }

    /// `GenLayer.nextInt`.
    fn next(&mut self, bound: i32) -> i32 {
        let mut value = ((self.chunk_seed >> 24) % i64::from(bound)) as i32;
        if value < 0 {
            value += bound;
        }
        self.chunk_seed = step(self.chunk_seed, self.world_seed);
        value
    }

    fn select(&mut self, values: &[i32]) -> i32 {
        values[self.next(values.len() as i32) as usize]
    }

    /// `selectModeOrRandom`.
    fn mode_or_random(&mut self, a: i32, b: i32, c: i32, d: i32) -> i32 {
        if b == c && c == d {
            b
        } else if a == b && a == c {
            a
        } else if a == b && a == d {
            a
        } else if a == c && a == d {
            a
        } else if a == b && c != d {
            a
        } else if a == c && b != d {
            a
        } else if a == d && b != c {
            a
        } else if b == c && a != d {
            b
        } else if b == d && a != c {
            b
        } else if c == d && a != b {
            c
        } else {
            self.select(&[a, b, c, d])
        }
    }
}

/// `biomesEqualOrMesaPlateau`.
fn equal_or_mesa_plateau(a: i32, b: i32) -> bool {
    if a == b {
        return true;
    }
    if a == biomes::MESA_PLATEAU_F || a == biomes::MESA_PLATEAU {
        return b == biomes::MESA_PLATEAU_F || b == biomes::MESA_PLATEAU;
    }
    biomes::same_class(a, b)
}

fn oceanic(id: i32) -> bool {
    id == biomes::OCEAN || id == biomes::DEEP_OCEAN || id == biomes::FROZEN_OCEAN
}

/// The biome layers of one world seed.
#[derive(Clone, Debug)]
pub struct BiomeLayers {
    layers: Vec<Layer>,
    /// `genBiomes`: one value per 4×4 blocks.
    generation: usize,
    /// `biomeIndexLayer`: one value per block.
    index: usize,
}

impl BiomeLayers {
    /// `GenLayer.initializeAllBiomeGenerators(seed, WorldType.DEFAULT)`.
    pub fn new(seed: i64) -> Self {
        let mut arena = Arena::default();
        let island = arena.add(Kind::Island, 1, None);
        let mut l = arena.add(Kind::FuzzyZoom, 2000, Some(island));
        l = arena.add(Kind::AddIsland, 1, Some(l));
        l = arena.add(Kind::Zoom, 2001, Some(l));
        l = arena.add(Kind::AddIsland, 2, Some(l));
        l = arena.add(Kind::AddIsland, 50, Some(l));
        l = arena.add(Kind::AddIsland, 70, Some(l));
        l = arena.add(Kind::RemoveTooMuchOcean, 2, Some(l));
        l = arena.add(Kind::AddSnow, 2, Some(l));
        l = arena.add(Kind::AddIsland, 3, Some(l));
        l = arena.add(Kind::EdgeCoolWarm, 2, Some(l));
        l = arena.add(Kind::EdgeHeatIce, 2, Some(l));
        l = arena.add(Kind::EdgeSpecial, 3, Some(l));
        l = arena.add(Kind::Zoom, 2002, Some(l));
        l = arena.add(Kind::Zoom, 2003, Some(l));
        l = arena.add(Kind::AddIsland, 4, Some(l));
        l = arena.add(Kind::AddMushroomIsland, 5, Some(l));
        l = arena.add(Kind::DeepOcean, 4, Some(l));
        let base = arena.magnify(1000, l, 0);
        let size = 4;
        let river_seeds_base = arena.magnify(1000, base, 0);
        let river_init = arena.add(Kind::RiverInit, 100, Some(river_seeds_base));
        let mut biome = arena.add(Kind::Biome, 200, Some(base));
        biome = arena.magnify(1000, biome, 2);
        biome = arena.add(Kind::BiomeEdge, 1000, Some(biome));
        let hill_seeds = arena.magnify(1000, river_init, 2);
        biome = arena.add(Kind::Hills(hill_seeds), 1000, Some(biome));
        let mut rivers = arena.magnify(1000, river_init, 2);
        rivers = arena.magnify(1000, rivers, size);
        rivers = arena.add(Kind::River, 1, Some(rivers));
        rivers = arena.add(Kind::Smooth, 1000, Some(rivers));
        biome = arena.add(Kind::RareBiome, 1001, Some(biome));
        for zoom in 0..size {
            biome = arena.add(Kind::Zoom, 1000 + zoom, Some(biome));
            if zoom == 0 {
                biome = arena.add(Kind::AddIsland, 3, Some(biome));
            }
            if zoom == 1 {
                biome = arena.add(Kind::Shore, 1000, Some(biome));
            }
        }
        biome = arena.add(Kind::Smooth, 1000, Some(biome));
        let mixed = arena.add(Kind::RiverMix(rivers), 100, Some(biome));
        // RiverMix has no parent of its own: the biomes are its first input.
        let voronoi = arena.add(Kind::VoronoiZoom, 10, Some(mixed));
        arena.init(mixed, seed);
        arena.init(voronoi, seed);
        Self {
            layers: arena.layers,
            generation: mixed,
            index: voronoi,
        }
    }

    /// `WorldChunkManager.getBiomesForGeneration`: one ID per 4×4 blocks.
    pub fn generation(&self, x: i32, z: i32, width: i32, depth: i32) -> Vec<i32> {
        self.ints(self.generation, x, z, width, depth)
    }

    /// `WorldChunkManager.getBiomeGenAt` (and `loadBlockGeneratorData`): one
    /// ID per block.
    pub fn blocks(&self, x: i32, z: i32, width: i32, depth: i32) -> Vec<i32> {
        self.ints(self.index, x, z, width, depth)
    }

    fn parent(&self, layer: usize) -> usize {
        self.layers[layer].parent.expect("layer without parent")
    }

    #[allow(clippy::too_many_lines)]
    fn ints(&self, layer: usize, x: i32, z: i32, w: i32, h: i32) -> Vec<i32> {
        let me = &self.layers[layer];
        let ws = me.world_seed;
        let (wu, hu) = (w as usize, h as usize);
        let draw =
            |i: usize, j: usize| Draw::at(ws, i64::from(x + i as i32), i64::from(z + j as i32));
        let mut out = vec![0; wu * hu];
        match me.kind {
            Kind::Island => {
                for j in 0..hu {
                    for i in 0..wu {
                        out[i + j * wu] = i32::from(draw(i, j).next(10) == 0);
                    }
                }
                if x > -w && x <= 0 && z > -h && z <= 0 {
                    out[(-x + -z * w) as usize] = 1;
                }
            }
            Kind::Zoom | Kind::FuzzyZoom => {
                let fuzzy = matches!(me.kind, Kind::FuzzyZoom);
                let (px, pz) = (x >> 1, z >> 1);
                let (pw, ph) = ((w >> 1) + 2, (h >> 1) + 2);
                let parent = self.ints(self.parent(layer), px, pz, pw, ph);
                let (pwu, phu) = (pw as usize, ph as usize);
                let zw = (pw - 1 << 1) as usize;
                let zh = (ph - 1 << 1) as usize;
                let mut zoomed = vec![0; zw * zh];
                for j in 0..phu - 1 {
                    let mut index = (j << 1) * zw;
                    let mut a = parent[(j) * pwu];
                    let mut b = parent[(j + 1) * pwu];
                    for i in 0..pwu - 1 {
                        let mut d = Draw::at(
                            ws,
                            i64::from(i as i32 + px << 1),
                            i64::from(j as i32 + pz << 1),
                        );
                        let c = parent[i + 1 + j * pwu];
                        let e = parent[i + 1 + (j + 1) * pwu];
                        zoomed[index] = a;
                        zoomed[index + zw] = d.select(&[a, b]);
                        index += 1;
                        zoomed[index] = d.select(&[a, c]);
                        zoomed[index + zw] = if fuzzy {
                            d.select(&[a, c, b, e])
                        } else {
                            d.mode_or_random(a, c, b, e)
                        };
                        index += 1;
                        a = c;
                        b = e;
                    }
                }
                for j in 0..hu {
                    let from = (j + (z & 1) as usize) * zw + (x & 1) as usize;
                    out[j * wu..j * wu + wu].copy_from_slice(&zoomed[from..from + wu]);
                }
            }
            Kind::AddIsland | Kind::AddMushroomIsland => {
                let p = self.ints(self.parent(layer), x - 1, z - 1, w + 2, h + 2);
                let pw = wu + 2;
                for j in 0..hu {
                    for i in 0..wu {
                        let n1 = p[i + j * pw];
                        let n2 = p[i + 2 + j * pw];
                        let n3 = p[i + (j + 2) * pw];
                        let n4 = p[i + 2 + (j + 2) * pw];
                        let centre = p[i + 1 + (j + 1) * pw];
                        let mut d = draw(i, j);
                        out[i + j * wu] = if matches!(me.kind, Kind::AddMushroomIsland) {
                            if centre == 0
                                && n1 == 0
                                && n2 == 0
                                && n3 == 0
                                && n4 == 0
                                && d.next(100) == 0
                            {
                                biomes::MUSHROOM_ISLAND
                            } else {
                                centre
                            }
                        } else if centre != 0 || (n1 == 0 && n2 == 0 && n3 == 0 && n4 == 0) {
                            if centre > 0 && (n1 == 0 || n2 == 0 || n3 == 0 || n4 == 0) {
                                if d.next(5) == 0 {
                                    if centre == 4 { 4 } else { 0 }
                                } else {
                                    centre
                                }
                            } else {
                                centre
                            }
                        } else {
                            let mut count = 1;
                            let mut chosen = 1;
                            for n in [n1, n2, n3, n4] {
                                if n != 0 {
                                    let bound = count;
                                    count += 1;
                                    if d.next(bound) == 0 {
                                        chosen = n;
                                    }
                                }
                            }
                            if d.next(3) == 0 {
                                chosen
                            } else if chosen == 4 {
                                4
                            } else {
                                0
                            }
                        };
                    }
                }
            }
            Kind::RemoveTooMuchOcean | Kind::DeepOcean => {
                let p = self.ints(self.parent(layer), x - 1, z - 1, w + 2, h + 2);
                let pw = wu + 2;
                for j in 0..hu {
                    for i in 0..wu {
                        let north = p[i + 1 + j * pw];
                        let east = p[i + 2 + (j + 1) * pw];
                        let west = p[i + (j + 1) * pw];
                        let south = p[i + 1 + (j + 2) * pw];
                        let centre = p[i + 1 + (j + 1) * pw];
                        out[i + j * wu] = if matches!(me.kind, Kind::DeepOcean) {
                            let oceans = [north, east, west, south]
                                .iter()
                                .filter(|&&n| n == 0)
                                .count();
                            if centre == 0 && oceans > 3 {
                                biomes::DEEP_OCEAN
                            } else {
                                centre
                            }
                        } else {
                            let mut d = draw(i, j);
                            if centre == 0
                                && north == 0
                                && east == 0
                                && west == 0
                                && south == 0
                                && d.next(2) == 0
                            {
                                1
                            } else {
                                centre
                            }
                        };
                    }
                }
            }
            Kind::AddSnow => {
                let p = self.ints(self.parent(layer), x - 1, z - 1, w + 2, h + 2);
                let pw = wu + 2;
                for j in 0..hu {
                    for i in 0..wu {
                        let centre = p[i + 1 + (j + 1) * pw];
                        let mut d = draw(i, j);
                        out[i + j * wu] = if centre == 0 {
                            0
                        } else {
                            match d.next(6) {
                                0 => 4,
                                1 => 3,
                                _ => 1,
                            }
                        };
                    }
                }
            }
            Kind::EdgeCoolWarm | Kind::EdgeHeatIce => {
                let p = self.ints(self.parent(layer), x - 1, z - 1, w + 2, h + 2);
                let pw = wu + 2;
                for j in 0..hu {
                    for i in 0..wu {
                        let mut centre = p[i + 1 + (j + 1) * pw];
                        let around = [
                            p[i + 1 + j * pw],
                            p[i + 2 + (j + 1) * pw],
                            p[i + (j + 1) * pw],
                            p[i + 1 + (j + 2) * pw],
                        ];
                        if matches!(me.kind, Kind::EdgeCoolWarm) {
                            if centre == 1 && around.iter().any(|&n| n == 3 || n == 4) {
                                centre = 2;
                            }
                        } else if centre == 4 && around.iter().any(|&n| n == 1 || n == 2) {
                            centre = 3;
                        }
                        out[i + j * wu] = centre;
                    }
                }
            }
            Kind::EdgeSpecial => {
                let p = self.ints(self.parent(layer), x, z, w, h);
                for j in 0..hu {
                    for i in 0..wu {
                        let mut d = draw(i, j);
                        let mut value = p[i + j * wu];
                        if value != 0 && d.next(13) == 0 {
                            value |= (1 + d.next(15)) << 8 & 3840;
                        }
                        out[i + j * wu] = value;
                    }
                }
            }
            Kind::RiverInit => {
                let p = self.ints(self.parent(layer), x, z, w, h);
                for j in 0..hu {
                    for i in 0..wu {
                        let mut d = draw(i, j);
                        out[i + j * wu] = if p[i + j * wu] > 0 {
                            d.next(299_999) + 2
                        } else {
                            0
                        };
                    }
                }
            }
            Kind::Biome => {
                const WARM: [i32; 6] = [
                    biomes::DESERT,
                    biomes::DESERT,
                    biomes::DESERT,
                    biomes::SAVANNA,
                    biomes::SAVANNA,
                    biomes::PLAINS,
                ];
                const MEDIUM: [i32; 6] = [
                    biomes::FOREST,
                    biomes::ROOFED_FOREST,
                    biomes::EXTREME_HILLS,
                    biomes::PLAINS,
                    biomes::BIRCH_FOREST,
                    biomes::SWAMPLAND,
                ];
                const COLD: [i32; 4] = [
                    biomes::FOREST,
                    biomes::EXTREME_HILLS,
                    biomes::TAIGA,
                    biomes::PLAINS,
                ];
                const ICE: [i32; 4] = [
                    biomes::ICE_PLAINS,
                    biomes::ICE_PLAINS,
                    biomes::ICE_PLAINS,
                    biomes::COLD_TAIGA,
                ];
                let p = self.ints(self.parent(layer), x, z, w, h);
                for j in 0..hu {
                    for i in 0..wu {
                        let mut d = draw(i, j);
                        let raw = p[i + j * wu];
                        let special = (raw & 3840) >> 8;
                        let value = raw & -3841;
                        out[i + j * wu] = if oceanic(value) || value == biomes::MUSHROOM_ISLAND {
                            value
                        } else if value == 1 {
                            if special > 0 {
                                if d.next(3) == 0 {
                                    biomes::MESA_PLATEAU
                                } else {
                                    biomes::MESA_PLATEAU_F
                                }
                            } else {
                                d.select(&WARM)
                            }
                        } else if value == 2 {
                            if special > 0 {
                                biomes::JUNGLE
                            } else {
                                d.select(&MEDIUM)
                            }
                        } else if value == 3 {
                            if special > 0 {
                                biomes::MEGA_TAIGA
                            } else {
                                d.select(&COLD)
                            }
                        } else if value == 4 {
                            d.select(&ICE)
                        } else {
                            biomes::MUSHROOM_ISLAND
                        };
                    }
                }
            }
            Kind::BiomeEdge => {
                let p = self.ints(self.parent(layer), x - 1, z - 1, w + 2, h + 2);
                let pw = wu + 2;
                for j in 0..hu {
                    for i in 0..wu {
                        let centre = p[i + 1 + (j + 1) * pw];
                        let around = [
                            p[i + 1 + j * pw],
                            p[i + 2 + (j + 1) * pw],
                            p[i + (j + 1) * pw],
                            p[i + 1 + (j + 2) * pw],
                        ];
                        out[i + j * wu] = biome_edge(centre, around);
                    }
                }
            }
            Kind::Hills(seeds) => {
                let p = self.ints(self.parent(layer), x - 1, z - 1, w + 2, h + 2);
                let r = self.ints(seeds, x - 1, z - 1, w + 2, h + 2);
                let pw = wu + 2;
                for j in 0..hu {
                    for i in 0..wu {
                        let mut d = draw(i, j);
                        let centre = p[i + 1 + (j + 1) * pw];
                        let river = r[i + 1 + (j + 1) * pw];
                        let mutate = (river - 2) % 29 == 0;
                        out[i + j * wu] =
                            if centre != 0 && river >= 2 && (river - 2) % 29 == 1 && centre < 128 {
                                if biomes::biome(centre + 128).is_some() {
                                    centre + 128
                                } else {
                                    centre
                                }
                            } else if d.next(3) != 0 && !mutate {
                                centre
                            } else {
                                let mut hill = hill_of(centre, &mut d);
                                if mutate && hill != centre {
                                    hill = if biomes::biome(hill + 128).is_some() {
                                        hill + 128
                                    } else {
                                        centre
                                    };
                                }
                                if hill == centre {
                                    centre
                                } else {
                                    let around = [
                                        p[i + 1 + j * pw],
                                        p[i + 2 + (j + 1) * pw],
                                        p[i + (j + 1) * pw],
                                        p[i + 1 + (j + 2) * pw],
                                    ];
                                    let same = around
                                        .iter()
                                        .filter(|&&n| equal_or_mesa_plateau(n, centre))
                                        .count();
                                    if same >= 3 { hill } else { centre }
                                }
                            };
                    }
                }
            }
            Kind::River => {
                let p = self.ints(self.parent(layer), x - 1, z - 1, w + 2, h + 2);
                let pw = wu + 2;
                let fold = |v: i32| if v >= 2 { 2 + (v & 1) } else { v };
                for j in 0..hu {
                    for i in 0..wu {
                        let west = fold(p[i + (j + 1) * pw]);
                        let east = fold(p[i + 2 + (j + 1) * pw]);
                        let north = fold(p[i + 1 + j * pw]);
                        let south = fold(p[i + 1 + (j + 2) * pw]);
                        let centre = fold(p[i + 1 + (j + 1) * pw]);
                        out[i + j * wu] = if centre == west
                            && centre == north
                            && centre == east
                            && centre == south
                        {
                            -1
                        } else {
                            biomes::RIVER
                        };
                    }
                }
            }
            Kind::Smooth => {
                let p = self.ints(self.parent(layer), x - 1, z - 1, w + 2, h + 2);
                let pw = wu + 2;
                for j in 0..hu {
                    for i in 0..wu {
                        let west = p[i + (j + 1) * pw];
                        let east = p[i + 2 + (j + 1) * pw];
                        let north = p[i + 1 + j * pw];
                        let south = p[i + 1 + (j + 2) * pw];
                        let mut centre = p[i + 1 + (j + 1) * pw];
                        if west == east && north == south {
                            let mut d = draw(i, j);
                            centre = if d.next(2) == 0 { west } else { north };
                        } else {
                            if west == east {
                                centre = west;
                            }
                            if north == south {
                                centre = north;
                            }
                        }
                        out[i + j * wu] = centre;
                    }
                }
            }
            Kind::RareBiome => {
                let p = self.ints(self.parent(layer), x - 1, z - 1, w + 2, h + 2);
                let pw = wu + 2;
                for j in 0..hu {
                    for i in 0..wu {
                        let mut d = draw(i, j);
                        let centre = p[i + 1 + (j + 1) * pw];
                        out[i + j * wu] = if d.next(57) == 0 && centre == biomes::PLAINS {
                            biomes::PLAINS + 128
                        } else {
                            centre
                        };
                    }
                }
            }
            Kind::Shore => {
                let p = self.ints(self.parent(layer), x - 1, z - 1, w + 2, h + 2);
                let pw = wu + 2;
                for j in 0..hu {
                    for i in 0..wu {
                        let centre = p[i + 1 + (j + 1) * pw];
                        let around = [
                            p[i + 1 + j * pw],
                            p[i + 2 + (j + 1) * pw],
                            p[i + (j + 1) * pw],
                            p[i + 1 + (j + 2) * pw],
                        ];
                        out[i + j * wu] = shore(centre, around);
                    }
                }
            }
            Kind::RiverMix(rivers) => {
                let p = self.ints(self.parent(layer), x, z, w, h);
                let r = self.ints(rivers, x, z, w, h);
                for index in 0..wu * hu {
                    let biome = p[index];
                    out[index] = if biome == biomes::OCEAN || biome == biomes::DEEP_OCEAN {
                        biome
                    } else if r[index] == biomes::RIVER {
                        if biome == biomes::ICE_PLAINS {
                            biomes::FROZEN_RIVER
                        } else if biome != biomes::MUSHROOM_ISLAND
                            && biome != biomes::MUSHROOM_ISLAND_SHORE
                        {
                            r[index] & 255
                        } else {
                            biomes::MUSHROOM_ISLAND_SHORE
                        }
                    } else {
                        biome
                    };
                }
            }
            Kind::VoronoiZoom => {
                let (x, z) = (x - 2, z - 2);
                let (px, pz) = (x >> 2, z >> 2);
                let (pw, ph) = ((w >> 2) + 2, (h >> 2) + 2);
                let p = self.ints(self.parent(layer), px, pz, pw, ph);
                let (pwu, phu) = (pw as usize, ph as usize);
                let zw = (pw - 1 << 2) as usize;
                let zh = (ph - 1 << 2) as usize;
                let mut zoomed = vec![0; zw * zh];
                let jitter = |d: &mut Draw| (f64::from(d.next(1024)) / 1024.0 - 0.5) * 3.6;
                for j in 0..phu - 1 {
                    let mut a = p[j * pwu];
                    let mut b = p[(j + 1) * pwu];
                    for i in 0..pwu - 1 {
                        let (ci, cj) = (i as i32 + px, j as i32 + pz);
                        let mut d = Draw::at(ws, i64::from(ci << 2), i64::from(cj << 2));
                        let ax = jitter(&mut d);
                        let az = jitter(&mut d);
                        let mut d = Draw::at(ws, i64::from(ci + 1 << 2), i64::from(cj << 2));
                        let cx = jitter(&mut d) + 4.0;
                        let cz = jitter(&mut d);
                        let mut d = Draw::at(ws, i64::from(ci << 2), i64::from(cj + 1 << 2));
                        let bx = jitter(&mut d);
                        let bz = jitter(&mut d) + 4.0;
                        let mut d = Draw::at(ws, i64::from(ci + 1 << 2), i64::from(cj + 1 << 2));
                        let ex = jitter(&mut d) + 4.0;
                        let ez = jitter(&mut d) + 4.0;
                        let c = p[i + 1 + j * pwu] & 255;
                        let e = p[i + 1 + (j + 1) * pwu] & 255;
                        for dz in 0..4 {
                            let mut index = ((j << 2) + dz) * zw + (i << 2);
                            let fz = dz as f64;
                            for dx in 0..4 {
                                let fx = dx as f64;
                                let da = (fz - az) * (fz - az) + (fx - ax) * (fx - ax);
                                let dc = (fz - cz) * (fz - cz) + (fx - cx) * (fx - cx);
                                let db = (fz - bz) * (fz - bz) + (fx - bx) * (fx - bx);
                                let de = (fz - ez) * (fz - ez) + (fx - ex) * (fx - ex);
                                zoomed[index] = if da < dc && da < db && da < de {
                                    a
                                } else if dc < da && dc < db && dc < de {
                                    c
                                } else if db < da && db < dc && db < de {
                                    b
                                } else {
                                    e
                                };
                                index += 1;
                            }
                        }
                        a = c;
                        b = e;
                    }
                }
                for j in 0..hu {
                    let from = (j + (z & 3) as usize) * zw + (x & 3) as usize;
                    out[j * wu..j * wu + wu].copy_from_slice(&zoomed[from..from + wu]);
                }
            }
        }
        out
    }
}

/// `GenLayerBiomeEdge` for one cell.
fn biome_edge(centre: i32, around: [i32; 4]) -> i32 {
    if equal_or_mesa_plateau(centre, biomes::EXTREME_HILLS) {
        let fits = around.iter().all(|&n| neighbours(n, biomes::EXTREME_HILLS));
        return if fits {
            centre
        } else {
            biomes::EXTREME_HILLS_EDGE
        };
    }
    for (from, edge) in [
        (biomes::MESA_PLATEAU_F, biomes::MESA),
        (biomes::MESA_PLATEAU, biomes::MESA),
        (biomes::MEGA_TAIGA, biomes::TAIGA),
    ] {
        if centre == from {
            let fits = around.iter().all(|&n| equal_or_mesa_plateau(n, from));
            return if fits { centre } else { edge };
        }
    }
    if centre == biomes::DESERT {
        if around.contains(&biomes::ICE_PLAINS) {
            biomes::EXTREME_HILLS_PLUS
        } else {
            centre
        }
    } else if centre == biomes::SWAMPLAND {
        if around
            .iter()
            .any(|&n| n == biomes::DESERT || n == biomes::COLD_TAIGA || n == biomes::ICE_PLAINS)
        {
            biomes::PLAINS
        } else if around.contains(&biomes::JUNGLE) {
            biomes::JUNGLE_EDGE
        } else {
            centre
        }
    } else {
        centre
    }
}

/// `canBiomesBeNeighbors`.
fn neighbours(a: i32, b: i32) -> bool {
    if equal_or_mesa_plateau(a, b) {
        return true;
    }
    match (biomes::biome(a), biomes::biome(b)) {
        (Some(a), Some(b)) => {
            a.temp == b.temp || a.temp == Temperature::Medium || b.temp == Temperature::Medium
        }
        _ => false,
    }
}

/// `GenLayerHills`' hill for a biome; draws as vanilla does.
fn hill_of(centre: i32, d: &mut Draw) -> i32 {
    use biomes::*;
    match centre {
        DESERT => DESERT_HILLS,
        FOREST => FOREST_HILLS,
        BIRCH_FOREST => BIRCH_FOREST_HILLS,
        ROOFED_FOREST => PLAINS,
        TAIGA => TAIGA_HILLS,
        MEGA_TAIGA => MEGA_TAIGA_HILLS,
        COLD_TAIGA => COLD_TAIGA_HILLS,
        PLAINS => {
            if d.next(3) == 0 {
                FOREST_HILLS
            } else {
                FOREST
            }
        }
        ICE_PLAINS => ICE_MOUNTAINS,
        JUNGLE => JUNGLE_HILLS,
        OCEAN => DEEP_OCEAN,
        EXTREME_HILLS => EXTREME_HILLS_PLUS,
        SAVANNA => SAVANNA_PLATEAU,
        _ if equal_or_mesa_plateau(centre, MESA_PLATEAU_F) => MESA,
        DEEP_OCEAN if d.next(3) == 0 => {
            if d.next(2) == 0 {
                PLAINS
            } else {
                FOREST
            }
        }
        _ => centre,
    }
}

/// `GenLayerShore` for one cell.
fn shore(centre: i32, around: [i32; 4]) -> i32 {
    use biomes::*;
    let biome = biomes::biome(centre);
    let jungle_class = |id: i32| biomes::biome(id).is_some_and(|b| b.same_as as i32 == JUNGLE);
    if centre == MUSHROOM_ISLAND {
        if around.contains(&OCEAN) {
            MUSHROOM_ISLAND_SHORE
        } else {
            centre
        }
    } else if jungle_class(centre) {
        let fits = |id: i32| {
            jungle_class(id)
                || id == JUNGLE_EDGE
                || id == JUNGLE
                || id == JUNGLE_HILLS
                || id == FOREST
                || id == TAIGA
                || oceanic(id)
        };
        if !around.iter().all(|&n| fits(n)) {
            JUNGLE_EDGE
        } else if around.iter().any(|&n| oceanic(n)) {
            BEACH
        } else {
            centre
        }
    } else if centre == EXTREME_HILLS
        || centre == EXTREME_HILLS_PLUS
        || centre == EXTREME_HILLS_EDGE
    {
        beach_of(centre, around, STONE_BEACH)
    } else if biome.is_some_and(|b| b.snow) {
        beach_of(centre, around, COLD_BEACH)
    } else if centre == MESA || centre == MESA_PLATEAU_F {
        let mesa = |id: i32| biomes::biome(id).is_some_and(|b| b.kind == biomes::Kind::Mesa);
        if around.iter().any(|&n| oceanic(n)) || around.iter().all(|&n| mesa(n)) {
            centre
        } else {
            DESERT
        }
    } else if centre != OCEAN && centre != DEEP_OCEAN && centre != RIVER && centre != SWAMPLAND {
        if around.iter().any(|&n| oceanic(n)) {
            BEACH
        } else {
            centre
        }
    } else {
        centre
    }
}

/// `GenLayerShore.func_151632_a`.
fn beach_of(centre: i32, around: [i32; 4], beach: i32) -> i32 {
    if oceanic(centre) || !around.iter().any(|&n| oceanic(n)) {
        centre
    } else {
        beach
    }
}

#[derive(Default)]
struct Arena {
    layers: Vec<Layer>,
}

impl Arena {
    /// A layer; its base seed as `GenLayer`'s constructor makes it.
    fn add(&mut self, kind: Kind, seed: i64, parent: Option<usize>) -> usize {
        let mut base = seed;
        for _ in 0..3 {
            base = step(base, seed);
        }
        self.layers.push(Layer {
            kind,
            base_seed: base,
            world_seed: 0,
            parent,
        });
        self.layers.len() - 1
    }

    /// `GenLayerZoom.magnify`.
    fn magnify(&mut self, seed: i64, mut layer: usize, times: i64) -> usize {
        for zoom in 0..times {
            layer = self.add(Kind::Zoom, seed + zoom, Some(layer));
        }
        layer
    }

    /// `initWorldGenSeed`, with `GenLayerRiverMix`'s override.
    fn init(&mut self, layer: usize, seed: i64) {
        match self.layers[layer].kind {
            Kind::RiverMix(rivers) => {
                let biomes = self.layers[layer].parent.expect("river mix biomes");
                self.init(biomes, seed);
                self.init(rivers, seed);
                self.seed_self(layer, seed);
            }
            _ => {
                if let Some(parent) = self.layers[layer].parent {
                    self.init(parent, seed);
                }
                self.seed_self(layer, seed);
            }
        }
    }

    fn seed_self(&mut self, layer: usize, seed: i64) {
        let base = self.layers[layer].base_seed;
        let mut world = seed;
        for _ in 0..3 {
            world = step(world, base);
        }
        self.layers[layer].world_seed = world;
    }
}
