use super::super::{Columns, JavaRandom, mine};
use super::portal::{set_block, transform};
use super::{Bounds, Piece};

mod cross;
mod door;
mod library;
mod loot;
mod rooms;
pub(super) fn place(p: Piece, c: &mut Columns, r: &mut JavaRandom, clip: Bounds) -> bool {
    if mine::wet(c, p.bounds, clip) {
        return false;
    }

    let b = p.bounds;
    let len = if p.orientation % 2 == 0 {
        b.max_z - b.min_z + 1
    } else {
        b.max_x - b.min_x + 1
    };
    let (right, top) = match p.id {
        "SH5C" => (9, 8),
        "SHPH" => (8, 4),
        "SHStart" | "SHSD" | "SHSSD" => (4, 10),
        "SHRC" => (10, 6),
        "SHLi" => (13, b.max_y - b.min_y),
        "SHCC" => (4, 4),
        _ => (4, 4),
    };
    for y in 0..=top {
        for x in 0..=right {
            for z in 0..len {
                let edge = x == 0 || x == right || y == 0 || y == top;

                let (id, m) = if p.id == "SHFC" {
                    if edge { (98, 0) } else { (0, 0) }
                } else {
                    let (a, d) = transform(&p, x, z);
                    if !clip.contains(a, b.min_y + y, d) || c.block(a, b.min_y + y, d).0 == 0 {
                        continue;
                    }

                    if edge || z == 0 || z == len - 1 {
                        let f = r.next_float();
                        if f < 0.2 {
                            (98, 2)
                        } else if f < 0.5 {
                            (98, 1)
                        } else if f < 0.55 {
                            (97, 2)
                        } else {
                            (98, 0)
                        }
                    } else {
                        (0, 0)
                    }
                };

                set_block(&p, c, &clip, x, y, z, id, m);
            }
        }
    }

    if p.id == "SHFC" {
        return true;
    }
    let (dx, dy) = match p.id {
        "SH5C" => (3, 2),
        "SHStart" | "SHSD" | "SHSSD" => (0, 6),
        "SHRC" | "SHLi" => (3, 0),
        _ => (0, 0),
    };
    door::entry(p, c, clip, dx, dy);
    if p.id == "SHRC" || p.id == "SHCC" {
        cross::place(p, c, r, clip);
        return true;
    }
    if p.id == "SHLi" {
        library::place(p, c, r, clip);
        return true;
    }
    if !matches!(p.id, "SHS" | "SHLT") {
        rooms::decorate(p, c, r, clip);
        return true;
    }
    let mut put = |x, y, z, id| {
        if id != 50 {
            set_block(&p, c, &clip, x, y, z, id, 0);
            return;
        }
        let (wx, wz) = transform(&p, x, z);
        let wy = b.min_y + y;
        if !clip.contains(wx, wy, wz) {
            return;
        }
        for (dx, dy, dz, meta) in [
            (-1, 0, 0, 1),
            (1, 0, 0, 2),
            (0, 0, -1, 3),
            (0, 0, 1, 4),
            (0, -1, 0, 5),
        ] {
            let support = c.block(wx + dx, wy + dy, wz + dz).0;
            if crate::world::generator::lakes::is_solid(support)
                && !matches!(support, 50 | 64 | 71 | 77 | 101)
            {
                c.set(wx, wy, wz, 50, meta);
                return;
            }
        }
        c.set(wx, wy, wz, 0, 0);
    };

    if p.id == "SHLT" {
        for y in 1..=3 {
            for z in 1..=3 {
                put(if p.orientation >= 2 { 0 } else { 4 }, y, z, 0);
            }
        }
    } else {
        for y in 1..=3 {
            for x in 1..=3 {
                put(x, y, 6, 0);
            }
        }

        for (x, z) in [(1, 1), (3, 1), (1, 5), (3, 5)] {
            if r.next_float() < 0.1 {
                put(x, 2, z, 50);
            }
        }

        for (bit, x) in [(1, 0), (2, 4)] {
            if p.variant & bit != 0 {
                for y in 1..=3 {
                    for z in 2..=4 {
                        put(x, y, z, 0);
                    }
                }
            }
        }
    }

    true
}
