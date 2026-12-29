//! Terrain-dependent village pieces. Each population pass owns its height state.
use super::super::{Bounds, Columns, Component, JavaRandom, Kind};
use super::{Building::*, Variant, VillagePlan};

/// A mutable copy of a village plan shared by adjacent population windows.
#[derive(Clone, Debug)]
pub struct VillageWorks {
    parts: Vec<Component>,
    bounds: Bounds,
}

impl VillagePlan {
    pub fn works(&self) -> Option<VillageWorks> {
        if !self.valid() {
            return None;
        }
        let parts = self
            .pieces
            .iter()
            .map(|p| Component {
                bounds: p.bounds,
                orientation: p.orientation,
                hpos: -1,
                witch_spawned: false,
                villagers_spawned: 0,
                kind: Kind::Village {
                    building: p.kind,
                    variant: p.variant,
                    desert: p.desert,
                },
            })
            .collect();
        let mut bounds = self.pieces[0].bounds;
        for piece in &self.pieces {
            let b = piece.bounds;
            bounds.min_x = bounds.min_x.min(b.min_x);
            bounds.max_x = bounds.max_x.max(b.max_x);
            bounds.min_z = bounds.min_z.min(b.min_z);
            bounds.max_z = bounds.max_z.max(b.max_z);
        }
        Some(VillageWorks { parts, bounds })
    }
}

impl VillageWorks {
    // A village suppresses lakes throughout its bounding rectangle, even
    // in the gaps between streets where no individual component intersects.
    pub(in crate::world::generator::structures) fn intersects(&self, clip: Bounds) -> bool {
        self.bounds.intersects(clip)
    }

    /// Apply one 16×16 population window with the standard eight-block offset.
    pub fn generate(&mut self, columns: &mut Columns, rng: &mut JavaRandom, cx: i32, cz: i32) {
        let clip = Bounds::chunk(cx, cz);
        for part in &mut self.parts {
            if part.bounds.intersects(clip) {
                part.generate(columns, rng, clip);
            }
        }
    }
}

impl Component {
    pub(super) fn clear_up(&self, c: &mut Columns, clip: Bounds, x: i32, y: i32, z: i32) {
        let (x, mut y, z) = (self.x(x, z), self.y(y), self.z(x, z));
        while y < 255 && clip.contains(x, y, z) && c.block(x, y, z).0 != 0 {
            c.set(x, y, z, 0, 0);
            y += 1;
        }
    }

    pub(in crate::world::generator::structures) fn village_piece(
        &mut self,
        c: &mut Columns,
        rng: &mut JavaRandom,
        clip: Bounds,
    ) -> bool {
        let Kind::Village {
            building,
            variant,
            desert,
        } = self.kind
        else {
            unreachable!()
        };
        if building == Road {
            let b = self.bounds;
            for x in b.min_x.max(clip.min_x)..=b.max_x.min(clip.max_x) {
                for z in b.min_z.max(clip.min_z)..=b.max_z.min(clip.max_z) {
                    let y = c.top_solid(x, z) - 1;
                    c.set(x, y, z, if desert { 24 } else { 13 }, 0);
                }
            }
            return true;
        }
        if !self.average_height(c, clip, if building == Well { -11 } else { 0 }) {
            return false;
        }
        match (building, variant) {
            (Hut | Terrace, _) => self.cottage(c, clip, desert, variant),
            (Church | Library | Butcher | House | Smithy, _) => {
                super::buildings::build(self, c, clip, desert, building, rng)
            }
            (Well, _) => self.well(c, clip),
            (Lamp, _) => self.lamp(c, clip),
            (SmallFarm, Variant::SmallField(crops)) => self.field(c, clip, rng, desert, &crops),
            (LargeFarm, Variant::LargeField(crops)) => self.field(c, clip, rng, desert, &crops),
            _ => unreachable!(),
        }
        let (u, v, professions): (i32, i32, &[i32]) = match building {
            Hut | Terrace => (1, 2, &[0]),
            Church => (2, 2, &[2]),
            Library => (2, 2, &[1]),
            Butcher => (4, 2, &[4, 0]),
            House => (4, 2, &[0, 0]),
            Smithy => (7, 1, &[3]),
            _ => return true,
        };
        while let Some(&profession) = professions.get(self.villagers_spawned as usize) {
            let u = u + self.villagers_spawned;
            let (x, y, z) = (self.x(u, v), self.y(1), self.z(u, v));
            if !clip.contains(x, y, z) {
                break;
            }
            super::resident::villager(c, x, y, z, profession);
            self.villagers_spawned += 1;
        }
        true
    }

