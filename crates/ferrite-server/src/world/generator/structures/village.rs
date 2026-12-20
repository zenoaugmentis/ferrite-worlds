//! Default-size Overworld village planner. Pieces have their construction
//! bounds before any adjustment to the local ground level.
mod buildings;
mod resident;
mod works;
use super::{Bounds, JavaRandom, StructureLocator, Terrain, biomes, grid_position, start_random};
pub use works::VillageWorks;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Building {
    Well,
    Road,
    Terrace,
    Church,
    Library,
    Hut,
    Butcher,
    LargeFarm,
    SmallFarm,
    Smithy,
    House,
    Lamp,
}
use Building::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Variant {
    Standard,
    TerraceRoof(bool),
    HutInterior { raised: bool, table: i32 },
    SmallField([u8; 2]),
    LargeField([u8; 4]),
}

fn crop(rng: &mut JavaRandom) -> u8 {
    match rng.next_int_below(5) {
        0 => 141, // carrots
        1 => 142, // potatoes
        _ => 59,  // wheat
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Piece {
    pub variant: Variant,
    pub desert: bool,
    pub kind: Building,
    pub bounds: Bounds,
    pub orientation: i32,
    pub depth: i32,
}

#[derive(Clone, Debug)]
pub struct VillagePlan {
    pub pieces: Vec<Piece>,
}

impl VillagePlan {
    pub fn valid(&self) -> bool {
        self.pieces.iter().filter(|p| p.kind != Road).count() > 2
    }
}

fn suitable(id: i32) -> bool {
    matches!(id, biomes::PLAINS | biomes::DESERT | biomes::SAVANNA)
}

pub(super) fn candidate(seed: i64, terrain: &Terrain, x: i32, z: i32) -> bool {
    grid_position(seed, x.div_euclid(32), z.div_euclid(32), 10_387_312) == (x, z)
        && suitable(terrain.layers().generation(x * 4 + 2, z * 4 + 2, 1, 1)[0])
}

pub(super) fn plan(terrain: &Terrain, rng: JavaRandom, x: i32, z: i32) -> VillagePlan {
    Planner::build(terrain, rng, x * 16 + 2, z * 16 + 2)
}

impl StructureLocator<'_> {
    /// Returns even a rejected layout for inspection. Check valid() before placement.
    pub fn village_plan(&self, x: i32, z: i32) -> Option<VillagePlan> {
        if !candidate(self.seed, self.terrain, x, z) {
            return None;
        }
        Some(plan(
            self.terrain,
            start_random(self.seed, self.multipliers, x, z),
            x,
            z,
        ))
    }
}

#[derive(Clone, Copy)]
struct Entry {
    kind: Building,
    weight: i32,
    remaining: i32,
}

struct Planner<'a> {
    terrain: &'a Terrain,
    desert: bool,
    rng: JavaRandom,
    pool: Vec<Entry>,
    last: Option<Building>,
    parts: Vec<Piece>,
    roads: Vec<Piece>,
    pending: usize,
}

impl Building {
    fn size(self) -> [i32; 3] {
        match self {
            Terrace => [5, 6, 5],
            Church => [5, 12, 9],
            Library => [9, 9, 6],
            Hut => [4, 6, 5],
            Butcher => [9, 7, 11],
            LargeFarm => [13, 4, 9],
            SmallFarm => [7, 4, 9],
            Smithy => [10, 6, 7],
            House => [9, 7, 12],
            Lamp => [3, 4, 2],
            Well | Road => unreachable!(),
        }
    }
}

fn footprint(x: i32, z: i32, dir: i32, [width, height, length]: [i32; 3]) -> Bounds {
    let (a, b, c, d) = match dir {
        0 => (x, z, x + width - 1, z + length - 1),
        1 => (x - length + 1, z, x, z + width - 1),
        2 => (x, z - length + 1, x + width - 1, z),
        3 => (x, z, x + length - 1, z + width - 1),
        _ => unreachable!(),
    };
    Bounds::new(a, 74, b, c, 73 + height, d)
}

fn span(b: Bounds) -> i32 {
    (b.max_x - b.min_x).max(b.max_z - b.min_z) + 1
}

