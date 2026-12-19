use super::{Piece, Bounds};
use crate::world::random::JavaRandom;

pub(super) fn make(
    id: &'static str,
    depth: i32,
    [x, y, z, orientation]: [i32; 4],
    pieces: &[Piece],
    rng: &mut JavaRandom,
) -> Option<Piece> {
    // javap confirms auu.a inherits aup.a, so the SHRT weighted slot constructs SHLT.
    let id = if id == "SHRT" { "SHLT" } else { id };
    let (dx, dy, w, h, l) = match id {
        "SHS" | "SHCC" => (-1, -1, 5, 5, 7),
        "SHPH" => (-1, -1, 9, 5, 11),
        "SHLT" | "SHRT" => (-1, -1, 5, 5, 5),
        "SHRC" => (-4, -1, 11, 7, 11),
        "SHSSD" => (-1, -7, 5, 11, 8),
        "SHSD" => (-1, -7, 5, 11, 5),
        "SH5C" => (-4, -3, 10, 9, 11),
        "SHLi" => (-4, -1, 14, 11, 15),
        "SHPR" => (-4, -1, 11, 8, 16),
        "SHFC" => (-1, -1, 5, 5, 4),
        _ => unreachable!(),
    };
    let y = y + dy;

    let bbox = |h: i32, l: i32| {
        let (a, b, c, d) = match orientation {
            0 => (x + dx, z, w, l),
            1 => (x - l + 1, z + dx, l, w),
            2 => (x + dx, z - l + 1, w, l),
            _ => (x, z + dx, l, w),
        };
        Bounds::new(a, y, b, a + c - 1, y + h - 1, b + d - 1)
    };

    let mut bounds = bbox(h, l);

    if id == "SHFC" {
        let hit = pieces.iter().find(|p| p.bounds.intersects(bounds))?;
        if hit.bounds.min_y != y || y <= 1 {
            return None;
        }
        let len = (1..=3)
            .rev()
            .find(|&n| !hit.bounds.intersects(bbox(h, n - 1)))?;
        bounds = bbox(h, len);
    } else {
        if y <= 10 {
            return None;
        }
        if pieces.iter().any(|p| p.bounds.intersects(bounds)) {
            if id != "SHLi" {
                return None;
            }
            bounds = bbox(6, l);
            if pieces.iter().any(|p| p.bounds.intersects(bounds)) {
                return None;
            }
        }
    }

    let door = if matches!(id, "SHPR" | "SHFC") {
        0
    } else {
        rng.next_int_below(5)
    };

    let variant = match id {
        "SHS" => {
            i32::from(rng.next_int_below(2) == 0) + 2 * i32::from(rng.next_int_below(2) == 0)
        }
        "SH5C" => {
            rng.next_int_below(2)
                + 2 * rng.next_int_below(2)
                + 4 * rng.next_int_below(2)
                + 8 * i32::from(rng.next_int_below(3) > 0)
        }
        "SHRC" => rng.next_int_below(5),
        _ => 0,
    };

    Some(Piece {
        id,
        depth,
        orientation,
        bounds,
        door,
        variant,
    })
}
