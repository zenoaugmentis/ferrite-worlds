//! Jungle temples are populated one offset square at a time. Stone choice
//! consumes a draw even outside that square, unlike dispenser inventories.
use super::{Bounds, Columns, Component, JavaRandom};
use fastnbt::Value;

struct Temple<'a> {
    piece: &'a Component,
    columns: &'a mut Columns,
    rng: &'a mut JavaRandom,
    clip: Bounds,
}

pub(super) fn build(
    piece: &Component,
    columns: &mut Columns,
    rng: &mut JavaRandom,
    clip: Bounds,
    placed: &mut [bool; 2],
) {
    let mut t = Temple {
        piece,
        columns,
        rng,
        clip,
    };
    t.shell();
    t.stairs();
    t.basement();
    t.traps();
    t.chest([8, -3, 3], &mut placed[0]);
    t.puzzle();
    t.chest([9, -3, 10], &mut placed[1]);
}

impl Temple<'_> {
    fn put(&mut self, pos: [i32; 3], id: u16, meta: u8) {
        self.piece.set(self.columns, self.clip, pos, (id, meta));
    }
    fn stone(&mut self, [x0, y0, z0, x1, y1, z1]: [i32; 6]) {
        for y in y0..=y1 {
            for x in x0..=x1 {
                for z in z0..=z1 {
                    let id = if self.rng.next_float() < 0.4 { 4 } else { 48 };
                    self.put([x, y, z], id, 0);
                }
            }
        }
    }
    fn clear(&mut self, [x, y, z, a, b, c]: [i32; 6]) {
        self.piece
            .fill(self.columns, self.clip, [x, y, z], [a, b, c], (0, 0));
    }
    fn stair(&mut self, pos: [i32; 3], dir: u8) {
        self.put(pos, 67, self.piece.stairs_meta(dir));
    }
    fn shell(&mut self) {
        // Foundation, lower and upper walls, intermediate floors and roof.
        for region in [
            [0, -4, 0, 11, 0, 14],
            [2, 1, 2, 9, 2, 2],
            [2, 1, 12, 9, 2, 12],
            [2, 1, 3, 2, 2, 11],
            [9, 1, 3, 9, 2, 11],
            [1, 3, 1, 10, 6, 1],
            [1, 3, 13, 10, 6, 13],
            [1, 3, 2, 1, 6, 12],
            [10, 3, 2, 10, 6, 12],
            [2, 3, 2, 9, 3, 12],
            [2, 6, 2, 9, 6, 12],
            [3, 7, 3, 8, 7, 11],
            [4, 8, 4, 7, 8, 10],
        ] {
            self.stone(region);
        }
        for region in [
            [3, 1, 3, 8, 2, 11],
            [4, 3, 6, 7, 3, 9],
            [2, 4, 2, 9, 5, 12],
            [4, 6, 5, 7, 6, 9],
            [5, 7, 6, 6, 7, 8],
            [5, 1, 2, 6, 2, 2],
            [5, 2, 12, 6, 2, 12],
            [5, 5, 1, 6, 5, 1],
            [5, 5, 13, 6, 5, 13],
        ] {
            self.clear(region);
        }
        for x in [1, 10] {
            for z in [5, 9] {
                self.put([x, 5, z], 0, 0);
            }
        }
        for z in [0, 14] {
            for x in [2, 4, 7, 9] {
                self.stone([x, 4, z, x, 5, z]);
            }
        }
        self.stone([5, 6, 0, 6, 6, 0]);
        for x in [0, 11] {
            for z in (2..=12).step_by(2) {
                self.stone([x, 4, z, x, 5, z]);
            }
            for z in [5, 9] {
                self.stone([x, 6, z, x, 6, z]);
            }
        }
        for z in [2, 12] {
            for x in [2, 9] {
                self.stone([x, 7, z, x, 9, z]);
            }
        }
        for z in [4, 10] {
            for x in [4, 7] {
                self.stone([x, 9, z, x, 9, z]);
            }
        }
        self.stone([5, 9, 7, 6, 9, 7]);
    }

    fn stairs(&mut self) {
        for x in [5, 6] {
            self.stair([x, 9, 6], 3);
            self.stair([x, 9, 8], 2);
        }
        for x in 4..=7 {
            self.stair([x, 0, 0], 3);
        }
        for x in [4, 7] {
            for y in 1..=3 {
                self.stair([x, y, 7 + y], 3);
            }
        }
        for x in [4, 7] {
            self.stone([x, 1, 9, x, 1, 9]);
        }
        self.stone([4, 1, 10, 7, 2, 10]);
        self.stone([5, 4, 5, 6, 4, 5]);
        self.stair([4, 4, 5], 0);
        self.stair([7, 4, 5], 1);
        for step in 0..4 {
            for x in [5, 6] {
                self.stair([x, -step, 6 + step], 2);
            }
            self.clear([5, -step, 7 + step, 6, -step, 9 + step]);
        }
    }

    fn basement(&mut self) {
        self.clear([1, -3, 12, 10, -1, 13]);
        self.clear([1, -3, 1, 3, -1, 13]);
        self.clear([1, -3, 1, 9, -1, 5]);
        for z in (1..=13).step_by(2) {
            self.stone([1, -3, z, 1, -2, z]);
        }
        for z in (2..=12).step_by(2) {
            self.stone([1, -1, z, 3, -1, z]);
        }
        self.stone([2, -2, 1, 5, -2, 1]);
        self.stone([7, -2, 1, 9, -2, 1]);
        for y in [-3, -1] {
            self.stone([6, y, 1, 6, y, 1]);
        }
    }

    fn dispenser(&mut self, u: i32, v: i32, facing: u8) {
        let (x, y, z) = (self.piece.x(u, v), self.piece.y(-2), self.piece.z(u, v));
        if !self.clip.contains(x, y, z) {
            return;
        }
        self.columns.set(x, y, z, 23, facing);
        // Two independent arrow rolls into nine slots. The last stack wins.
        let mut slots = std::collections::BTreeMap::new();
        for _ in 0..2 {
            self.rng.next_int_below(30);
            let count = 2 + self.rng.next_int_below(6);
            slots.insert(self.rng.next_int_below(9), count);
        }
        let items = slots
            .into_iter()
            .map(|(slot, n)| {
                Value::Compound(std::collections::HashMap::from([
                    ("Slot".into(), Value::Byte(slot as i8)),
                    ("id".into(), Value::Short(262)),
                    ("Count".into(), Value::Byte(n as i8)),
                    ("Damage".into(), Value::Short(0)),
                ]))
            })
            .collect();
        self.columns
            .store_tile(x, y, z, "Trap", [("Items", Value::List(items))]);
    }

    fn traps(&mut self) {
        let r = self.piece.orientation as usize;
        // Final attached bits depend on the order in which the line is laid.
        let [a, b, c, d] = [[7, 5, 4, 6], [4, 6, 5, 7], [7, 5, 6, 4], [4, 6, 7, 5]][r];
        self.put([1, -3, 8], 131, a);
        self.put([4, -3, 8], 131, b);
        for x in 2..=3 {
            self.put([x, -3, 8], 132, [4, 0, 4, 0][r]);
        }
        for z in (1..=7).rev() {
            self.put([5, -3, z], 55, 0);
        }
        self.put([4, -3, 1], 55, 0);
        self.put([3, -3, 1], 48, 0);
        self.dispenser(3, 1, [3, 4, 2, 5][r]);
        self.put([3, -2, 2], 106, 15);
        self.put([7, -3, 1], 131, c);
        self.put([7, -3, 5], 131, d);
        for z in 2..=4 {
            self.put([7, -3, z], 132, [0, 0, 4, 4][r]);
        }
        for pos in [[8, -3, 6], [9, -3, 6], [9, -3, 5], [9, -2, 4]] {
            self.put(pos, 55, 0);
        }
        self.put([9, -3, 4], 48, 0);
        self.dispenser(9, 3, [4, 2, 4, 2][r]);
        for y in [-1, -2] {
            self.put([8, y, 3], 106, 15);
        }
    }

    fn chest(&mut self, pos: [i32; 3], placed: &mut bool) {
        if !*placed {
            *placed = self
                .piece
                .temple_chest(self.columns, self.clip, self.rng, pos);
        }
    }

    fn puzzle(&mut self) {
        for pos in [
            [9, -3, 2],
            [8, -3, 1],
            [4, -3, 5],
            [5, -2, 5],
            [5, -1, 5],
            [6, -3, 5],
            [7, -2, 5],
            [7, -1, 5],
            [8, -3, 5],
        ] {
            self.put(pos, 48, 0);
        }
        self.stone([9, -1, 1, 9, -1, 5]);
        self.clear([8, -3, 8, 10, -1, 10]);
        let r = self.piece.orientation as usize;
        for x in 8..=10 {
            self.put([x, -2, 11], 98, 3);
            self.put([x, -2, 12], 69, [3, 2, 4, 1][r]);
        }
        for x in [8, 10] {
            self.stone([x, -3, 8, x, -3, 10]);
        }
        self.put([10, -2, 9], 48, 0);
        for pos in [[8, -2, 9], [8, -2, 10], [10, -1, 9]] {
            self.put(pos, 55, 0);
        }
        self.put([9, -2, 8], 29, 1);
        for y in [-2, -1] {
            self.put([10, y, 8], 29, [4, 2, 4, 2][r]);
        }
        self.put([10, -2, 10], 93, r as u8);
    }
}
