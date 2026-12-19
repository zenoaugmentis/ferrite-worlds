use super::{Piece, Columns, Bounds, JavaRandom, set_block, loot};

pub(super) fn place(p: Piece, c: &mut Columns, r: &mut JavaRandom, clip: Bounds) {
    let mut put = |x: i32, y: i32, z: i32, id: u16, meta: u8| {
        set_block(&p, c, &clip, x, y, z, id, meta);
    };

    if p.id == "SHCC" {
        // Clear the exit and carve the room.
        for x in 1..=3 {
            for y in 1..=3 {
                put(x, y, 6, 0, 0);
            }
        }
        put(3, 1, 2, 98, 0);
        put(3, 1, 3, 98, 0);
        put(3, 1, 4, 98, 0);
        for (x, y, z) in [
            (3, 1, 1),
            (3, 1, 5),
            (3, 2, 2),
            (3, 2, 4),
            (2, 1, 2),
            (2, 1, 3),
            (2, 1, 4),
        ] {
            put(x, y, z, 44, 5);
        }
        loot::chest(p, c, r, clip, [3, 2, 3]);
        return;
    }

    // SHRC: clear the exits.
    for x in 4..=6 {
        for y in 1..=3 {
            put(x, y, 10, 0, 0);
        }
    }
    for z in 4..=6 {
        for y in 1..=3 {
            put(0, y, z, 0, 0);
            put(10, y, z, 0, 0);
        }
    }

    match p.variant {
        0 => {
            // Central brick pillar with torches at the four cardinal neighbours.
            for y in 1..=3 {
                put(5, y, 5, 98, 0);
            }
            // Torches at y=3 pointing away from the pillar.
            put(4, 3, 5, 50, [2, 4, 2, 4][p.orientation as usize]);
            put(6, 3, 5, 50, [1, 3, 1, 3][p.orientation as usize]);
            put(5, 3, 4, 50, [4, 1, 3, 2][p.orientation as usize]);
            put(5, 3, 6, 50, [3, 2, 4, 1][p.orientation as usize]);
            // Slab ring around the pillar at y=1.
            for x in 4..=6 {
                for z in 4..=6 {
                    if x == 5 && z == 5 {
                        continue;
                    }
                    put(x, 1, z, 44, 0);
                }
            }
        }
        1 => {
            // Brick perimeter at y=1 and a central pillar, water on top.
            for x in 3..=7 {
                for z in 3..=7 {
                    if x == 3 || x == 7 || z == 3 || z == 7 {
                        put(x, 1, z, 98, 0);
                    }
                }
            }
            for y in 1..=3 {
                put(5, y, 5, 98, 0);
            }
            put(5, 4, 5, 8, 0);
        }
        2 => {
            // Cobble perimeter at y=3, cross at y=1, corner pillars, torch.
            for x in 1..=9 {
                for z in 1..=9 {
                    if x == 1 || x == 9 || z == 1 || z == 9 {
                        put(x, 3, z, 4, 0);
                    }
                }
            }
            for (x, z) in [(5, 4), (5, 6), (4, 5), (6, 5)] {
                put(x, 1, z, 4, 0);
                put(x, 3, z, 4, 0);
            }
            for (x, z) in [(4, 4), (6, 4), (4, 6), (6, 6)] {
                for y in 1..=3 {
                    put(x, y, z, 4, 0);
                }
            }
            put(5, 3, 5, 50, 1);
            // Planks at y=3.
            for x in [2, 3, 7, 8] {
                for z in 2..=8 {
                    put(x, 3, z, 5, 0);
                }
            }
            for x in 4..=6 {
                for z in [2, 3, 7, 8] {
                    put(x, 3, z, 5, 0);
                }
            }
            // Ladder up the x=9 wall.
            for y in 1..=3 {
                put(9, y, 3, 65, [4, 2, 4, 2][p.orientation as usize]);
            }
        }
        _ => {}
    }
    if p.variant == 2 {
        loot::chest(p, c, r, clip, [3, 4, 8]);
    }
}
