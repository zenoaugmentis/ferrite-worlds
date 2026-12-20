//! Map structure starts and components (`MapGenStructure`, `StructureStart`).

mod jungle;
mod mine;
mod pyramid;
mod stronghold;
#[cfg(test)]
mod stronghold_tests;
#[cfg(test)]
mod temple_tests;
pub mod village;
mod witch;
pub use mine::{Mine, MinePart, MineShape};

use super::biomes;
use super::lakes::{Columns, is_air, is_liquid};
use super::terrain::Terrain;
use crate::world::random::JavaRandom;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bounds {
    pub min_x: i32,
    pub min_y: i32,
    pub min_z: i32,
    pub max_x: i32,
    pub max_y: i32,
    pub max_z: i32,
}

impl Bounds {
    fn new(min_x: i32, min_y: i32, min_z: i32, max_x: i32, max_y: i32, max_z: i32) -> Self {
        Self {
            min_x,
            min_y,
            min_z,
            max_x,
            max_y,
            max_z,
        }
    }

    fn chunk(cx: i32, cz: i32) -> Self {
        let x = (cx << 4) + 8;
        let z = (cz << 4) + 8;
        Self::new(x, 0, z, x + 15, 255, z + 15)
    }

    fn contains(self, x: i32, y: i32, z: i32) -> bool {
        x >= self.min_x
            && x <= self.max_x
            && y >= self.min_y
            && y <= self.max_y
            && z >= self.min_z
            && z <= self.max_z
    }

    fn intersects(self, other: Self) -> bool {
        self.max_x >= other.min_x
            && self.min_x <= other.max_x
            && self.max_z >= other.min_z
            && self.min_z <= other.max_z
            && self.max_y >= other.min_y
            && self.min_y <= other.max_y
    }

    fn offset(&mut self, x: i32, y: i32, z: i32) {
        self.min_x += x;
        self.max_x += x;
        self.min_y += y;
        self.max_y += y;
        self.min_z += z;
        self.max_z += z;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Village {
        building: village::Building,
        variant: village::Variant,
        desert: bool,
    },
    JungleTemple {
        placed: [bool; 2],
    },
    DesertTemple,
    WitchHut,
}

#[derive(Clone, Debug)]
struct Component {
    kind: Kind,
    bounds: Bounds,
    orientation: i32,
    hpos: i32,
    witch_spawned: bool,
    villagers_spawned: i32,
}

impl Component {
    fn scattered(
        random: &mut JavaRandom,
        kind: Kind,
        x: i32,
        z: i32,
        width: i32,
        height: i32,
        depth: i32,
    ) -> Self {
        let orientation = random.next_int_below(4);
        let bounds = if orientation == 0 || orientation == 2 {
            Bounds::new(x, 64, z, x + width - 1, 64 + height - 1, z + depth - 1)
        } else {
            Bounds::new(x, 64, z, x + depth - 1, 64 + height - 1, z + width - 1)
        };
        Self {
            kind,
            bounds,
            orientation,
            hpos: -1,
            witch_spawned: false,
            villagers_spawned: 0,
        }
    }

    fn x(&self, x: i32, z: i32) -> i32 {
        match self.orientation {
            0 | 2 => self.bounds.min_x + x,
            1 => self.bounds.max_x - z,
            3 => self.bounds.min_x + z,
            _ => x,
        }
    }

    fn y(&self, y: i32) -> i32 {
        if self.orientation == -1 {
            y
        } else {
            y + self.bounds.min_y
        }
    }

    fn z(&self, x: i32, z: i32) -> i32 {
        match self.orientation {
            0 => self.bounds.min_z + z,
            1 | 3 => self.bounds.min_z + x,
            2 => self.bounds.max_z - z,
            _ => z,
        }
    }

    fn set(&self, columns: &mut Columns, clip: Bounds, [x, y, z]: [i32; 3], (id, meta): (u16, u8)) {
        let (x, y, z) = (self.x(x, z), self.y(y), self.z(x, z));
        if clip.contains(x, y, z) {
            columns.set(x, y, z, id, meta);
        }
    }

    fn fill(
        &self,
        columns: &mut Columns,
        clip: Bounds,
        [x0, y0, z0]: [i32; 3],
        [x1, y1, z1]: [i32; 3],
        block: (u16, u8),
    ) {
        for y in y0..=y1 {
            for x in x0..=x1 {
                for z in z0..=z1 {
                    self.set(columns, clip, [x, y, z], block);
                }
            }
        }
    }

