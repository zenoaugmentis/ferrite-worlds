//! Desert pyramid. Coordinates are local to the front entrance, with the
//! floor at y=64 regardless of surface height. Population clips are offset
//! by eight blocks, so a single piece can consume four random streams.
use super::{Bounds, Columns, Component, JavaRandom};

type Block = (u16, u8);
const STONE: Block = (24, 0);
const SMOOTH: Block = (24, 2);
const CARVED: Block = (24, 1);
const AIR: Block = (0, 0);
const ORANGE: Block = (35, 1);

struct Pyramid<'a> {
    piece: &'a Component,
    columns: &'a mut Columns,
    clip: Bounds,
}

pub(super) fn build(piece: &Component, columns: &mut Columns, rng: &mut JavaRandom, clip: Bounds) {
    let mut p = Pyramid {
        piece,
        columns,
        clip,
    };
    p.fill([0, -4, 0], [20, 0, 20], STONE);
    for y in 1..=9 {
        let edge = 20 - y;
        p.fill([y, y, y], [edge, y, edge], STONE);
        p.fill([y + 1, y, y + 1], [edge - 1, y, edge - 1], AIR);
    }
    for x in 0..=20 {
        for z in 0..=20 {
            p.piece.downfill(p.columns, clip, [x, -5, z], STONE);
        }
    }
    p.facade();
    p.hall();
    p.vault(rng);
}

impl Pyramid<'_> {
    fn fill(&mut self, a: [i32; 3], b: [i32; 3], block: Block) {
        self.piece.fill(self.columns, self.clip, a, b, block);
    }
    fn put(&mut self, x: i32, y: i32, z: i32, block: Block) {
        self.piece.set(self.columns, self.clip, [x, y, z], block);
    }
    fn stairs(&mut self, x: i32, y: i32, z: i32, dir: u8) {
        self.put(x, y, z, (128, self.piece.stairs_meta(dir)));
    }

    fn facade(&mut self) {
        for x in [2, 18] {
            self.fill([x - 2, 0, 0], [x + 2, 9, 4], STONE);
            self.fill([x - 1, 1, 1], [x + 1, 8, 3], AIR);
            self.fill([x - 1, 10, 1], [x + 1, 10, 3], STONE);
            for (dx, z, dir) in [(0, 0, 3), (0, 4, 2), (-2, 2, 0), (2, 2, 1)] {
                self.stairs(x + dx, 10, z, dir);
            }
        }
        self.fill([8, 0, 0], [12, 4, 4], STONE);
        self.fill([9, 1, 0], [11, 3, 4], AIR);
        for x in [9, 11] {
            self.fill([x, 1, 1], [x, 3, 1], SMOOTH);
        }
        self.put(10, 3, 1, SMOOTH);
        for x in [4, 12] {
            self.fill([x, 1, 1], [x + 4, 3, 3], STONE);
            self.fill([x, 1, 2], [x + 4, 2, 2], AIR);
        }
        // The two visible faces of each tower carry the same motif.
        for (i, row) in [
            [SMOOTH, ORANGE, SMOOTH],
            [SMOOTH, ORANGE, SMOOTH],
            [ORANGE, CARVED, ORANGE],
            [SMOOTH, ORANGE, SMOOTH],
            [ORANGE, CARVED, ORANGE],
            [ORANGE; 3],
            [SMOOTH; 3],
        ]
        .into_iter()
        .enumerate()
        {
            for (j, block) in row.into_iter().enumerate() {
                let (u, y) = (j as i32 + 1, i as i32 + 2);
                for x in [0, 20] {
                    self.put(x, y, u, block);
                }
                for x in [u, u + 16] {
                    self.put(x, y, 0, block);
                }
            }
        }
        self.fill([8, 4, 0], [12, 6, 0], SMOOTH);
        for x in [8, 12] {
            self.put(x, 6, 0, AIR);
        }
        for x in [9, 11] {
            self.put(x, 5, 0, ORANGE);
        }
        self.put(10, 5, 0, CARVED);
    }

    fn hall(&mut self) {
        self.fill([5, 4, 5], [15, 4, 15], STONE);
        self.fill([9, 4, 9], [11, 4, 11], AIR);
        for x in [8, 12] {
            for z in [8, 12] {
                self.fill([x, 1, z], [x, 3, z], SMOOTH);
            }
        }
        for sign in [-1, 1] {
            let at = |n: i32| 10 + sign * n;
            let x = at(8);
            self.fill([at(9).min(at(6)), 1, 5], [at(9).max(at(6)), 4, 11], STONE);
            self.fill([at(4), 7, 9], [at(4), 7, 11], STONE);
            self.fill([at(5), 5, 9], [at(5), 7, 11], SMOOTH);
            self.fill([at(5), 5, 10], [at(5), 6, 10], AIR);
            self.put(at(4), 6, 10, AIR);
            self.fill([x, 4, 4], [x, 6, 4], AIR);
            self.stairs(x, 4, 5, 3);
            self.stairs(x, 3, 4, 3);
            self.fill([x.min(at(9)), 1, 3], [x.max(at(9)), 2, 3], STONE);
            // Outer stair uses literal metadata zero even in rotated towers.
            self.put(at(9), 1, 2, (128, 0));
            self.put(at(9), 2, 2, (44, 1));
            self.stairs(x, 1, 2, u8::from(sign < 0));
            let wall = at(6);
            self.fill(
                [wall, 3, 5],
                [wall, 3, if sign < 0 { 18 } else { 17 }],
                STONE,
            );
            self.fill([wall - 1, 1, 5], [wall, 2, 16], AIR);
            for z in (5..=17).step_by(2) {
                self.put(wall, 1, z, SMOOTH);
                self.put(wall, 2, z, CARVED);
            }
            for d in [2, 3] {
                self.put(at(d), 0, 10, ORANGE);
                self.put(10, 0, at(d), ORANGE);
            }
            for z in [9, 11] {
                self.put(at(1), 0, z, ORANGE);
            }
        }
        self.put(10, 0, 10, (35, 11));
    }

    fn vault(&mut self, rng: &mut JavaRandom) {
        self.fill([8, -14, 8], [12, -11, 12], SMOOTH);
        self.fill([8, -10, 8], [12, -10, 12], CARVED);
        self.fill([8, -9, 8], [12, -9, 12], SMOOTH);
        self.fill([8, -8, 8], [12, -1, 12], STONE);
        self.fill([9, -11, 9], [11, -1, 11], AIR);
        self.put(10, -11, 10, (70, 0));
        self.fill([9, -13, 9], [11, -13, 11], (46, 0));
        for (dx, dz) in [(0, 1), (-1, 0), (0, -1), (1, 0)] {
            let (u, v) = (10 + 2 * dx, 10 + 2 * dz);
            self.fill([u, -11, v], [u, -10, v], AIR);
            self.put(u + dx, -10, v + dz, CARVED);
            self.put(u + dx, -11, v + dz, SMOOTH);
            self.piece
                .temple_chest(self.columns, self.clip, rng, [u, -11, v]);
        }
    }
}
