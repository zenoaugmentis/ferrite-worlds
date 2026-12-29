//! Abandoned mine layout. Each accepted piece grows its children before
//! its siblings are considered. Collisions and RNG draws depend on this order.
use super::{Bounds, Columns, JavaRandom, is_liquid, start_random};
use crate::world::blocks;

pub(super) fn candidate(seed: i64, factors: [i64; 2], x: i32, z: i32) -> Option<JavaRandom> {
    let mut r = start_random(seed, factors, x, z);
    (r.next_double() < 0.004
        && (r.next_int_below(80) as u32) < x.unsigned_abs().max(z.unsigned_abs()))
    .then_some(r)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MineShape {
    Room,
    Corridor { rails: bool, spiders: bool },
    Crossing,
    Stairs,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Dir {
    North,
    South,
    West,
    East,
}
use Dir::*;
#[derive(Clone, Copy, Debug)]
pub struct MinePart {
    pub bounds: Bounds,
    pub shape: MineShape,
    pub depth: i32,
    dir: Dir,
    spawned: bool,
}
#[derive(Clone, Debug)]
pub struct Mine {
    pub parts: Vec<MinePart>,
    entrances: Vec<Bounds>,
}

impl Mine {
    pub fn at(seed: i64, x: i32, z: i32) -> Option<Self> {
        let mut r = JavaRandom::new(seed);
        let mut rng = candidate(seed, [r.next_long(), r.next_long()], x, z)?;
        Some(Self::build(&mut rng, x, z))
    }

    pub(super) fn build(r: &mut JavaRandom, cx: i32, cz: i32) -> Self {
        let (x, z) = (cx * 16 + 2, cz * 16 + 2);
        let room = Bounds::new(
            x,
            50,
            z,
            x + 7 + r.next_int_below(6),
            54 + r.next_int_below(6),
            z + 7 + r.next_int_below(6),
        );
        let mut mine = Self {
            parts: vec![MinePart {
                bounds: room,
                shape: MineShape::Room,
                depth: 0,
                dir: North,
                spawned: false,
            }],
            entrances: vec![],
        };
        for dir in [North, South, West, East] {
            let width = if matches!(dir, North | South) {
                room.max_x - x + 1
            } else {
                room.max_z - z + 1
            };
            let mut offset = 0;
            while offset < width {
                offset += r.next_int_below(width);
                if offset + 3 > width {
                    break;
                }
                let y = room.min_y + 1 + r.next_int_below((room.max_y - room.min_y - 3).max(1));
                let (xx, zz) = match dir {
                    North => (x + offset, z - 1),
                    South => (x + offset, room.max_z + 1),
                    West => (x - 1, z + offset),
                    East => (room.max_x + 1, z + offset),
                };
                if let Some(mut door) = mine.branch(r, [xx, y, zz], dir, 0) {
                    match dir {
                        North => {
                            door.min_z = z;
                            door.max_z = z + 1;
                        }
                        South => {
                            door.min_z = room.max_z - 1;
                            door.max_z = room.max_z;
                        }
                        West => {
                            door.min_x = x;
                            door.max_x = x + 1;
                        }
                        East => {
                            door.min_x = room.max_x - 1;
                            door.max_x = room.max_x;
                        }
                    }
                    mine.entrances.push(door);
                }
                offset += 4;
            }
        }
        let bottom = mine.parts.iter().map(|p| p.bounds.min_y).min().unwrap();
        let top = mine.parts.iter().map(|p| p.bounds.max_y).max().unwrap();
        let mut target = top - bottom + 2;
        if target < 53 {
            target += r.next_int_below(53 - target);
        }
        // Only component boxes move in 1.7.10. Room door cutouts retain
        // their original Y coordinates after the final vertical offset.
        for b in mine.parts.iter_mut().map(|p| &mut p.bounds) {
            b.offset(0, target - top, 0);
        }
        mine
    }

    fn branch(
        &mut self,
        r: &mut JavaRandom,
        [x, y, z]: [i32; 3],
        dir: Dir,
        parent: i32,
    ) -> Option<Bounds> {
        let root = self.parts[0].bounds;
        if parent > 8 || x.abs_diff(root.min_x) > 80 || z.abs_diff(root.min_z) > 80 {
            return None;
        }
        let free = |b: Bounds| !self.parts.iter().any(|p| p.bounds.intersects(b));
        let tunnel = |length: i32, drop: i32| match dir {
            North => Bounds::new(x, y - drop, z - length + 1, x + 2, y + 2, z),
            South => Bounds::new(x, y - drop, z, x + 2, y + 2, z + length - 1),
            West => Bounds::new(x - length + 1, y - drop, z, x, y + 2, z + 2),
            East => Bounds::new(x, y - drop, z, x + length - 1, y + 2, z + 2),
        };
        let (b, shape) = match r.next_int_below(100) {
            80.. => {
                let high = y + if r.next_int_below(4) == 0 { 6 } else { 2 };
                let (x0, z0) = match dir {
                    North => (x - 1, z - 4),
                    South => (x - 1, z),
                    West => (x - 4, z - 1),
                    East => (x, z - 1),
                };
                (
                    Bounds::new(x0, y, z0, x0 + 4, high, z0 + 4),
                    MineShape::Crossing,
                )
            }
            70..=79 => (tunnel(9, 5), MineShape::Stairs),
            _ => {
                let count = r.next_int_below(3) + 2;
                let b = (1..=count)
                    .rev()
                    .map(|i| tunnel(i * 5, 0))
                    .find(|&b| free(b))?;
                let rails = r.next_int_below(3) == 0;
                let spiders = !rails && r.next_int_below(23) == 0;
                (b, MineShape::Corridor { rails, spiders })
            }
        };
        if !free(b) {
            return None;
        }
        let depth = parent + 1;
        self.parts.push(MinePart {
            spawned: false,
            bounds: b,
            dir,
            depth,
            shape,
        });
        let (x, y, z) = (b.min_x, b.min_y, b.min_z);
        let (x1, z1) = (b.max_x, b.max_z);
        let exit = |d, level, inset| match d {
            North => [x + inset, level, z - 1],
            South => [x + inset, level, z1 + 1],
            West => [x - 1, level, z + inset],
            East => [x1 + 1, level, z + inset],
        };
        match shape {
            MineShape::Room => unreachable!(),
            MineShape::Stairs => {
                self.branch(r, exit(dir, y, 0), dir, depth);
            }
            MineShape::Crossing => {
                let lower = match dir {
                    North => [North, West, East],
                    South => [South, West, East],
                    West => [North, South, West],
                    East => [North, South, East],
                };
                for d in lower {
                    self.branch(r, exit(d, y, 1), d, depth);
                }
                if b.max_y - y > 2 {
                    for d in [North, West, East, South] {
                        if r.next_boolean() {
                            self.branch(r, exit(d, y + 4, 1), d, depth);
                        }
                    }
                }
            }
            MineShape::Corridor { .. } => {
                let turn = r.next_int_below(4);
                let level = y - 1 + r.next_int_below(3);
                let vertical = matches!(dir, North | South);
                let (start, end, sides) = if vertical {
                    (z, z1, [West, East])
                } else {
                    (x, x1, [North, South])
                };
                if turn < 2 {
                    self.branch(r, exit(dir, level, 0), dir, depth);
                } else {
                    let inset = if matches!(dir, South | East) {
                        end - start - 3
                    } else {
                        0
                    };
                    let d = sides[(turn - 2) as usize];
                    self.branch(r, exit(d, level, inset), d, depth);
                }
                if depth < 8 {
                    for pos in (start + 3..=end - 3).step_by(5) {
                        let roll = r.next_int_below(5);
                        if roll < 2 {
                            let d = sides[roll as usize];
                            self.branch(r, exit(d, y, pos - start), d, depth + 1);
                        }
                    }
                }
            }
        }
        Some(b)
    }
}

impl Mine {
    pub(super) fn place(
        &mut self,
        columns: &mut Columns,
        rng: &mut JavaRandom,
        clip: Bounds,
    ) -> bool {
        let mut placed = false;
        self.parts.retain_mut(|p| {
            if !p.bounds.intersects(clip) {
                return true;
            }
            if wet(columns, p.bounds, clip) {
                return false;
            }
            placed = true;
            let mut view = View { columns, clip };
            match p.shape {
                MineShape::Room => view.room(p.bounds, &self.entrances),
                MineShape::Crossing => view.crossing(p.bounds),
                MineShape::Stairs => view.stairs(p),
                MineShape::Corridor { rails, spiders } => view.corridor(p, rng, rails, spiders),
            }
            true
        });
        placed
    }
}

// Only the shell inside the current population square is inspected.
pub(super) fn wet(c: &mut Columns, b: Bounds, clip: Bounds) -> bool {
    let (x0, y0, z0) = (
        (b.min_x - 1).max(clip.min_x),
        (b.min_y - 1).max(clip.min_y),
        (b.min_z - 1).max(clip.min_z),
    );
    let (x1, y1, z1) = (
        (b.max_x + 1).min(clip.max_x),
        (b.max_y + 1).min(clip.max_y),
        (b.max_z + 1).min(clip.max_z),
    );
    for x in x0..=x1 {
        for z in z0..=z1 {
            if is_liquid(c.block(x, y0, z).0) || is_liquid(c.block(x, y1, z).0) {
                return true;
            }
        }
        for y in y0..=y1 {
            if is_liquid(c.block(x, y, z0).0) || is_liquid(c.block(x, y, z1).0) {
                return true;
            }
        }
    }
    for z in z0..=z1 {
        for y in y0..=y1 {
            if is_liquid(c.block(x0, y, z).0) || is_liquid(c.block(x1, y, z).0) {
                return true;
            }
        }
    }
    false
}

impl MinePart {
    fn pos(&self, dx: i32, dy: i32, dz: i32) -> [i32; 3] {
        let b = self.bounds;
        let (x, z) = match self.dir {
            North => (b.min_x + dx, b.max_z - dz),
            South => (b.min_x + dx, b.min_z + dz),
            West => (b.max_x - dz, b.min_z + dx),
            East => (b.min_x + dz, b.min_z + dx),
        };
        [x, b.min_y + dy, z]
    }
}

struct View<'a> {
    columns: &'a mut Columns,
    clip: Bounds,
}
impl View<'_> {
    fn block(&mut self, [x, y, z]: [i32; 3]) -> u16 {
        if self.clip.contains(x, y, z) {
            self.columns.block(x, y, z).0
        } else {
            0
        }
    }
    fn put(&mut self, [x, y, z]: [i32; 3], id: u16, meta: u8) {
        if self.clip.contains(x, y, z) {
            // The world runs block-added callbacks even for structure writes.
            let meta = if id == 50 {
                let wall = [(-1, 0), (1, 0), (0, -1), (0, 1)]
                    .into_iter()
                    .position(|(dx, dz)| {
                        blocks::info(self.columns.block(x + dx, y, z + dz).0)
                            .is_some_and(|b| b.opaque_cube)
                    });
                let below = self.columns.block(x, y - 1, z).0;
                if wall.is_none()
                    && !matches!(below, 20 | 85 | 113 | 139 | 95)
                    && !blocks::info(below).is_some_and(|b| b.opaque_cube)
                {
                    self.columns.set(x, y, z, 0, 0);
                    return;
                }
                wall.map_or(5, |i| i as u8 + 1)
            } else {
                meta
            };
            self.columns.set(x, y, z, id, meta);
            if id == 66 {
                self.connect_rail([x, y, z]);
            }
        }
    }

    // Direction indices are N,S,W,E. Opposite directions differ in bit 0.
    const DIRS: [(i32, i32); 4] = [(0, -1), (0, 1), (-1, 0), (1, 0)];

    fn ends(shape: u8) -> [usize; 2] {
        match shape {
            1..=3 => [2, 3],
            6 => [1, 3],
            7 => [1, 2],
            8 => [0, 2],
            9 => [0, 3],
            _ => [0, 1],
        }
    }

    fn adjacent_rail(&mut self, [x, y, z]: [i32; 3], direction: usize) -> Option<([i32; 3], u8)> {
        let (dx, dz) = Self::DIRS[direction];
        [y, y + 1, y - 1].into_iter().find_map(|height| {
            let (id, shape) = self.columns.block(x + dx, height, z + dz);
            (id == 66).then_some(([x + dx, height, z + dz], shape))
        })
    }

    // Only reciprocal connections occupy an endpoint. A newly placed rail
    // can join a dangling end, but cannot steal an established straight or bend.
    fn connected(&mut self, pos: [i32; 3], shape: u8) -> [bool; 4] {
        let mut active = [false; 4];
        for d in Self::ends(shape) {
            active[d] = self
                .adjacent_rail(pos, d)
                .is_some_and(|(_, other)| Self::ends(other).contains(&(d ^ 1)));
        }
        active
    }

    fn shape(&mut self, [x, y, z]: [i32; 3], [n, s, w, e]: [bool; 4]) -> u8 {
        // Unpowered ordinary rails resolve a simultaneous junction in this
        // order. A slope applies only to a straight section.
        match (n, s, w, e) {
            (_, true, _, true) => 6,
            (_, true, true, _) => 7,
            (true, _, _, true) => 9,
            (true, _, true, _) => 8,
            _ if w || e => {
                if self.columns.block(x - 1, y + 1, z).0 == 66 {
                    3
                } else if self.columns.block(x + 1, y + 1, z).0 == 66 {
                    2
                } else {
                    1
                }
            }
            _ if self.columns.block(x, y + 1, z + 1).0 == 66 => 5,
            _ if self.columns.block(x, y + 1, z - 1).0 == 66 => 4,
            _ => 0,
        }
    }

    fn connect_rail(&mut self, pos: [i32; 3]) {
        let available = std::array::from_fn(|d| {
            self.adjacent_rail(pos, d).is_some_and(|(next, shape)| {
                let links = self.connected(next, shape);
                links[d ^ 1] || links.iter().filter(|&&b| b).count() < 2
            })
        });
        let shape = self.shape(pos, available);
        let [x, y, z] = pos;
        self.columns.set(x, y, z, 66, shape);
        // Only the two chosen ends receive Java's neighbour callback.
        for d in Self::ends(shape) {
            if !available[d] {
                continue;
            }
            if let Some((next, old)) = self.adjacent_rail(pos, d) {
                let mut links = self.connected(next, old);
                links[d ^ 1] = true;
                let updated = self.shape(next, links);
                let [nx, ny, nz] = next;
                self.columns.set(nx, ny, nz, 66, updated);
            }
        }
    }
    fn room(&mut self, b: Bounds, entrances: &[Bounds]) {
        let rx = (b.max_x - b.min_x + 1) as f32 * 0.5;
        let rz = (b.max_z - b.min_z + 1) as f32 * 0.5;
        let roof = b.min_y + 4;
        for x in b.min_x..=b.max_x {
            for z in b.min_z..=b.max_z {
                let ground = [x, b.min_y, z];
                if self.block(ground) != 0 {
                    self.put(ground, 3, 0);
                }
                for y in b.min_y + 1..roof {
                    self.put([x, y, z], 0, 0);
                }
                let dx = (x as f32 - (b.min_x as f32 + rx)) / rx;
                let dz = (z as f32 - (b.min_z as f32 + rz)) / rz;
                for y in roof..=b.max_y {
                    let dy = (y - roof) as f32 / (b.max_y - roof + 1) as f32;
                    if dx * dx + dy * dy + dz * dz <= 1.05 {
                        self.put([x, y, z], 0, 0);
                    }
                }
            }
        }
        for door in entrances {
            for x in door.min_x..=door.max_x {
                for y in door.max_y - 2..=door.max_y {
                    for z in door.min_z..=door.max_z {
                        self.put([x, y, z], 0, 0);
                    }
                }
            }
        }
    }
    fn crossing(&mut self, b: Bounds) {
        for x in b.min_x..=b.max_x {
            for z in b.min_z..=b.max_z {
                let (dx, dz) = ((x - b.min_x - 2).abs(), (z - b.min_z - 2).abs());
                for y in b.min_y..=b.max_y {
                    if dx == 1 && dz == 1 {
                        self.put([x, y, z], 5, 0);
                    } else if (dx < 2 && dz < 2) || (y != b.min_y + 3 && (dx < 2 || dz < 2)) {
                        self.put([x, y, z], 0, 0);
                    }
                }
                let floor = [x, b.min_y - 1, z];
                if self.block(floor) == 0 {
                    self.put(floor, 5, 0);
                }
            }
        }
    }
    fn stairs(&mut self, p: &MinePart) {
        for z in 0..9 {
            let (lo, hi) = match z {
                0 | 1 => (5, 7),
                6 => (1, 3), // The bottom step keeps its stone floor.
                7 | 8 => (0, 2),
                _ => (6 - z, 9 - z),
            };
            for x in 0..3 {
                for y in lo..=hi {
                    self.put(p.pos(x, y, z), 0, 0);
                }
            }
        }
    }
    fn corridor(&mut self, p: &mut MinePart, r: &mut JavaRandom, rails: bool, spiders: bool) {
        let b = p.bounds;
        let len = 1 + (b.max_x - b.min_x).max(b.max_z - b.min_z);
        let rotated = u8::from(matches!(p.dir, East | West));
        for x in 0..3 {
            for z in 0..len {
                for y in 0..2 {
                    self.put(p.pos(x, y, z), 0, 0);
                }
                if r.next_float() <= 0.8 {
                    self.put(p.pos(x, 2, z), 0, 0);
                }
            }
        }
        if spiders {
            for y in 0..2 {
                for x in 0..3 {
                    for z in 0..len {
                        if r.next_float() <= 0.6 {
                            self.put(p.pos(x, y, z), 30, 0);
                        }
                    }
                }
            }
        }
        for z in (2..len).step_by(5) {
            for x in [0, 2] {
                for y in 0..2 {
                    self.put(p.pos(x, y, z), 85, 0);
                }
                self.put(p.pos(x, 2, z), 5, 0);
            }
            if r.next_int_below(4) != 0 {
                self.put(p.pos(1, 2, z), 5, 0);
            }
            for dz in [-1, 1, -2, 2] {
                for x in [0, 2] {
                    let chance = if dz == 1 || dz == -1 { 0.1 } else { 0.05 };
                    if r.next_float() < chance {
                        self.put(p.pos(x, 2, z + dz), 30, 0);
                    }
                }
            }
            for dz in [-1, 1] {
                if r.next_float() < 0.05 {
                    self.put(p.pos(1, 2, z + dz), 50, 0);
                }
            }
            for (dx, dz) in [(2, -1), (0, 1)] {
                if r.next_int_below(100) == 0 {
                    self.cart(r, p.pos(dx, 0, z + dz), rotated);
                }
            }
            if spiders && !p.spawned {
                let [x, y, z] = p.pos(1, 0, z - 1 + r.next_int_below(3));
                if self.clip.contains(x, y, z) {
                    self.columns.spawner(x, y, z, "CaveSpider");
                    p.spawned = true;
                }
            }
        }
        for x in 0..3 {
            for z in 0..len {
                let floor = p.pos(x, -1, z);
                if self.block(floor) == 0 {
                    self.put(floor, 5, 0);
                }
            }
        }
        if rails {
            for z in 0..len {
                let below = self.block(p.pos(1, -1, z));
                if blocks::info(below).is_some_and(|info| info.opaque_cube) && r.next_float() < 0.7
                {
                    self.put(p.pos(1, 0, z), 66, rotated);
                }
            }
        }
    }
    // Loot affects the shared population RNG even when the cart lies outside
    // this square. Only valid rail positions consume inventory draws.
    fn cart(&mut self, r: &mut JavaRandom, [x, y, z]: [i32; 3], rotated: u8) {
        use super::super::dungeons::{LootEntry, enchant_book, roll_inventory};
        use fastnbt::Value;
        use md5::{Digest, Md5};
        let book = enchant_book(r);
        let picks = 3 + r.next_int_below(4);
        if !self.clip.contains(x, y, z) || self.block([x, y, z]) != 0 {
            return;
        }
        self.put([x, y, z], 66, u8::from(r.next_boolean()) ^ rotated);
        const LOOT: [LootEntry; 14] = [
            (265, 0, 1, 5, 10),
            (266, 0, 1, 3, 5),
            (331, 0, 4, 9, 5),
            (351, 4, 4, 9, 5),
            (264, 0, 1, 2, 3),
            (263, 0, 3, 8, 10),
            (297, 0, 1, 3, 15),
            (257, 0, 1, 1, 1),
            (66, 0, 4, 8, 1),
            (362, 0, 2, 4, 10),
            (361, 0, 2, 4, 10),
            (329, 0, 1, 1, 3),
            (417, 0, 1, 1, 1),
            (403, 0, 1, 1, 1),
        ];
        let items = roll_inventory(r, &book, picks, &LOOT);
        // UUID v3, independent of the decoration stream and worker order.
        let name = format!(
            "ferrite:overworld:minecart_chest:{}:{x}:{y}:{z}",
            self.columns.seed
        );
        let mut uuid = Md5::digest(name.as_bytes());
        uuid[6] = uuid[6] & 0x0f | 0x30;
        uuid[8] = uuid[8] & 0x3f | 0x80;
        let pos = [x, y, z].map(|v| Value::Double(f64::from(v) + 0.5));
        let cart = Value::Compound(std::collections::HashMap::from([
            ("id".into(), Value::String("MinecartChest".into())),
            (
                "UUIDMost".into(),
                Value::Long(i64::from_be_bytes(uuid[..8].try_into().unwrap())),
            ),
            (
                "UUIDLeast".into(),
                Value::Long(i64::from_be_bytes(uuid[8..].try_into().unwrap())),
            ),
            ("Pos".into(), Value::List(pos.to_vec())),
            ("Motion".into(), Value::List(vec![Value::Double(0.0); 3])),
            ("Rotation".into(), Value::List(vec![Value::Float(0.0); 2])),
            ("FallDistance".into(), Value::Float(0.0)),
            ("Fire".into(), Value::Short(0)),
            ("Air".into(), Value::Short(300)),
            ("OnGround".into(), Value::Byte(0)),
            ("Dimension".into(), Value::Int(0)),
            ("Invulnerable".into(), Value::Byte(0)),
            ("PortalCooldown".into(), Value::Int(0)),
            ("Items".into(), Value::List(items)),
        ]));
        let chunk = self
            .columns
            .chunks
            .get_mut(&(x >> 4, z >> 4))
            .expect("rail loaded its chunk");
        let Some(Value::List(entities)) = chunk.level_rest.get_mut("Entities") else {
            unreachable!("generated chunks initialize Entities")
        };
        entities.push(cart);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rail_junctions_match_java_after_every_placement() {
        let fixture = include_str!("../../../../data/rails-1.7.10.txt");
        let mut columns = Columns::with_options(1, false, true);
        let mut view = View {
            columns: &mut columns,
            clip: Bounds::new(0, 0, 0, 15, 255, 15),
        };
        let mut cases = std::collections::HashSet::new();
        for row in fixture.lines() {
            let mut fields = row.split_whitespace();
            let order = fields.next().unwrap();
            let raised = fields.next().unwrap().parse::<usize>().unwrap();
            assert!(cases.insert((order, raised)));
            let mut positions = [
                [8, 160, 8],
                [8, 160, 7],
                [8, 160, 9],
                [7, 160, 8],
                [9, 160, 8],
            ];
            if raised != 0 {
                positions[raised][1] += 1;
            }
            for [x, y, z] in positions {
                view.put([x, 161, z], 0, 0);
                view.put([x, 160, z], 0, 0);
                view.put([x, y - 1, z], 1, 0);
            }
            for (step, digit) in order.bytes().enumerate() {
                let i = usize::from(digit - b'0');
                view.put(positions[i], 66, u8::from(i >= 3));
                let actual: String = positions
                    .iter()
                    .map(|&[x, y, z]| match view.columns.block(x, y, z) {
                        (66, shape) => char::from(b'0' + shape),
                        (0, _) => '-',
                        other => panic!("unexpected block {other:?}"),
                    })
                    .collect();
                assert_eq!(
                    actual,
                    fields.next().unwrap(),
                    "order={order}, raised={raised}, step={step}"
                );
            }
            assert!(fields.next().is_none());
        }
        assert_eq!(cases.len(), 120 * 5);
    }

    fn carts(chunk: &crate::world::Chunk, cx: i32, cz: i32) -> Vec<(String, i64, i64)> {
        use crate::world::{Chunk, Dimension, generator::oracle};
        use fastnbt::Value;
        use std::fmt::Write;
        let saved = Chunk::decode(&chunk.encode().unwrap(), Dimension::Overworld, cx, cz).unwrap();
        let Value::List(entities) = &saved.level_rest["Entities"] else {
            panic!()
        };
        let mut rows = Vec::new();
        for entity in entities {
            let Value::Compound(tag) = entity else {
                panic!()
            };
            if tag["id"] != Value::String("MinecartChest".into()) {
                continue;
            }
            let (Value::Long(most), Value::Long(least)) = (&tag["UUIDMost"], &tag["UUIDLeast"])
            else {
                panic!()
            };
            let (Value::List(pos), Value::List(items)) = (&tag["Pos"], &tag["Items"]) else {
                panic!()
            };
            let mut row = String::from("cart");
            for (i, v) in pos.iter().enumerate() {
                let Value::Double(n) = v else { panic!() };
                if i != 1 {
                    assert_eq!((*n / 16.0).floor() as i32, if i == 0 { cx } else { cz });
                }
                write!(row, " {n}").unwrap();
            }
            oracle::append_items(&mut row, items, true);
            rows.push((row, *most, *least));
        }
        rows
    }

    #[test]
    fn generated_cart_survives_reload_with_stable_identity() {
        use crate::world::generator::populate::isolated_chunk;
        let generate = || carts(&isolated_chunk(12345, 21, -4, true), 21, -4);
        let first = generate();
        assert_eq!(first.len(), 1);
        assert_eq!(
            first[0].0,
            "cart 337.5 22.5 -53.5 8:329:1:0 9:331:5:0 15:331:8:0 17:66:4:0 20:297:2:0 21:351:9:4"
        );
        assert_eq!(first, generate());
        assert!(carts(&isolated_chunk(12345, 21, -4, false), 21, -4).is_empty());
    }

    #[test]
    fn negative_chunk_layout_matches_reference() {
        assert!(Mine::at(12345, 0, 0).is_none());
        let mine = Mine::at(12345, -96, -65).unwrap();
        assert_eq!(mine.parts.len(), 158);
        assert_eq!(
            mine.parts[0].bounds,
            Bounds::new(-1534, 14, -1038, -1523, 23, -1030)
        );
        for (i, part) in mine.parts.iter().enumerate() {
            assert!(
                mine.parts[..i]
                    .iter()
                    .all(|other| !other.bounds.intersects(part.bounds))
            );
        }
    }

    #[test]
    #[ignore = "requires Oracle1710 mine"]
    fn matches_mine_blocks() {
        use crate::world::generator::{oracle, ores, structures::Structures};
        let path = std::env::var("FERRITE_ORACLE").unwrap();
        let data = std::fs::read(&path).unwrap();
        let seed = std::env::var("FERRITE_GEN_SEED").unwrap().parse().unwrap();
        let dump = oracle::parse(&data, seed).unwrap();
        assert_eq!(dump.mode, oracle::Mode::Mine);
        assert!(dump.structures);
        let trace = std::fs::read(format!("{path}.rng")).unwrap();
        let mut draws = trace.as_chunks::<8>().0.iter();
        let mut columns = Columns::with_options(seed, false, true);
        let mut starts = Structures::default();
        let (cx, cz) = dump.origin;
        let (nx, nz) = dump.size;
        assert_eq!(trace.len(), ((nx + 1) * (nz + 1) * 8) as usize);
        for x in cx - 2..cx + nx + 2 {
            for z in cz - 2..cz + nz + 2 {
                columns.generate(x, z);
                starts.prepare(seed, &columns.terrain, x, z);
            }
        }
        let mut rng_diffs = 0;
        for x in cx - 1..cx + nx {
            for z in cz - 1..cz + nz {
                let mut rng = ores::decoration_random(seed, x, z);
                for mine in starts.mines.values_mut() {
                    mine.place(&mut columns, &mut rng, Bounds::chunk(x, z));
                }
                let expected = i64::from_be_bytes(*draws.next().unwrap());
                if rng.next_long() != expected {
                    println!("rng mismatch {x} {z}");
                    rng_diffs += 1;
                }
            }
        }
        let mut rows = Vec::new();
        let mut ids = std::collections::HashSet::new();
        for (&(x, z), chunk) in &columns.chunks {
            for (row, most, least) in carts(chunk, x, z) {
                assert!(ids.insert((most, least)), "duplicate cart UUID");
                rows.push(row);
            }
        }
        rows.sort();
        let expected = std::fs::read_to_string(format!("{path}.carts")).unwrap();
        assert_eq!(rows, expected.lines().collect::<Vec<_>>());
        println!("{} minecart inventories matched", rows.len());
        let mut diffs = 0;
        let mut supports = 0;
        for rec in dump.records {
            let c = &columns.chunks[&(rec.cx, rec.cz)];
            rec.assert_heights(c);
            assert_eq!(rec.biomes, c.biomes());
            for i in 0..oracle::CELLS {
                let (x, y, z) = ((i / 4096) as i32, (i % 256) as i32, ((i / 256) % 16) as i32);
                let block = c.block(x, y, z).unwrap();
                if rec.id(i) == 85 {
                    supports += 1;
                }
                if (block.id, block.meta) != (rec.id(i), rec.meta(i)) {
                    if diffs < 10 {
                        println!(
                            "at {} {y} {} Java {}/{} Rust {}/{}",
                            rec.cx * 16 + x,
                            rec.cz * 16 + z,
                            rec.id(i),
                            rec.meta(i),
                            block.id,
                            block.meta
                        );
                    }
                    diffs += 1;
                }
            }
        }
        println!("{supports} support blocks, {diffs} differences, {rng_diffs} RNG differences");
        assert!(supports > 0);
        assert_eq!((diffs, rng_diffs), (0, 0));
    }

    #[test]
    #[ignore = "requires Oracle1710 mines"]
    fn java_mine_layouts() {
        let text = std::fs::read_to_string(std::env::var("FERRITE_MINE_LAYOUTS").unwrap()).unwrap();
        let mut seed = 0;
        let mut count = 0;
        let mut pieces = 0;
        let mut rows = text.lines();
        while let Some(header) = rows.next() {
            let row: Vec<_> = header.split_whitespace().collect();
            if row[0] == "seed" {
                seed = row[1].parse().unwrap();
                continue;
            }
            assert_eq!(row[0], "mine");
            let mine = Mine::at(seed, row[1].parse().unwrap(), row[2].parse().unwrap()).unwrap();
            let n: usize = row[3].parse().unwrap();
            assert_eq!(mine.parts.len(), n, "seed {seed} {header}");
            for (i, p) in mine.parts.iter().enumerate() {
                let name = match p.shape {
                    MineShape::Room => "room",
                    MineShape::Crossing => "crossing",
                    MineShape::Stairs => "stairs",
                    MineShape::Corridor { .. } => "corridor",
                };
                let b = p.bounds;
                let line = format!(
                    "{name} {} {} {} {} {} {} {}",
                    p.depth, b.min_x, b.min_y, b.min_z, b.max_x, b.max_y, b.max_z
                );
                assert_eq!(line, rows.next().unwrap(), "seed {seed} {header} piece {i}");
            }
            count += 1;
            pieces += n;
        }
        assert_eq!(count, 430);
        println!("{count} mines, {pieces} pieces");
    }
}