    fn downfill(
        &self,
        columns: &mut Columns,
        clip: Bounds,
        [x, y, z]: [i32; 3],
        (id, meta): (u16, u8),
    ) {
        let (x, mut y, z) = (self.x(x, z), self.y(y), self.z(x, z));
        while clip.contains(x, y, z) {
            let existing = columns.block(x, y, z).0;
            if (!is_air(existing) && !is_liquid(existing)) || y <= 1 {
                break;
            }
            columns.set(x, y, z, id, meta);
            y -= 1;
        }
    }

    fn average_height(&mut self, columns: &mut Columns, clip: Bounds, y_offset: i32) -> bool {
        if self.hpos >= 0 {
            return true;
        }
        let mut total = 0;
        let mut count = 0;
        for z in self.bounds.min_z..=self.bounds.max_z {
            for x in self.bounds.min_x..=self.bounds.max_x {
                if clip.contains(x, 64, z) {
                    // Default Overworld average ground level, not sea level.
                    total += columns.top_solid(x, z).max(64);
                    count += 1;
                }
            }
        }
        if count == 0 {
            return false;
        }
        self.hpos = total / count;
        self.bounds
            .offset(0, self.hpos - self.bounds.min_y + y_offset, 0);
        true
    }

    fn stairs_meta(&self, meta: u8) -> u8 {
        match self.orientation {
            0 => match meta {
                2 => 3,
                3 => 2,
                _ => meta,
            },
            1 => match meta {
                0 => 2,
                1 => 3,
                2 => 0,
                3 => 1,
                _ => meta,
            },
            3 => match meta {
                0 => 2,
                1 => 3,
                2 => 1,
                3 => 0,
                _ => meta,
            },
            _ => meta,
        }
    }

    // Both temple types use the same loot. The book and number of picks
    // are drawn even when this population square excludes the chest.
    fn temple_chest(
        &self,
        columns: &mut Columns,
        clip: Bounds,
        rng: &mut JavaRandom,
        [u, level, v]: [i32; 3],
    ) -> bool {
        use super::dungeons::{LootEntry, chest_facing, enchant_book, roll_inventory};
        const LOOT: [LootEntry; 11] = [
            (264, 0, 1, 3, 3),
            (265, 0, 1, 5, 10),
            (266, 0, 2, 7, 15),
            (388, 0, 1, 3, 2),
            (352, 0, 4, 6, 20),
            (367, 0, 3, 7, 16),
            (329, 0, 1, 1, 3),
            (417, 0, 1, 1, 1),
            (418, 0, 1, 1, 1),
            (419, 0, 1, 1, 1),
            (403, 0, 1, 1, 1),
        ];
        let book = enchant_book(rng);
        let picks = 2 + rng.next_int_below(5);
        let (x, y, z) = (self.x(u, v), self.y(level), self.z(u, v));
        if !clip.contains(x, y, z) || columns.block(x, y, z).0 == 54 {
            return false;
        }
        let facing = chest_facing(columns, x, y, z);
        columns.set(x, y, z, 54, facing);
        let items = roll_inventory(rng, &book, picks, &LOOT);
        columns.store_tile(x, y, z, "Chest", [("Items", fastnbt::Value::List(items))]);
        true
    }

    fn generate(&mut self, columns: &mut Columns, random: &mut JavaRandom, clip: Bounds) -> bool {
        match self.kind {
            Kind::JungleTemple { mut placed } => {
                if !self.average_height(columns, clip, 0) {
                    return false;
                }
                jungle::build(self, columns, random, clip, &mut placed);
                self.kind = Kind::JungleTemple { placed };
                true
            }
            Kind::DesertTemple => {
                pyramid::build(self, columns, random, clip);
                true
            }
            Kind::Village { .. } => self.village_piece(columns, random, clip),
            Kind::WitchHut => self.witch_hut(columns, random, clip),
        }
    }

