//! Mega taiga (D12) trees: the 2x2 spruce and the mega pine.
//!
//! Both share the same space, soil validation and 2x2 dirt base as
//! `giant_jungle` in `decorate.rs`, then diverge in crown shape and trunk
//! metadata. The crown is a cone whose radius grows from 0 at the top to a
//! base of 3 (spruce) or 1 (pine) at the bottom of the foliage.

use super::{Columns, DIRT, GRASS, JavaRandom, LEAVES, LOG, air_or_leaves, can_replace};

/// `WorldGenMegaPineTree` / `WorldGenTaiga2` (the 2x2 spruce). `spruce` picks
/// the crown depth: 13 for the spruce, 3 for the mega pine.
pub(super) fn tree(c: &mut Columns, r: &mut JavaRandom, x: i32, y: i32, z: i32, spruce: bool) {
    let height = 13 + r.next_int_below(3) + r.next_int_below(15);
    let top = y + height;
    if y < 2 || top >= 255 || !matches!(c.block(x, y - 1, z).0, GRASS | DIRT) {
        return;
    }
    // Same space validation as `giant_jungle`: a 2x2 column of clearance from
    // the base up to one block above the crown.
    for level in y..=top + 1 {
        let radius = if level == y { 1 } else { 2 };
        for xx in x - radius..=x + radius {
            for zz in z - radius..=z + radius {
                if !can_replace(c.block(xx, level, zz).0) {
                    return;
                }
            }
        }
    }
    // 2x2 dirt base, as `giant_jungle`.
    for dx in 0..=1 {
        for dz in 0..=1 {
            c.set(x + dx, y - 1, z + dz, DIRT, 0);
        }
    }
    let depth = r.next_int_below(5) + if spruce { 13 } else { 3 };
    let mut previous_base = 0;
    for level in top - depth..=top {
        let base = ((top - level) as f32 / depth as f32 * 3.5) as i32;
        let radius = if level < top && base == previous_base && level % 2 == 0 {
            base + 1
        } else {
            base
        };
        previous_base = base;
        // Center the cone on the 2x2 trunk: the nearest of the four corners.
        for dx in -radius..=radius + 1 {
            for dz in -radius..=radius + 1 {
                let a = dx - dx.clamp(0, 1);
                let b = dz - dz.clamp(0, 1);
                if a * a + b * b <= radius * radius
                    && air_or_leaves(c.block(x + dx, level, z + dz).0)
                {
                    c.set(x + dx, level, z + dz, LEAVES, 1);
                }
            }
        }
    }
    // 2x2 trunk, log metadata 1, only where air or leaves; the topmost level
    // keeps only the (0, 0) corner.
    for level in y..top {
        for (dx, dz) in [(0, 0), (1, 0), (1, 1), (0, 1)] {
            if level == top - 1 && (dx != 0 || dz != 0) {
                continue;
            }
            if air_or_leaves(c.block(x + dx, level, z + dz).0) {
                c.set(x + dx, level, z + dz, LOG, 1);
            }
        }
    }
    super::ground::podzol(c, r, x, y, z);
}
