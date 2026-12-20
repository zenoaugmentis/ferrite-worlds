//! `WorldGenBoulder` (mossy cobble boulders) and `WorldGenPodzol` (podzol
//! patches), the two ground decorations of the Mega Taiga biome.
use super::{Columns, DIRT, GRASS, JavaRandom, STONE, offset};

/// `WorldGenBoulder.generate`. A boulder is three overlapping blobs of mossy
/// cobble (id 48, meta 0) dropped onto the surface, each blob offset from the
/// last by a small random step.
pub(super) fn boulders(c: &mut Columns, r: &mut JavaRandom, ox: i32, oz: i32) {
    for _ in 0..r.next_int_below(3) {
        let (mut x, mut z) = offset(r, ox, oz);
        let mut y = c.height_of(x, z);
        // Descend until the block beneath is solid ground.
        while y > 3 && !matches!(c.block(x, y - 1, z).0, GRASS | DIRT | STONE) {
            y -= 1;
        }
        if y <= 3 {
            continue;
        }
        // Three overlapping blobs; the step happens even after the third.
        for _ in 0..3 {
            let dx = r.next_int_below(2);
            let dy = r.next_int_below(2);
            let dz = r.next_int_below(2);
            let radius = (dx + dy + dz) as f32 / 3.0 + 0.5;
            for bx in x - dx..=x + dx {
                for by in y - dy..=y + dy {
                    for bz in z - dz..=z + dz {
                        let ddx = (bx - x) as f32;
                        let ddy = (by - y) as f32;
                        let ddz = (bz - z) as f32;
                        if ddx * ddx + ddy * ddy + ddz * ddz <= radius * radius {
                            c.set(bx, by, bz, 48, 0);
                        }
                    }
                }
            }
            x += -1 + r.next_int_below(2);
            z += -1 + r.next_int_below(2);
            y -= r.next_int_below(2);
        }
    }
}

/// `WorldGenPodzol.generate`. Four patches around the centre, then up to five
/// more scattered within the chunk. Each patch is a 5x5 square minus its four
/// corners; a column turns the first grass or dirt it meets into podzol
/// (dirt meta 2) and stops at the first non-air block below the surface.
pub(super) fn podzol(c: &mut Columns, r: &mut JavaRandom, x: i32, y: i32, z: i32) {
    for (dx, dz) in [(-1, -1), (2, -1), (-1, 2), (2, 2)] {
        patch(c, x + dx, y, z + dz);
    }
    for _ in 0..5 {
        let n = r.next_int_below(64);
        let a = n % 8;
        let b = n / 8;
        if a == 0 || a == 7 || b == 0 || b == 7 {
            patch(c, x - 3 + a, y, z - 3 + b);
        }
    }
}

/// One podzol patch: a 5x5 square minus its four corners, centred on `(x, z)`.
fn patch(c: &mut Columns, x: i32, y: i32, z: i32) {
    for dx in -2i32..=2 {
        for dz in -2i32..=2 {
            if dx.abs() == 2 && dz.abs() == 2 {
                continue;
            }
            let px = x + dx;
            let pz = z + dz;
            for py in (y - 3..=y + 2).rev() {
                let id = c.block(px, py, pz).0;
                if id == GRASS || id == DIRT {
                    c.set(px, py, pz, DIRT, 2);
                    break;
                }
                // Trunk above ground must not stop podzol: only break on a
                // non-air block that is at or below the surface level `y`.
                if id != 0 && py < y {
                    break;
                }
            }
        }
    }
}