    fn cottage(&self, c: &mut Columns, clip: Bounds, desert: bool, variant: Variant) {
        let stone = if desert { (24, 0) } else { (4, 0) };
        let logs = if desert { (24, 0) } else { (17, 0) };
        let boards = if desert { (24, 2) } else { (5, 0) };
        let terrace = matches!(variant, Variant::TerraceRoof(_));
        let end = if terrace { 4 } else { 3 };
        let entry = end - 2;
        self.fill(c, clip, [0, 0, 0], [end, 0, 4], stone);
        if !terrace {
            self.fill(c, clip, [1, 1, 1], [3, 5, 4], (0, 0));
            self.fill(c, clip, [1, 0, 1], [2, 0, 3], (3, 0));
        } else {
            self.fill(c, clip, [1, 1, 1], [3, 3, 3], (0, 0));
        }
        for x in [0, end] {
            for z in [0, 4] {
                self.fill(
                    c,
                    clip,
                    [x, 1, z],
                    [x, 3, z],
                    if terrace { stone } else { logs },
                );
            }
            self.fill(c, clip, [x, 1, 1], [x, 3, 3], boards);
            self.set(c, clip, [x, 2, 2], (102, 0));
            self.fill(c, clip, [x, 4, 1], [x, 4, 3], logs);
        }
        for z in [0, 4] {
            if terrace && z == 0 {
                for x in [1, 3] {
                    self.fill(c, clip, [x, 1, 0], [x, 3, 0], boards);
                }
                self.set(c, clip, [2, 3, 0], boards);
            } else {
                self.fill(c, clip, [1, 1, z], [end - 1, 3, z], boards);
            }
            let inset = if terrace { 0 } else { 1 };
            self.fill(c, clip, [inset, 4, z], [end - inset, 4, z], logs);
        }
        match variant {
            Variant::TerraceRoof(fenced) => {
                self.fill(c, clip, [1, 4, 1], [3, 4, 3], boards);
                self.set(c, clip, [2, 2, 4], (102, 0));
                if fenced {
                    for side in [0, 4] {
                        self.fill(c, clip, [0, 5, side], [4, 5, side], (85, 0));
                        self.fill(c, clip, [side, 5, 1], [side, 5, 3], (85, 0));
                    }
                    let face = [2, 5, 3, 4][self.orientation as usize];
                    self.fill(c, clip, [3, 1, 3], [3, 4, 3], (65, face));
                }
                let face = [3, 2, 4, 1][self.orientation as usize];
                self.set(c, clip, [2, 3, 1], (50, face));
                // Java leaves the terrace entrance untouched.
            }
            Variant::HutInterior { raised, table } => {
                let roof = if raised { 4 } else { 5 };
                self.fill(c, clip, [1, roof, 1], [2, roof, 3], logs);
                if table > 0 {
                    self.set(c, clip, [table, 1, 3], (85, 0));
                    self.set(c, clip, [table, 2, 3], (72, 0));
                }
                let face = [1, 2, 1, 0][self.orientation as usize];
                self.set(c, clip, [entry, 1, 0], (64, face));
                self.set(c, clip, [entry, 2, 0], (64, 8));
            }
            _ => unreachable!(),
        }
        let (x, y, z) = (self.x(entry, -1), self.y(0), self.z(entry, -1));
        if clip.contains(x, y, z) && c.block(x, y, z).0 == 0 && c.block(x, y - 1, z).0 != 0 {
            c.set(x, y, z, if desert { 128 } else { 67 }, self.stairs_meta(3));
        }
        for z in 0..5 {
            for x in 0..=end {
                self.clear_up(c, clip, x, 6, z);
                self.downfill(c, clip, [x, -1, z], stone);
            }
        }
    }
    fn well(&self, c: &mut Columns, clip: Bounds) {
        self.fill(c, clip, [1, 0, 1], [4, 12, 4], (4, 0));
        self.fill(c, clip, [2, 1, 2], [3, 11, 3], (8, 0));
        self.fill(c, clip, [2, 12, 2], [3, 12, 3], (0, 0));
        for x in [1, 4] {
            for z in [1, 4] {
                self.fill(c, clip, [x, 13, z], [x, 14, z], (85, 0));
            }
        }
        self.fill(c, clip, [1, 15, 1], [4, 15, 4], (4, 0));
        for z in 0..6 {
            for x in 0..6 {
                if x == 0 || x == 5 || z == 0 || z == 5 {
                    self.set(c, clip, [x, 11, z], (13, 0));
                    self.clear_up(c, clip, x, 12, z);
                }
            }
        }
    }

