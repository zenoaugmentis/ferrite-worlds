//! Dark oak (D12) trees: the 2x2 trunk with a bent top and a wide crown.
use super::{
    air_or_leaves, can_replace, Columns, JavaRandom, DIRT, GRASS, LEAVES2, LOG2,
};

/// `WorldGenBigTree`-style dark oak. A 2x2 trunk grows to a random height,
/// bends near the top, and carries a wide crown of dark-oak leaves.
pub(super) fn grow(c: &mut Columns, r: &mut JavaRandom, x: i32, y: i32, z: i32) {
    let h = 6 + r.next_int_below(3) + r.next_int_below(2);
    if y < 1 || y + h + 1 >= 256 || !matches!(c.block(x, y - 1, z).0, GRASS | DIRT) {
        return;
    }
    // Space validation: a 2x2 column of clearance from the base up to one
    // block above the crown.
    for level in y..=y + h + 1 {
        let radius = if level == y {
            0
        } else if level >= y + h - 1 {
            2
        } else {
            1
        };
        for xx in x - radius..=x + radius {
            for zz in z - radius..=z + radius {
                if !can_replace(c.block(xx, level, zz).0) {
                    return;
                }
            }
        }
    }
    // 2x2 dirt base.
    for dx in 0..=1 {
        for dz in 0..=1 {
            c.set(x + dx, y - 1, z + dz, DIRT, 0);
        }
    }
    // The trunk bends near the top: pick a direction and a bend height.
    let directions = [(0, 1), (-1, 0), (0, -1), (1, 0)];
    let (dx, dz) = directions[r.next_int_below(4) as usize];
    let bend = h - r.next_int_below(4);
    let length = 2 - r.next_int_below(3);
    let (mut tx, mut tz) = (x, z);
    // Trunk: four corners per level, following the bend.
    for level in 0..h {
        if level >= bend && level < bend + length {
            tx += dx;
            tz += dz;
        }
        if air_or_leaves(c.block(tx, y + level, tz).0) {
            for (ox, oz) in [(0, 0), (1, 0), (1, 1), (0, 1)] {
                c.set(tx + ox, y + level, tz + oz, LOG2, 1);
            }
        }
    }
    let top = y + h - 1;
    // Crown: four reflected points around the (possibly bent) trunk top.
    for dx in -2..=0 {
        for dz in -2..=0 {
            for (px, pz) in [(dx, dz), (1 - dx, dz), (dx, 1 - dz), (1 - dx, 1 - dz)] {
                leaf(c, tx + px, top - 1, tz + pz);
                if (dx > -2 || dz > -1) && (dx != -1 || dz != -2) {
                    leaf(c, tx + px, top + 1, tz + pz);
                }
            }
        }
    }
    // A 2x2 leaf cap above the crown.
    if r.next_boolean() {
        for dx in 0..=1 {
            for dz in 0..=1 {
                leaf(c, tx + dx, top + 2, tz + dz);
            }
        }
    }
    // The wide top layer, minus its four corners.
    for dx in -3i32..=4 {
        for dz in -3i32..=4 {
            if (dx == -3 || dx == 4) && (dz == -3 || dz == 4) {
                continue;
            }
            if dx.abs() < 3 || dz.abs() < 3 {
                leaf(c, tx + dx, top, tz + dz);
            }
        }
    }
    // Branches: a log sticking out, then leaves around its tip.
    for dx in -1..=2 {
        for dz in -1..=2 {
            if (0..=1).contains(&dx) && (0..=1).contains(&dz) {
                continue;
            }
            if r.next_int_below(3) == 0 {
                let len = 2 + r.next_int_below(3);
                for i in 0..len {
                    c.set(x + dx, top - 1 - i, z + dz, LOG2, 1);
                }
                // Leaves around the branch tip.
                for lx in -1..=1 {
                    for lz in -1..=1 {
                        leaf(c, tx + dx + lx, top, tz + dz + lz);
                    }
                }
                for lx in -2i32..=2 {
                    for lz in -2i32..=2 {
                        if lx.abs() == 2 && lz.abs() == 2 {
                            continue;
                        }
                        leaf(c, tx + dx + lx, top - 1, tz + dz + lz);
                    }
                }
            }
        }
    }
}

/// Places a dark-oak leaf only where there is air.
fn leaf(c: &mut Columns, x: i32, y: i32, z: i32) {
    if c.block(x, y, z).0 == 0 {
        c.set(x, y, z, LEAVES2, 1);
    }
}