impl<'a> Planner<'a> {
    fn build(terrain: &'a Terrain, mut rng: JavaRandom, x: i32, z: i32) -> VillagePlan {
        let mut pool = Vec::new();
        for (kind, weight, min, max) in [
            (Terrace, 4, 2, 4),
            (Church, 20, 0, 1),
            (Library, 20, 0, 2),
            (Hut, 3, 2, 5),
            (Butcher, 15, 0, 2),
            (LargeFarm, 3, 1, 4),
            (SmallFarm, 3, 2, 4),
            (Smithy, 15, 0, 1),
            (House, 8, 0, 3),
        ] {
            let remaining = min + rng.next_int_below(max - min + 1);
            if remaining > 0 {
                pool.push(Entry {
                    kind,
                    weight,
                    remaining,
                });
            }
        }
        let well = Piece {
            kind: Well,
            // The start piece has no parent from which to inherit the desert flag.
            desert: false,
            variant: Variant::Standard,
            depth: 0,
            bounds: Bounds::new(x, 64, z, x + 5, 78, z + 5),
            orientation: rng.next_int_below(4),
        };
        let mut v = Self {
            terrain,
            desert: matches!(
                i32::from(super::structure_biome(terrain, x, z)),
                biomes::DESERT | biomes::DESERT_HILLS
            ),
            rng,
            pool,
            last: None,
            parts: vec![well],
            roads: Vec::new(),
            pending: 0,
        };
        for (dx, dz, dir) in [(-1, 1, 1), (6, 1, 3), (1, -1, 2), (1, 6, 0)] {
            v.road(x + dx, z + dz, dir, 0);
        }
        while !v.roads.is_empty() {
            let index = v.rng.next_int_below(v.roads.len() as i32);
            let road = v.roads.remove(index as usize);
            v.expand(road);
        }
        // Non-road pieces have no child pieces, but Java drains the queue randomly.
        while v.pending > 0 {
            v.rng.next_int_below(v.pending as i32);
            v.pending -= 1;
        }
        VillagePlan { pieces: v.parts }
    }

    fn within(&self, x: i32, z: i32) -> bool {
        let well = self.parts[0].bounds;
        x.abs_diff(well.min_x) <= 112 && z.abs_diff(well.min_z) <= 112
    }

    fn fits(&self, b: Bounds) -> bool {
        !self.parts.iter().any(|p| p.bounds.intersects(b))
    }

    fn viable(&self, b: Bounds) -> bool {
        // Java division truncates toward zero, even in negative quadrants.
        let x = (b.min_x + b.max_x) / 2;
        let z = (b.min_z + b.max_z) / 2;
        let r = (span(b) - 1) / 2 + 4;
        let (x0, z0) = ((x - r) >> 2, (z - r) >> 2);
        self.terrain
            .layers()
            .generation(x0, z0, ((x + r) >> 2) - x0 + 1, ((z + r) >> 2) - z0 + 1)
            .into_iter()
            .all(suitable)
    }

    fn road(&mut self, x: i32, z: i32, orientation: i32, depth: i32) {
        if depth > 3 || !self.within(x, z) {
            return;
        }
        let length = 3 + self.rng.next_int_below(3);
        for n in (1..=length).rev() {
            let bounds = footprint(x, z, orientation, [3, 3, n * 7]);
            if self.fits(bounds) {
                if self.viable(bounds) {
                    let p = Piece {
                        kind: Road,
                        desert: self.desert,
                        variant: Variant::Standard,
                        bounds,
                        orientation,
                        depth,
                    };
                    self.parts.push(p);
                    self.roads.push(p);
                }
                break;
            }
        }
    }

    fn choose(&mut self, x: i32, z: i32, dir: i32) -> Option<(Building, Bounds, Variant)> {
        let total = self.pool.iter().map(|e| e.weight).sum();
        if total == 0 {
            return None;
        }
        for _ in 0..5 {
            let mut draw = self.rng.next_int_below(total);
            for i in 0..self.pool.len() {
                let entry = self.pool[i];
                draw -= entry.weight;
                if draw >= 0 {
                    continue;
                }
                if self.last == Some(entry.kind) && self.pool.len() > 1 {
                    break;
                }
                let bounds = footprint(x, z, dir, entry.kind.size());
                // A failed collision check falls through to the next entry.
                if !self.fits(bounds) {
                    continue;
                }
                let variant = match entry.kind {
                    Terrace => Variant::TerraceRoof(self.rng.next_boolean()),
                    Hut => Variant::HutInterior {
                        raised: self.rng.next_boolean(),
                        table: self.rng.next_int_below(3),
                    },
                    LargeFarm => Variant::LargeField(std::array::from_fn(|_| crop(&mut self.rng))),
                    SmallFarm => Variant::SmallField(std::array::from_fn(|_| crop(&mut self.rng))),
                    _ => Variant::Standard,
                };
                self.last = Some(entry.kind);
                self.pool[i].remaining -= 1;
                if self.pool[i].remaining == 0 {
                    self.pool.remove(i);
                }
                return Some((entry.kind, bounds, variant));
            }
        }
        let b = footprint(x, z, dir, Lamp.size());
        self.fits(b).then_some((Lamp, b, Variant::Standard))
    }