    fn witch_hut(&mut self, columns: &mut Columns, _random: &mut JavaRandom, clip: Bounds) -> bool {
        if !self.average_height(columns, clip, 0) {
            return false;
        }
        for (x0, y0, z0, x1, y1, z1) in [
            (1, 1, 1, 5, 1, 7),
            (1, 4, 2, 5, 4, 7),
            (2, 1, 0, 4, 1, 0),
            (2, 2, 2, 3, 3, 2),
            (1, 2, 3, 1, 3, 6),
            (5, 2, 3, 5, 3, 6),
            (2, 2, 7, 4, 3, 7),
        ] {
            self.fill(columns, clip, [x0, y0, z0], [x1, y1, z1], (5, 1));
        }
        for (x0, x1) in [(1, 1), (5, 5)] {
            for z in [2, 7] {
                self.fill(columns, clip, [x0, 0, z], [x1, 3, z], (17, 0));
            }
        }
        for (x, y, z, id, meta) in [
            (2, 3, 2, 85, 0),
            (3, 3, 7, 85, 0),
            (1, 3, 4, 0, 0),
            (5, 3, 4, 0, 0),
            (5, 3, 5, 0, 0),
            (1, 3, 5, 140, 7),
            (3, 2, 6, 58, 0),
            (4, 2, 6, 118, 0),
            (1, 2, 1, 85, 0),
            (5, 2, 1, 85, 0),
        ] {
            self.set(columns, clip, [x, y, z], (id, meta));
        }
        let north = self.stairs_meta(3);
        let east = self.stairs_meta(1);
        let south = self.stairs_meta(0);
        let west = self.stairs_meta(2);
        self.fill(columns, clip, [0, 4, 1], [6, 4, 1], (134, north));
        self.fill(columns, clip, [0, 4, 2], [0, 4, 7], (134, south));
        self.fill(columns, clip, [6, 4, 2], [6, 4, 7], (134, east));
        self.fill(columns, clip, [0, 4, 8], [6, 4, 8], (134, west));
        for z in (2..=7).step_by(5) {
            for x in (1..=5).step_by(4) {
                self.downfill(columns, clip, [x, -1, z], (17, 0));
            }
        }
        if !self.witch_spawned {
            let (x, y, z) = (self.x(2, 5), self.y(2), self.z(2, 5));
            if clip.contains(x, y, z) {
                witch::spawn(columns, x, y, z);
                self.witch_spawned = true;
            }
        }
        true
    }
}

#[derive(Default)]
pub struct Structures {
    villages: BTreeMap<(i32, i32), Option<village::VillageWorks>>,
    mines: BTreeMap<(i32, i32), Mine>,
    scattered: BTreeMap<(i32, i32), Component>,
    holds: BTreeMap<(i32, i32), stronghold::Plan>,
}

impl Structures {
    pub fn extend(&mut self, other: Self) {
        for (coordinate, village) in other.villages {
            self.villages.entry(coordinate).or_insert(village);
        }
        for (coordinate, mine) in other.mines {
            self.mines.entry(coordinate).or_insert(mine);
        }
        for (coordinate, component) in other.scattered {
            self.scattered.entry(coordinate).or_insert(component);
        }
        for (coordinate, hold) in other.holds {
            self.holds.entry(coordinate).or_insert(hold);
        }
    }

    pub fn prepare(&mut self, seed: i64, terrain: &Terrain, cx: i32, cz: i32) {
        self.prepare_window(seed, terrain, cx, cz, 0);
    }

    pub(super) fn prepare_window(
        &mut self,
        seed: i64,
        terrain: &Terrain,
        cx: i32,
        cz: i32,
        radius: i32,
    ) {
        let reach = 8 + radius;
        let mut random = JavaRandom::new(seed);
        let x_multiplier = random.next_long();
        let z_multiplier = random.next_long();
        for (x, z) in strongholds(seed, terrain) {
            if x.abs_diff(cx) <= reach as u32 && z.abs_diff(cz) <= reach as u32 {
                self.holds
                    .entry((x, z))
                    .or_insert_with(|| stronghold::plan(seed, [x_multiplier, z_multiplier], x, z));
            }
        }
        for x in cx - reach..=cx + reach {
            for z in cz - reach..=cz + reach {
                if let Some(mut rng) = mine::candidate(seed, [x_multiplier, z_multiplier], x, z) {
                    self.mines
                        .entry((x, z))
                        .or_insert_with(|| Mine::build(&mut rng, x, z));
                }
            }
        }
        // One scattered-feature candidate per 32x32 region. Combine the
        // overlapping search windows before sampling biome layers.
        for rx in (cx - reach).div_euclid(32)..=(cx + reach).div_euclid(32) {
            for rz in (cz - reach).div_euclid(32)..=(cz + reach).div_euclid(32) {
                let (vx, vz) = grid_position(seed, rx, rz, 10_387_312);
                if vx.abs_diff(cx) <= reach as u32 && vz.abs_diff(cz) <= reach as u32 {
                    self.villages.entry((vx, vz)).or_insert_with(|| {
                        if !village::candidate(seed, terrain, vx, vz) {
                            return None;
                        }
                        let rng = start_random(seed, [x_multiplier, z_multiplier], vx, vz);
                        village::plan(terrain, rng, vx, vz).works()
                    });
                }
                let (start_x, start_z) = scattered_position(seed, rx, rz);
                if start_x.abs_diff(cx) > reach as u32
                    || start_z.abs_diff(cz) > reach as u32
                    || self.scattered.contains_key(&(start_x, start_z))
                {
                    continue;
                }
                let (kind, width, height, depth) = match scattered_kind(terrain, start_x, start_z) {
                    Some(Feature::WitchHut) => (Kind::WitchHut, 7, 5, 9),
                    Some(Feature::JungleTemple) => {
                        (Kind::JungleTemple { placed: [false; 2] }, 12, 10, 15)
                    }
                    Some(Feature::DesertTemple) => (Kind::DesertTemple, 21, 15, 21),
                    _ => continue,
                };
                let mut random = start_random(seed, [x_multiplier, z_multiplier], start_x, start_z);
                let component = Component::scattered(
                    &mut random,
                    kind,
                    start_x * 16,
                    start_z * 16,
                    width,
                    height,
                    depth,
                );
                self.scattered.insert((start_x, start_z), component);
            }
        }
    }

