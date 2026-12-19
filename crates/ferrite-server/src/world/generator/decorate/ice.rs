use super::{offset, Columns, JavaRandom};

pub(super) fn decorate(c: &mut Columns, r: &mut JavaRandom, ox: i32, oz: i32) {
    for attempt in 0..5 {
        let (x, z) = offset(r, ox, oz);
        let mut y = c.height_of(x, z);
        while y > 2 && c.block(x, y, z).0 == 0 {
            y -= 1;
        }
        if c.block(x, y, z).0 != 80 {
            continue;
        }
        if attempt < 3 {
            spike(c, r, x, y, z);
        } else {
            let radius = 2 + r.next_int_below(2);
            for dx in -radius..=radius {
                for dz in -radius..=radius {
                    if dx * dx + dz * dz <= radius * radius {
                        for yy in y - 1..=y + 1 {
                            freeze(c, x + dx, yy, z + dz, false);
                        }
                    }
                }
            }
        }
    }
}

fn freeze(c: &mut Columns, x: i32, y: i32, z: i32, air: bool) {
    let id = c.block(x, y, z).0;
    if matches!(id, 3 | 80 | 79) || (air && id == 0) {
        c.set(x, y, z, 174, 0);
    }
}

fn spike(c: &mut Columns, r: &mut JavaRandom, x: i32, mut y: i32, z: i32) {
    y += r.next_int_below(4);
    let h = 7 + r.next_int_below(4);
    let w = h / 4 + r.next_int_below(2);
    if w > 1 && r.next_int_below(60) == 0 {
        y += 10 + r.next_int_below(30);
    }
    for i in 0..h {
        let radius = (1.0 - i as f32 / h as f32) * w as f32;
        let n = radius.ceil() as i32;
        for dx in -n..=n {
            for dz in -n..=n {
                let fx = dx.abs() as f32 - 0.25;
                let fz = dz.abs() as f32 - 0.25;
                if (dx == 0 && dz == 0 || fx * fx + fz * fz <= radius * radius)
                    && ((dx.abs() != n && dz.abs() != n) || r.next_float() <= 0.75)
                {
                    freeze(c, x + dx, y + i, z + dz, true);
                    if i != 0 && n > 1 {
                        freeze(c, x + dx, y - i, z + dz, true);
                    }
                }
            }
        }
    }
    let width = (w - 1).clamp(0, 1);
    for dx in -width..=width {
        for dz in -width..=width {
            let mut yy = y - 1;
            let mut remaining = if dx.abs() == 1 && dz.abs() == 1 {
                r.next_int_below(5)
            } else {
                50
            };
            while yy > 50
                && matches!(c.block(x + dx, yy, z + dz).0, 0 | 3 | 80 | 79 | 174)
            {
                c.set(x + dx, yy, z + dz, 174, 0);
                yy -= 1;
                remaining -= 1;
                if remaining <= 0 {
                    yy -= r.next_int_below(5) + 1;
                    remaining = r.next_int_below(5);
                }
            }
        }
    }
}
