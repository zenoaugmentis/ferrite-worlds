//! Local construction coordinates for the five larger village buildings.
//! Rotations, desert substitutions and terrain adjustments are shared below.
use super::super::{Bounds, Columns, Component, JavaRandom};
use super::Building;
use crate::world::generator::dungeons::{LootEntry, roll_inventory};

struct Builder<'a> {
    piece: &'a Component,
    columns: &'a mut Columns,
    clip: Bounds,
    desert: bool,
}

impl Builder<'_> {
    fn church(&mut self) {
        self.fill([1, 1, 1], [3, 3, 7], 0, 0);
        self.fill([1, 5, 1], [3, 9, 3], 0, 0);
        self.fill([1, 0, 0], [3, 0, 8], 4, 0);
        self.fill([1, 1, 0], [3, 10, 0], 4, 0);
        self.fill([0, 1, 1], [0, 10, 3], 4, 0);
        self.fill([4, 1, 1], [4, 10, 3], 4, 0);
        self.fill([0, 0, 4], [0, 4, 7], 4, 0);
        self.fill([4, 0, 4], [4, 4, 7], 4, 0);
        self.fill([1, 1, 8], [3, 4, 8], 4, 0);
        self.fill([1, 5, 4], [3, 10, 4], 4, 0);
        self.fill([1, 5, 5], [3, 5, 7], 4, 0);
        self.fill([0, 9, 0], [4, 9, 4], 4, 0);
        self.fill([0, 4, 0], [4, 4, 4], 4, 0);
        self.put([0, 11, 2], 4, 0);
        self.put([4, 11, 2], 4, 0);
        self.put([2, 11, 0], 4, 0);
        self.put([2, 11, 4], 4, 0);
        self.fill([1, 1, 6], [1, 1, 7], 4, 0);
        self.put([2, 1, 7], 4, 0);
        self.fill([3, 1, 6], [3, 1, 7], 4, 0);
        self.put([1, 1, 5], 67, 3);
        self.put([2, 1, 6], 67, 3);
        self.put([3, 1, 5], 67, 3);
        self.put([1, 2, 7], 67, 1);
        self.put([3, 2, 7], 67, 0);
        self.fill([0, 2, 2], [0, 3, 2], 102, 0);
        self.fill([4, 2, 2], [4, 3, 2], 102, 0);
        self.fill([0, 6, 2], [0, 7, 2], 102, 0);
        self.fill([4, 6, 2], [4, 7, 2], 102, 0);
        self.fill([2, 6, 0], [2, 7, 0], 102, 0);
        self.fill([2, 6, 4], [2, 7, 4], 102, 0);
        self.put([0, 3, 6], 102, 0);
        self.put([4, 3, 6], 102, 0);
        self.put([2, 3, 8], 102, 0);
        self.put([2, 4, 7], 50, 0);
        self.put([1, 4, 6], 50, 0);
        self.put([3, 4, 6], 50, 0);
        self.put([2, 4, 5], 50, 0);
        self.fill([3, 1, 3], [3, 9, 3], 65, 4);
        self.fill([2, 1, 0], [2, 2, 0], 0, 0);
        self.door([2, 1, 0]);
        self.step(2);
        self.foundation(5, 9, 12, false);
    }
    fn library(&mut self) {
        self.fill([1, 1, 1], [7, 5, 4], 0, 0);
        self.fill([0, 0, 0], [8, 0, 5], 4, 0);
        self.fill([0, 5, 0], [8, 5, 5], 4, 0);
        self.fill([0, 6, 1], [8, 6, 4], 4, 0);
        self.fill([0, 7, 2], [8, 7, 3], 4, 0);
        self.roof(5, false);
        self.fill([0, 1, 0], [0, 1, 5], 4, 0);
        self.fill([1, 1, 5], [8, 1, 5], 4, 0);
        self.fill([8, 1, 0], [8, 1, 4], 4, 0);
        self.fill([2, 1, 0], [7, 1, 0], 4, 0);
        self.fill([0, 2, 0], [0, 4, 0], 4, 0);
        self.fill([0, 2, 5], [0, 4, 5], 4, 0);
        self.fill([8, 2, 5], [8, 4, 5], 4, 0);
        self.fill([8, 2, 0], [8, 4, 0], 4, 0);
        self.fill([0, 2, 1], [0, 4, 4], 5, 0);
        self.fill([1, 2, 5], [7, 4, 5], 5, 0);
        self.fill([8, 2, 1], [8, 4, 4], 5, 0);
        self.fill([1, 2, 0], [7, 4, 0], 5, 0);
        self.fill([4, 2, 0], [6, 2, 0], 102, 0);
        self.fill([4, 3, 0], [6, 3, 0], 102, 0);
        self.fill([0, 2, 2], [0, 2, 3], 102, 0);
        self.fill([0, 3, 2], [0, 3, 3], 102, 0);
        self.fill([8, 2, 2], [8, 2, 3], 102, 0);
        self.fill([8, 3, 2], [8, 3, 3], 102, 0);
        self.fill([2, 2, 5], [3, 2, 5], 102, 0);
        self.fill([5, 2, 5], [6, 2, 5], 102, 0);
        self.fill([1, 4, 1], [7, 4, 1], 5, 0);
        self.fill([1, 4, 4], [7, 4, 4], 5, 0);
        self.fill([1, 3, 4], [7, 3, 4], 47, 0);
        self.put([7, 1, 4], 5, 0);
        self.put([7, 1, 3], 53, 0);
        self.put([6, 1, 4], 53, 3);
        self.put([5, 1, 4], 53, 3);
        self.put([4, 1, 4], 53, 3);
        self.put([3, 1, 4], 53, 3);
        self.put([6, 1, 3], 85, 0);
        self.put([6, 2, 3], 72, 0);
        self.put([4, 1, 3], 85, 0);
        self.put([4, 2, 3], 72, 0);
        self.put([7, 1, 1], 58, 0);
        self.fill([1, 1, 0], [1, 2, 0], 0, 0);
        self.door([1, 1, 0]);
        self.step(1);
        self.foundation(9, 6, 9, false);
    }
    fn butcher(&mut self) {
        self.fill([1, 1, 1], [7, 4, 4], 0, 0);
        self.fill([2, 1, 6], [8, 4, 10], 0, 0);
        self.fill([2, 0, 6], [8, 0, 10], 3, 0);
        self.put([6, 0, 6], 4, 0);
        self.fill([2, 1, 6], [2, 1, 10], 85, 0);
        self.fill([8, 1, 6], [8, 1, 10], 85, 0);
        self.fill([3, 1, 10], [7, 1, 10], 85, 0);
        self.fill([1, 0, 1], [7, 0, 4], 5, 0);
        self.fill([0, 0, 0], [0, 3, 5], 4, 0);
        self.fill([8, 0, 0], [8, 3, 5], 4, 0);
        self.fill([1, 0, 0], [7, 1, 0], 4, 0);
        self.fill([1, 0, 5], [7, 1, 5], 4, 0);
        self.fill([1, 2, 0], [7, 3, 0], 5, 0);
        self.fill([1, 2, 5], [7, 3, 5], 5, 0);
        self.fill([0, 4, 1], [8, 4, 1], 5, 0);
        self.fill([0, 4, 4], [8, 4, 4], 5, 0);
        self.fill([0, 5, 2], [8, 5, 3], 5, 0);
        self.fill([0, 4, 2], [0, 4, 3], 5, 0);
        self.fill([8, 4, 2], [8, 4, 3], 5, 0);
        self.roof(3, false);
        self.put([0, 2, 1], 17, 0);
        self.put([0, 2, 4], 17, 0);
        self.put([8, 2, 1], 17, 0);
        self.put([8, 2, 4], 17, 0);
        self.fill([0, 2, 2], [0, 2, 3], 102, 0);
        self.fill([8, 2, 2], [8, 2, 3], 102, 0);
        self.fill([2, 2, 5], [3, 2, 5], 102, 0);
        self.put([5, 2, 0], 102, 0);
        self.put([6, 2, 5], 102, 0);
        self.put([2, 1, 3], 85, 0);
        self.put([2, 2, 3], 72, 0);
        self.put([1, 1, 4], 5, 0);
        self.put([2, 1, 4], 53, 3);
        self.put([1, 1, 3], 53, 1);
        self.fill([5, 0, 1], [7, 0, 3], 43, 0);
        self.fill([6, 1, 1], [6, 1, 2], 43, 0);
        self.fill([2, 1, 0], [2, 2, 0], 0, 0);
        self.put([2, 3, 1], 50, 0);
        self.door([2, 1, 0]);
        self.step(2);
        self.fill([6, 1, 5], [6, 2, 5], 0, 0);
        self.put([6, 3, 4], 50, 0);
        self.door([6, 1, 5]);
        self.foundation(9, 5, 7, false);
    }
    fn smithy(&mut self, rng: &mut JavaRandom) {
        self.fill([0, 1, 0], [9, 4, 6], 0, 0);
        self.fill([0, 0, 0], [9, 0, 6], 4, 0);
        self.fill([0, 4, 0], [9, 4, 6], 4, 0);
        self.fill([0, 5, 0], [9, 5, 6], 44, 0);
        self.fill([1, 5, 1], [8, 5, 5], 0, 0);
        self.fill([1, 1, 0], [2, 3, 0], 5, 0);
        self.fill([0, 1, 0], [0, 4, 0], 17, 0);
        self.fill([3, 1, 0], [3, 4, 0], 17, 0);
        self.fill([0, 1, 6], [0, 4, 6], 17, 0);
        self.put([3, 3, 1], 5, 0);
        self.fill([3, 1, 2], [3, 3, 2], 5, 0);
        self.fill([4, 1, 3], [5, 3, 3], 5, 0);
        self.fill([0, 1, 1], [0, 3, 5], 5, 0);
        self.fill([1, 1, 6], [5, 3, 6], 5, 0);
        self.fill([5, 1, 0], [5, 3, 0], 85, 0);
        self.fill([9, 1, 0], [9, 3, 0], 85, 0);
        self.fill([6, 1, 4], [9, 4, 6], 4, 0);
        self.fill([7, 1, 5], [8, 1, 5], 10, 0);
        self.put([9, 2, 5], 101, 0);
        self.put([9, 2, 4], 101, 0);
        self.fill([7, 2, 4], [8, 2, 5], 0, 0);
        self.put([6, 1, 3], 4, 0);
        self.put([6, 2, 3], 61, 0);
        self.put([6, 3, 3], 61, 0);
        self.put([8, 1, 1], 43, 0);
        self.put([0, 2, 2], 102, 0);
        self.put([0, 2, 4], 102, 0);
        self.put([2, 2, 6], 102, 0);
        self.put([4, 2, 6], 102, 0);
        self.put([2, 1, 4], 85, 0);
        self.put([2, 2, 4], 72, 0);
        self.put([1, 1, 5], 5, 0);
        self.put([2, 1, 5], 53, 3);
        self.put([1, 1, 4], 53, 1);
        self.chest(rng);
        self.step(6);
        self.step(7);
        self.step(8);
        self.foundation(10, 7, 6, false);
    }
    fn house(&mut self) {
        self.fill([1, 1, 1], [7, 4, 4], 0, 0);
        self.fill([2, 1, 6], [8, 4, 10], 0, 0);
        self.fill([2, 0, 5], [8, 0, 10], 5, 0);
        self.fill([1, 0, 1], [7, 0, 4], 5, 0);
        self.fill([0, 0, 0], [0, 3, 5], 4, 0);
        self.fill([8, 0, 0], [8, 3, 10], 4, 0);
        self.fill([1, 0, 0], [7, 2, 0], 4, 0);
        self.fill([1, 0, 5], [2, 1, 5], 4, 0);
        self.fill([2, 0, 6], [2, 3, 10], 4, 0);
        self.fill([3, 0, 10], [7, 3, 10], 4, 0);
        self.fill([1, 2, 0], [7, 3, 0], 5, 0);
        self.fill([1, 2, 5], [2, 3, 5], 5, 0);
        self.fill([0, 4, 1], [8, 4, 1], 5, 0);
        self.fill([0, 4, 4], [3, 4, 4], 5, 0);
        self.fill([0, 5, 2], [8, 5, 3], 5, 0);
        self.fill([0, 4, 2], [0, 4, 3], 5, 0);
        self.fill([8, 4, 2], [8, 4, 4], 5, 0);
        self.roof(3, true);
        self.fill([3, 4, 5], [3, 4, 10], 5, 0);
        self.fill([7, 4, 2], [7, 4, 10], 5, 0);
        self.fill([4, 5, 4], [4, 5, 10], 5, 0);
        self.fill([6, 5, 4], [6, 5, 10], 5, 0);
        self.fill([5, 6, 3], [5, 6, 10], 5, 0);
        self.put([4, 6, 3], 5, 0);
        self.fill([4, 6, 4], [4, 6, 10], 53, 0);
        self.put([3, 5, 4], 5, 0);
        self.fill([3, 5, 5], [3, 5, 10], 53, 0);
        self.put([2, 4, 5], 5, 0);
        self.fill([2, 4, 6], [2, 4, 10], 53, 0);
        self.put([1, 3, 6], 5, 0);
        self.fill([1, 3, 7], [1, 3, 10], 53, 0);
        self.put([6, 6, 3], 5, 0);
        self.put([7, 5, 4], 5, 0);
        self.fill([6, 6, 4], [6, 6, 10], 53, 1);
        self.fill([7, 5, 5], [7, 5, 10], 53, 1);
        self.fill([8, 4, 5], [8, 4, 10], 53, 1);
        self.put([0, 2, 1], 17, 0);
        self.put([0, 2, 4], 17, 0);
        self.fill([0, 2, 2], [0, 2, 3], 102, 0);
        self.put([4, 2, 0], 17, 0);
        self.put([5, 2, 0], 102, 0);
        self.put([6, 2, 0], 17, 0);
        self.put([8, 2, 1], 17, 0);
        self.fill([8, 2, 2], [8, 2, 3], 102, 0);
        self.put([8, 2, 4], 17, 0);
        self.put([8, 2, 5], 5, 0);
        self.put([8, 2, 6], 17, 0);
        self.fill([8, 2, 7], [8, 2, 8], 102, 0);
        self.put([8, 2, 9], 17, 0);
        self.put([2, 2, 6], 17, 0);
        self.fill([2, 2, 7], [2, 2, 8], 102, 0);
        self.put([2, 2, 9], 17, 0);
        self.put([4, 4, 10], 17, 0);
        self.put([5, 4, 10], 102, 0);
        self.put([6, 4, 10], 17, 0);
        self.put([5, 5, 10], 5, 0);
        self.fill([2, 1, 0], [2, 2, 0], 0, 0);
        self.put([2, 3, 1], 50, 0);
        self.door([2, 1, 0]);
        self.fill([1, 0, -1], [3, 2, -1], 0, 0);
        self.step(2);
        self.foundation(9, 11, 7, true);
    }

    fn roof(&mut self, base: i32, wing: bool) {
        for row in 0..4 {
            for x in 0..9 {
                self.put([x, base + row, row - 1], 53, 3);
                // Leave an opening for the roof of the perpendicular wing.
                let opening = match row {
                    0 => x >= 2,
                    1 => x >= 4,
                    2 => x == 5,
                    _ => false,
                };
                if !wing || !opening {
                    self.put([x, base + row, 6 - row], 53, 2);
                }
            }
        }
    }

    fn material(&self, id: u16, meta: u8) -> (u16, u8) {
        let rotated = match id {
            53 | 67 => self.piece.stairs_meta(meta),
            65 if self.piece.orientation % 2 == 1 => 2,
            _ => meta,
        };
        if self.desert {
            match id {
                4 | 17 => (24, 0),
                5 => (24, 2),
                53 | 67 => (128, rotated),
                _ => (id, rotated),
            }
        } else {
            (id, rotated)
        }
    }

    fn fill(&mut self, lo: [i32; 3], hi: [i32; 3], id: u16, meta: u8) {
        let block = self.material(id, meta);
        self.piece.fill(self.columns, self.clip, lo, hi, block);
    }

    fn put(&mut self, pos: [i32; 3], id: u16, meta: u8) {
        let p = self.piece;
        let [u, h, v] = pos;
        let (x, y, z) = (p.x(u, v), p.y(h), p.z(u, v));
        if !self.clip.contains(x, y, z) {
            return;
        }
        let (id, mut meta) = self.material(id, meta);
        if id == 50 {
            meta = 0;
            for (dx, dz, side) in [(-1, 0, 1), (1, 0, 2), (0, -1, 3), (0, 1, 4), (0, 0, 5)] {
                let b = self
                    .columns
                    .block(x + dx, y - i32::from(side == 5), z + dz)
                    .0;
                if matches!(b, 1..=5 | 12 | 13 | 17 | 24 | 35 | 43 | 47 | 58 | 61) {
                    meta = side;
                    break;
                }
            }
            if meta == 0 {
                return;
            }
        }
        if id == 61 {
            meta = self.facing(x, y, z);
        }
        self.columns.set(x, y, z, id, meta);
    }

    fn door(&mut self, [x, y, z]: [i32; 3]) {
        self.put([x, y, z], 64, [1, 2, 1, 0][self.piece.orientation as usize]);
        self.put([x, y + 1, z], 64, 8);
    }

    fn step(&mut self, u: i32) {
        let p = self.piece;
        let (x, y, z) = (p.x(u, -1), p.y(0), p.z(u, -1));
        if self.clip.contains(x, y, z)
            && self.columns.block(x, y, z).0 == 0
            && self.columns.block(x, y - 1, z).0 != 0
        {
            self.put([u, 0, -1], 67, 3);
        }
    }

    fn foundation(&mut self, width: i32, length: i32, height: i32, wing: bool) {
        let stone = self.material(4, 0);
        for z in 0..length {
            let start = if wing && z >= 5 { 2 } else { 0 };
            for x in start..width {
                self.piece.clear_up(self.columns, self.clip, x, height, z);
                self.piece
                    .downfill(self.columns, self.clip, [x, -1, z], stone);
            }
        }
    }

    // In a corner the east/west wall takes precedence.
    fn facing(&mut self, x: i32, y: i32, z: i32) -> u8 {
        let mut solid = |dx, dz| {
            crate::world::blocks::info(self.columns.block(x + dx, y, z + dz).0)
                .is_some_and(|b| b.opaque_cube)
        };
        match (solid(-1, 0), solid(1, 0), solid(0, -1), solid(0, 1)) {
            (true, false, _, _) => 5,
            (false, true, _, _) => 4,
            (_, _, false, true) => 2,
            _ => 3,
        }
    }

    fn chest(&mut self, rng: &mut JavaRandom) {
        const LOOT: [LootEntry; 17] = [
            (264, 0, 1, 3, 3),
            (265, 0, 1, 5, 10),
            (266, 0, 1, 3, 5),
            (297, 0, 1, 3, 15),
            (260, 0, 1, 3, 15),
            (257, 0, 1, 1, 5),
            (267, 0, 1, 1, 5),
            (307, 0, 1, 1, 5),
            (306, 0, 1, 1, 5),
            (308, 0, 1, 1, 5),
            (309, 0, 1, 1, 5),
            (49, 0, 3, 7, 5),
            (6, 0, 3, 7, 5),
            (329, 0, 1, 1, 3),
            (417, 0, 1, 1, 1),
            (418, 0, 1, 1, 1),
            (419, 0, 1, 1, 1),
        ];
        let p = self.piece;
        let (x, y, z) = (p.x(5, 5), p.y(1), p.z(5, 5));
        if !self.clip.contains(x, y, z) || self.columns.block(x, y, z).0 == 54 {
            return;
        }
        let picks = 3 + rng.next_int_below(6);
        let facing = self.facing(x, y, z);
        self.columns.set(x, y, z, 54, facing);
        let items = roll_inventory(rng, &(0, Vec::new()), picks, &LOOT);
        self.columns
            .store_tile(x, y, z, "Chest", [("Items", fastnbt::Value::List(items))]);
    }
}

pub(super) fn build(
    piece: &Component,
    columns: &mut Columns,
    clip: Bounds,
    desert: bool,
    kind: Building,
    rng: &mut JavaRandom,
) {
    let mut b = Builder {
        piece,
        columns,
        clip,
        desert,
    };
    match kind {
        Building::Church => b.church(),
        Building::Library => b.library(),
        Building::House => b.house(),
        Building::Butcher => b.butcher(),
        Building::Smithy => b.smithy(rng),
        _ => unreachable!(),
    }
}