    pub fn populate(
        &mut self,
        columns: &mut Columns,
        random: &mut JavaRandom,
        cx: i32,
        cz: i32,
    ) -> bool {
        self.populate_with_villages(columns, random, cx, cz).0
    }

    /// Return (any structure, village) so only villages suppress lakes.
    pub(super) fn populate_with_villages(
        &mut self,
        columns: &mut Columns,
        random: &mut JavaRandom,
        cx: i32,
        cz: i32,
    ) -> (bool, bool) {
        let clip = Bounds::chunk(cx, cz);
        let mut populated = false;
        for mine in self.mines.values_mut() {
            populated |= mine.place(columns, random, clip);
        }
        let mut has_village = false;
        for village in self.villages.values_mut().flatten() {
            if village.intersects(clip) {
                village.generate(columns, random, cx, cz);
                has_village = true;
            }
        }
        for hold in self.holds.values_mut() {
            populated |= hold.place(columns, random, clip);
        }
        for component in self.scattered.values_mut() {
            if component.bounds.intersects(clip) {
                populated |= component.generate(columns, random, clip);
            }
        }
        (populated || has_village, has_village)
    }
}

fn structure_biome(terrain: &Terrain, x: i32, z: i32) -> u8 {
    let id = terrain.layers().blocks(x, z, 1, 1)[0];
    biomes::get(id).object
}

fn scattered_position(seed: i64, region_x: i32, region_z: i32) -> (i32, i32) {
    grid_position(seed, region_x, region_z, 14_357_617)
}

fn grid_position(seed: i64, region_x: i32, region_z: i32, salt: i64) -> (i32, i32) {
    let region_seed = i64::from(region_x)
        .wrapping_mul(341_873_128_712)
        .wrapping_add(i64::from(region_z).wrapping_mul(132_897_987_541))
        .wrapping_add(seed)
        .wrapping_add(salt);
    let mut random = JavaRandom::new(region_seed);
    let candidate_x = region_x * 32 + random.next_int_below(24);
    let candidate_z = region_z * 32 + random.next_int_below(24);
    (candidate_x, candidate_z)
}

/// A positive start predicate. Village viability and piece placement are
/// separate stages and may reject or extend beyond the candidate chunk.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum Feature {
    Mineshaft,
    Village,
    Stronghold,
    WitchHut,
    DesertTemple,
    JungleTemple,
}

fn scattered_kind(terrain: &Terrain, x: i32, z: i32) -> Option<Feature> {
    match i32::from(structure_biome(terrain, x * 16 + 8, z * 16 + 8)) {
        biomes::SWAMPLAND => Some(Feature::WitchHut),
        biomes::DESERT | biomes::DESERT_HILLS => Some(Feature::DesertTemple),
        biomes::JUNGLE | biomes::JUNGLE_HILLS => Some(Feature::JungleTemple),
        _ => None,
    }
}

fn start_random(seed: i64, [mx, mz]: [i64; 2], x: i32, z: i32) -> JavaRandom {
    let mut random =
        JavaRandom::new(i64::from(x).wrapping_mul(mx) ^ i64::from(z).wrapping_mul(mz) ^ seed);
    // MapGenStructure draws once before the start predicate.
    random.next_int();
    random
}

/// Read-only index of default Overworld start predicates. Queries never
/// advance a shared RNG or generate terrain chunks.
pub struct StructureLocator<'a> {
    terrain: &'a Terrain,
    seed: i64,
    multipliers: [i64; 2],
    strongholds: [(i32, i32); 3],
}

