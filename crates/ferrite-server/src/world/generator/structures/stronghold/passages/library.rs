use super::{Bounds, Columns, JavaRandom, Piece, loot, set_block};

fn torch(p: Piece, c: &mut Columns, clip: Bounds, x: i32, y: i32, z: i32) {
    let (wx, wz) = super::transform(&p, x, z);
    let wy = p.bounds.min_y + y;
    if !clip.contains(wx, wy, wz) {
        return;
    }
    for (dx, dz, meta) in [(-1, 0, 1), (1, 0, 2), (0, -1, 3), (0, 1, 4)] {
        let id = c.block(wx + dx, wy, wz + dz).0;
        if crate::world::generator::lakes::is_solid(id)
            && !matches!(id, 85 | 50 | 30 | 101 | 64 | 71 | 77)
        {
            c.set(wx, wy, wz, 50, meta);
            return;
        }
    }
    c.set(wx, wy, wz, 50, 5);
}
pub(super) fn place(p: Piece, c: &mut Columns, r: &mut JavaRandom, clip: Bounds) {
    let tall = p.bounds.max_y - p.bounds.min_y == 10;

    // Cobwebs scattered through the room, drawn even outside the clip.
    for y in 1..=4 {
        for x in 2..=11 {
            for z in 1..=13 {
                if r.next_float() < 0.07 {
                    set_block(&p, c, &clip, x, y, z, 30, 0);
                }
            }
        }
    }

    // Side walls: pillars every fourth column, planks in between.
    for z in 1..=13 {
        for x in [1, 12] {
            let id = if (z - 1) % 4 == 0 { 5 } else { 47 };
            for y in 1..=4 {
                set_block(&p, c, &clip, x, y, z, id, 0);
            }
            if tall {
                for y in 6..=9 {
                    set_block(&p, c, &clip, x, y, z, id, 0);
                }
            }
        }
    }

    // Plank columns with torches.
    let d = p.orientation as usize;
    for z in [1, 5, 9, 13] {
        torch(p, c, clip, 2, 3, z);
        torch(p, c, clip, 11, 3, z);
    }

    // Bookshelves.
    for z in [3, 5, 7, 9, 11] {
        for y in 1..=3 {
            for x in [3, 4, 6, 7, 9, 10] {
                set_block(&p, c, &clip, x, y, z, 47, 0);
            }
        }
    }

    if tall {
        // Upper floor planks.
        for x in 1..=3 {
            for z in 1..=13 {
                set_block(&p, c, &clip, x, 5, z, 5, 0);
            }
        }
        for x in 10..=12 {
            for z in 1..=13 {
                set_block(&p, c, &clip, x, 5, z, 5, 0);
            }
        }
        for x in 4..=9 {
            for z in 1..=2 {
                set_block(&p, c, &clip, x, 5, z, 5, 0);
            }
        }
        for x in 4..=9 {
            for z in 12..=13 {
                set_block(&p, c, &clip, x, 5, z, 5, 0);
            }
        }
        for (x, z) in [(9, 11), (8, 11), (9, 10)] {
            set_block(&p, c, &clip, x, 5, z, 5, 0);
        }

        // Upper floor fences.
        for z in 2..=12 {
            set_block(&p, c, &clip, 3, 6, z, 85, 0);
        }
        for z in 2..=10 {
            set_block(&p, c, &clip, 10, 6, z, 85, 0);
        }
        for x in 4..=9 {
            set_block(&p, c, &clip, x, 6, 2, 85, 0);
        }
        for x in 4..=8 {
            set_block(&p, c, &clip, x, 6, 12, 85, 0);
        }
        for (x, z) in [(9, 11), (8, 11), (9, 10)] {
            set_block(&p, c, &clip, x, 6, z, 85, 0);
        }

        // Ladder.
        for y in 1..=7 {
            set_block(&p, c, &clip, 10, y, 13, 65, [2, 5, 3, 4][d]);
        }

        // Chandelier.
        for y in 7..=9 {
            for x in [6, 7] {
                set_block(&p, c, &clip, x, y, 7, 85, 0);
            }
        }
        for x in [5, 8] {
            set_block(&p, c, &clip, x, 7, 7, 85, 0);
        }
        for z in [6, 8] {
            for x in [6, 7] {
                set_block(&p, c, &clip, x, 7, z, 85, 0);
            }
        }

        // Torches above the six outer fence positions.
        for (x, z) in [(5, 7), (8, 7), (6, 6), (6, 8), (7, 6), (7, 8)] {
            torch(p, c, clip, x, 8, z);
        }
    }

    loot::chest(p, c, r, clip, [3, 3, 5]);
    if tall {
        set_block(&p, c, &clip, 12, 9, 1, 0, 0);
        loot::chest(p, c, r, clip, [12, 8, 1]);
    }
}
