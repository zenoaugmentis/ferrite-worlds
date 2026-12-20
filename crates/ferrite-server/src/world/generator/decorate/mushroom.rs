//! Java giant mushrooms (`WorldGenBigMushroom`): the brown and red caps.
//!
//! The stem is a single column of mushroom blocks (metadata 10); the cap is a
//! disc of mushroom blocks whose metadata encodes which of the four sides
//! face outward, matching Java 1.7.10.
use super::{Columns, DIRT, GRASS, JavaRandom, air_or_leaves};

/// `WorldGenBigMushroom.generate`. `kind` is 0 (brown) or 1 (red); the block
/// id is `99 + kind`.
pub(super) fn grow(c: &mut Columns, r: &mut JavaRandom, x: i32, y: i32, z: i32) {
    let kind = r.next_int_below(2);
    let h = 4 + r.next_int_below(3);
    let top = y + h;
    if y < 1 || top + 1 >= 256 {
        return;
    }
    // Clearance: a 3x3 column of air or leaves from the base up to one block
    // above the cap.
    for level in y..=top + 1 {
        let radius: i32 = if level <= y + 3 { 0 } else { 3 };
        for dx in -radius..=radius {
            for dz in -radius..=radius {
                if !air_or_leaves(c.block(x + dx, level, z + dz).0) {
                    return;
                }
            }
        }
    }
    // Ground must be grass, dirt or mycelium (110).
    let below = c.block(x, y - 1, z).0;
    if !matches!(below, GRASS | DIRT | 110) {
        return;
    }
    let id = (99 + kind) as u16;
    // Cap levels: brown has only the top disc (radius 3); red spans
    // top-3..=top with radius 2, except the top disc which is radius 1.
    let cap_top = if kind == 0 { top } else { top - 3 };
    for level in cap_top..=top {
        let radius: i32 = if kind == 0 {
            3
        } else if level == top {
            1
        } else {
            2
        };
        for dx in -radius..=radius {
            for dz in -radius..=radius {
                let mut meta = 5i32
                    + if dx.abs() == radius { dx.signum() } else { 0 }
                    + if dz.abs() == radius {
                        3 * dz.signum()
                    } else {
                        0
                    };
                if kind == 0 || level < top {
                    if dx.abs() == radius && dz.abs() == radius {
                        continue;
                    }
                    if dx.abs() + dz.abs() == 2 * radius - 1 {
                        meta = 5 + dx.signum() + 3 * dz.signum();
                    }
                }
                if meta != 5 || level == top {
                    place(c, x + dx, level, z + dz, id, meta as u8);
                }
            }
        }
    }
    // Stem: a single column, metadata 10, only where air or leaves.
    for level in y..top {
        place(c, x, level, z, id, 10);
    }
}

fn place(c: &mut Columns, x: i32, y: i32, z: i32, id: u16, meta: u8) {
    let current = c.block(x, y, z).0;
    if !crate::world::blocks::info(current).is_some_and(|i| i.opaque_cube) {
        c.set(x, y, z, id, meta);
    }
}