impl<'a> StructureLocator<'a> {
    pub fn new(generator: &'a super::Generator) -> Self {
        let seed = generator.seed;
        let terrain = generator.terrain();
        let mut rng = JavaRandom::new(seed);
        Self {
            terrain,
            seed,
            multipliers: [rng.next_long(), rng.next_long()],
            strongholds: strongholds(seed, terrain),
        }
    }

    /// The three default positions in ring order, in chunk coordinates.
    pub fn strongholds(&self) -> &[(i32, i32); 3] {
        &self.strongholds
    }
    /// Several independent features may start in one chunk.
    pub fn candidates(&self, x: i32, z: i32) -> impl Iterator<Item = Feature> {
        let mine = mine::candidate(self.seed, self.multipliers, x, z).is_some();
        let (rx, rz) = (x.div_euclid(32), z.div_euclid(32));
        let village = village::candidate(self.seed, self.terrain, x, z);
        let scattered = (scattered_position(self.seed, rx, rz) == (x, z))
            .then(|| scattered_kind(self.terrain, x, z))
            .flatten();
        [
            mine.then_some(Feature::Mineshaft),
            village.then_some(Feature::Village),
            self.strongholds
                .contains(&(x, z))
                .then_some(Feature::Stronghold),
            scattered,
        ]
        .into_iter()
        .flatten()
    }
}

fn strongholds(seed: i64, terrain: &Terrain) -> [(i32, i32); 3] {
    use std::f64::consts::TAU;
    let mut random = JavaRandom::new(seed);
    let mut angle = random.next_double() * TAU;
    std::array::from_fn(|_| {
        let radius = (1.25 + random.next_double()) * 32.0;
        let cx = (angle.cos() * radius + 0.5).floor() as i32;
        let cz = (angle.sin() * radius + 0.5).floor() as i32;
        angle += TAU / 3.0;
        // Search 112 blocks each way, at four-block resolution.
        let (x0, z0) = (cx * 4 + 2 - 28, cz * 4 + 2 - 28);
        let mut chosen = (cx, cz);
        let mut replacements = 0;
        for (i, id) in terrain
            .layers()
            .generation(x0, z0, 57, 57)
            .into_iter()
            .enumerate()
        {
            if biomes::get(id).min_height <= 0.0 {
                continue;
            }
            // In 1.7.10 the counter advances only when the choice changes.
            if replacements == 0 || random.next_int_below(replacements + 1) == 0 {
                chosen = ((x0 + i as i32 % 57) >> 2, (z0 + i as i32 / 57) >> 2);
                replacements += 1;
            }
        }
        chosen
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_predicates_match_java_across_four_worlds() {
        use std::collections::BTreeSet;
        let data = include_str!("../../../data/structure-starts-1.7.10.txt");
        let mut worlds = 0;
        for group in data.split("seed ").skip(1) {
            let mut lines = group.lines();
            let (seed, radius) = lines.next().unwrap().split_once(' ').unwrap();
            let radius: i32 = radius.parse().unwrap();
            assert_eq!(radius, 96);
            let generator = super::super::Generator::new(seed.parse().unwrap());
            let locator = StructureLocator::new(&generator);
            let expected: BTreeSet<_> = lines.map(str::to_owned).collect();
            let mut actual = BTreeSet::new();
            for x in -radius..=radius {
                for z in -radius..=radius {
                    for kind in locator.candidates(x, z) {
                        actual.insert(format!("{kind:?} {x} {z}"));
                    }
                }
            }
            let missing: Vec<_> = expected.difference(&actual).collect();
            let extra: Vec<_> = actual.difference(&expected).collect();
            assert!(
                missing.is_empty() && extra.is_empty(),
                "seed {seed}: missing {missing:?}, extra {extra:?}"
            );
            worlds += 1;
        }
        assert_eq!(worlds, 4);
    }

    #[test]
    fn finds_the_java_witch_hut_candidates() {
        let columns = Columns::open(12345);
        assert_eq!(scattered_position(12345, -1, 1), (-26, 49));
        assert_eq!(scattered_position(12345, 1, -1), (49, -18));
        assert_eq!(
            structure_biome(&columns.terrain, -26 * 16 + 8, 49 * 16 + 8),
            biomes::SWAMPLAND as u8
        );
        assert_eq!(
            structure_biome(&columns.terrain, 49 * 16 + 8, -18 * 16 + 8),
            biomes::SWAMPLAND as u8
        );
    }
}