    fn field(
        &self,
        c: &mut Columns,
        clip: Bounds,
        rng: &mut JavaRandom,
        desert: bool,
        crops: &[u8],
    ) {
        let width = crops.len() as i32 * 3 + 1;
        self.fill(c, clip, [0, 1, 0], [width - 1, 4, 8], (0, 0));
        for z in 0..9 {
            for x in 0..width {
                let id = if z == 0 || z == 8 || x % 6 == 0 {
                    if desert { 24 } else { 17 }
                } else if x % 6 == 3 {
                    9
                } else {
                    60
                };
                self.set(c, clip, [x, 0, z], (id, 0));
            }
        }
        // Every intersecting window draws ages for the whole field before clipping.
        for z in 1..=7 {
            for (i, &crop) in crops.iter().enumerate() {
                for dx in [1, 2] {
                    let age = 2 + rng.next_int_below(6) as u8;
                    self.set(c, clip, [3 * i as i32 + dx, 1, z], (crop.into(), age));
                }
            }
        }
        for z in 0..9 {
            for x in 0..width {
                self.clear_up(c, clip, x, 4, z);
                self.downfill(c, clip, [x, -1, z], (3, 0));
            }
        }
    }

    fn lamp(&self, c: &mut Columns, clip: Bounds) {
        self.fill(c, clip, [0, 0, 0], [2, 3, 1], (0, 0));
        self.fill(c, clip, [1, 0, 0], [1, 2, 0], (85, 0));
        self.set(c, clip, [1, 3, 0], (35, 15));
        for (u, v) in [(0, 0), (1, 1), (2, 0), (1, -1)] {
            let (x, y, z) = (self.x(u, v), self.y(3), self.z(u, v));
            if !clip.contains(x, y, z) {
                continue;
            }
            let meta = match (x - self.x(1, 0), z - self.z(1, 0)) {
                (1, 0) => 1,
                (-1, 0) => 2,
                (0, 1) => 3,
                _ => 4,
            };
            c.set(x, y, z, 50, meta);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::generator::{Generator, oracle, ores, structures::StructureLocator};

    #[test]
    fn smithy_survives_reload_and_respects_map_features() {
        use crate::world::generator::populate::PopulationWorker;
        let mut worker = PopulationWorker::new(12345);
        let chunk = worker.generate(81, -81, true);
        assert_eq!(
            oracle::containers(&chunk, 81, -81),
            ["1307 70 -1285 2:264:1:0 8:308:1:0 13:257:1:0 19:267:1:0 24:265:2:0 26:260:1:0"]
        );
        for (x, y, z, id, meta) in [
            (11, 70, 11, 54, 4),
            (9, 71, 12, 61, 4),
            (9, 72, 12, 61, 4),
            (8, 74, 0, 161, 0),
        ] {
            let block = chunk.block(x, y, z).unwrap();
            assert_eq!((block.id, block.meta), (id, meta));
        }
        let plain = worker.generate(81, -81, false);
        assert_eq!(plain.block_id(11, 70, 11), 0);
        assert!(oracle::containers(&plain, 81, -81).is_empty());
    }

    #[test]
    fn desert_village_across_population_windows() {
        let seed = 12345;
        let generator = Generator::new(seed);
        let locator = StructureLocator::new(&generator);
        assert!(locator.village_plan(-74, -89).unwrap().works().is_none());
        let plan = locator.village_plan(81, -79).unwrap();
        let mut works = plan.works().unwrap();
        let mut columns = Columns::with_options(seed, false, true);
        for x in 78..=83 {
            for z in -82..=-77 {
                works.generate(&mut columns, &mut ores::decoration_random(seed, x, z), x, z);
            }
        }
        // Oracle1710 village 12345 79 -81 5 5 1. The well retains gravel in a desert.
        for (x, y, z, id, meta) in [
            (1298, 65, -1262, 13, 0),
            (1300, 55, -1260, 8, 0),
            (1302, 70, -1253, 35, 15),
            (1321, 71, -1288, 64, 2),
            (1319, 72, -1289, 102, 0),
            (1305, 67, -1275, 65, 4),
            (1303, 69, -1276, 50, 1),
            (1302, 71, -1278, 85, 0),
            (1265, 65, -1269, 59, 6),
            (1276, 65, -1269, 142, 3),
            (1326, 69, -1276, 141, 4),
        ] {
            assert_eq!(columns.block(x, y, z), (id, meta), "at {x} {y} {z}");
        }
        assert_eq!(plan.pieces[0].bounds.min_y, 64);
    }

    #[test]
    #[ignore]
    fn matches_village_works() {
        let path = std::env::var("FERRITE_ORACLE").unwrap();
        let data = std::fs::read(&path).unwrap();
        let seed = std::env::var("FERRITE_GEN_SEED").unwrap().parse().unwrap();
        let dump = oracle::parse(&data, seed).unwrap();
        assert_eq!(dump.mode, oracle::Mode::Village);
        assert!(dump.structures);
        let (cx, cz) = dump.origin;
        let (nx, nz) = dump.size;
        let generator = Generator::new(seed);
        let plan = StructureLocator::new(&generator)
            .village_plan(cx + nx / 2, cz + nz / 2)
            .unwrap();
        let mut works = plan.works().unwrap();
        let mut columns = Columns::with_options(seed, false, true);
        for x in cx - 2..cx + nx + 2 {
            for z in cz - 2..cz + nz + 2 {
                columns.generate(x, z);
            }
        }
        let mut trace = Vec::new();
        for x in cx - 1..cx + nx {
            for z in cz - 1..cz + nz {
                let mut rng = ores::decoration_random(seed, x, z);
                works.generate(&mut columns, &mut rng, x, z);
                trace.extend_from_slice(&rng.next_long().to_be_bytes());
            }
        }
        let mut chests = Vec::new();
        let mut villagers = Vec::new();
        let mut diffs = 0;
        assert_eq!(dump.records.len(), (nx * nz) as usize);
        for rec in dump.records {
            let chunk = &columns.chunks[&(rec.cx, rec.cz)];
            rec.assert_heights(chunk);
            assert_eq!(rec.biomes, chunk.biomes());
            villagers.extend(oracle::villagers(chunk, rec.cx, rec.cz));
            for i in 0..oracle::CELLS {
                let (x, y, z) = ((i / 4096) as i32, (i % 256) as i32, ((i / 256) % 16) as i32);
                let block = chunk.block(x, y, z).unwrap();
                if (block.id, block.meta) != (rec.id(i), rec.meta(i)) {
                    if diffs < 10 {
                        println!(
                            "{} {y} {} Java {}/{} Rust {}/{}",
                            x + rec.cx * 16,
                            z + rec.cz * 16,
                            rec.id(i),
                            rec.meta(i),
                            block.id,
                            block.meta
                        );
                    }
                    diffs += 1;
                }
            }
            chests.extend(oracle::containers(chunk, rec.cx, rec.cz));
        }
        let expected = std::fs::read_to_string(format!("{path}.chests")).unwrap();
        let mut expected: Vec<_> = expected.lines().collect();
        expected.sort();
        chests.sort();
        assert_eq!(chests, expected);
        let expected_villagers = std::fs::read_to_string(format!("{path}.villagers")).unwrap();
        let mut expected_villagers: Vec<_> = expected_villagers.lines().collect();
        expected_villagers.sort();
        villagers.sort();
        println!(
            "villagers: {} (expected {})",
            villagers.len(),
            expected_villagers.len()
        );
        assert_eq!(villagers, expected_villagers);
        assert_eq!(trace, std::fs::read(format!("{path}.rng")).unwrap());
        assert_eq!(diffs, 0);
    }
}
