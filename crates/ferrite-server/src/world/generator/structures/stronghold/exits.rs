use super::Piece;

pub(super) fn exits(p: Piece) -> Vec<[i32; 4]> {
    let b = p.bounds;
    let (x, y, z) = (b.min_x, b.min_y, b.min_z);
    let d = p.orientation;

    let forward = |off: i32, h: i32| match d {
        0 => [x + off, y + h, b.max_z + 1, 0],
        1 => [x - 1, y + h, z + off, 1],
        2 => [x + off, y + h, z - 1, 2],
        _ => [b.max_x + 1, y + h, z + off, 3],
    };

    let side = |pos: bool, h: i32, a: i32| match (d % 2, pos) {
        (0, false) => [x - 1, y + h, z + a, 1],
        (0, true) => [b.max_x + 1, y + h, z + a, 3],
        (_, false) => [x + a, y + h, z - 1, 2],
        _ => [x + a, y + h, b.max_z + 1, 0],
    };

    match p.id {
        "SHStart" | "SHSD" | "SHSSD" | "SHCC" | "SHPH" => vec![forward(1, 1)],
        "SHS" => {
            let mut v = vec![forward(1, 1)];
            if p.variant & 1 != 0 {
                v.push(side(false, 1, 2));
            }
            if p.variant & 2 != 0 {
                v.push(side(true, 1, 2));
            }
            v
        }
        "SHLT" => vec![side(d < 2, 1, 1)],
        "SHRT" => vec![side(d >= 2, 1, 1)],
        "SHRC" => vec![forward(4, 1), side(false, 1, 4), side(true, 1, 4)],
        "SH5C" => {
            let (lo, hi) = if matches!(d, 1 | 2) { (5, 3) } else { (3, 5) };
            let mut v = vec![forward(5, 1)];
            for (bit, pos, h, a) in [
                (1, false, lo, 1),
                (2, false, hi, 7),
                (4, true, lo, 1),
                (8, true, hi, 7),
            ] {
                if p.variant & bit != 0 {
                    v.push(side(pos, h, a));
                }
            }
            v
        }
        _ => vec![],
    }
}