    fn expand(&mut self, road: Piece) {
        let b = road.bounds;
        let mut built = false;
        for side in [false, true] {
            let mut at = self.rng.next_int_below(5);
            while at < span(b) - 8 {
                let (x, z, orientation) = match (road.orientation % 2, side) {
                    (0, false) => (b.min_x - 1, b.min_z + at, 1),
                    (0, true) => (b.max_x + 1, b.min_z + at, 3),
                    (_, false) => (b.min_x + at, b.min_z - 1, 2),
                    (_, true) => (b.min_x + at, b.max_z + 1, 0),
                };
                // Selection consumes the quota before the biome check.
                if self.within(x, z)
                    && let Some((kind, bounds, variant)) = self.choose(x, z, orientation)
                    && self.viable(bounds)
                {
                    self.parts.push(Piece {
                        desert: self.desert,
                        variant,
                        kind,
                        bounds,
                        orientation,
                        depth: road.depth + 1,
                    });
                    self.pending += 1;
                    at += span(bounds);
                    built = true;
                }
                at += 2 + self.rng.next_int_below(5);
            }
        }
        if !built {
            return;
        }
        for side in [false, true] {
            if self.rng.next_int_below(3) == 0 {
                continue;
            }
            let (x, z, dir) = if road.orientation % 2 == 0 {
                (
                    if side { b.max_x + 1 } else { b.min_x - 1 },
                    if road.orientation == 0 {
                        b.max_z - 2
                    } else {
                        b.min_z
                    },
                    if side { 3 } else { 1 },
                )
            } else {
                (
                    if road.orientation == 1 {
                        b.min_x
                    } else {
                        b.max_x - 2
                    },
                    if side { b.max_z + 1 } else { b.min_z - 1 },
                    if side { 0 } else { 2 },
                )
            };
            self.road(x, z, dir, road.depth);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::generator::Generator;

    #[test]
    fn java_village_layouts() {
        assert_eq!(
            compare(include_str!("../../../../data/villages-1.7.10.txt")),
            [11, 18]
        );
        if let Some(path) = std::env::var_os("FERRITE_ORACLE_VILLAGES") {
            assert_eq!(compare(&std::fs::read_to_string(path).unwrap()), [110, 189]);
        }
    }

    fn compare(fixture: &str) -> [usize; 2] {
        let mut counts = [0; 2];
        for world in fixture.split("seed ").skip(1) {
            let seed = world.split_whitespace().next().unwrap().parse().unwrap();
            let generator = Generator::new(seed);
            let locator = StructureLocator::new(&generator);
            for village in world.split("village ").skip(1) {
                let mut lines = village.lines();
                let fields: Vec<_> = lines.next().unwrap().split_whitespace().collect();
                let x = fields[0].parse().unwrap();
                let z = fields[1].parse().unwrap();
                let plan = locator.village_plan(x, z).unwrap();
                counts[plan.valid() as usize] += 1;
                for (index, p) in plan.pieces.iter().enumerate() {
                    let tag = match p.kind {
                        Well => "awa",
                        Road => "awb",
                        Terrace => "avw",
                        Church => "avy",
                        Library => "avq",
                        Hut => "avx",
                        Butcher => "avv",
                        LargeFarm => "avr",
                        SmallFarm => "avs",
                        Smithy => "avz",
                        House => "awc",
                        Lamp => "avt",
                    };
                    let b = p.bounds;
                    let extra = match p.variant {
                        Variant::Standard => String::new(),
                        Variant::TerraceRoof(has) => format!(" {}", u8::from(has)),
                        Variant::HutInterior { raised, table } => {
                            format!(" {} {table}", u8::from(raised))
                        }
                        Variant::SmallField([a, b]) => format!(" {a} {b}"),
                        Variant::LargeField([a, b, c, d]) => format!(" {a} {b} {c} {d}"),
                    };
                    let actual = format!(
                        "{tag} {} {} {} {} {} {} {} {} {}{extra}",
                        p.depth,
                        p.orientation,
                        b.min_x,
                        b.min_y,
                        b.min_z,
                        b.max_x,
                        b.max_y,
                        b.max_z,
                        u8::from(p.desert)
                    );
                    assert_eq!(
                        actual,
                        lines.next().unwrap_or_default(),
                        "seed {seed} chunk {x} {z} piece {index}"
                    );
                }
                assert_eq!(plan.valid().to_string(), fields[2]);
                assert_eq!(plan.pieces.len().to_string(), fields[3]);
                assert!(lines.next().is_none());
            }
        }
        counts
    }
}
