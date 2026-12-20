use super::{Bounds, Columns, Piece, set_block};

pub(super) fn entry(p: Piece, c: &mut Columns, clip: Bounds, dx: i32, dy: i32) {
    for x in 1..=3 {
        for y in 1..=3 {
            let center = x == 2 && y < 3;
            let (id, m) = match p.door {
                0 | 1 => (0, 0),
                3 => {
                    if center {
                        (0, 0)
                    } else {
                        (101, 0)
                    }
                }
                _ if center => (
                    if p.door == 2 { 64 } else { 71 },
                    if y == 1 { 0 } else { 8 },
                ),
                _ => (98, 0),
            };
            set_block(&p, c, &clip, x + dx, y + dy, 0, id, m);
        }
    }
    if p.door == 4 {
        let d = p.orientation as usize;
        set_block(&p, c, &clip, 3 + dx, 2 + dy, 1, 77, [3, 2, 4, 1][d]);
        set_block(&p, c, &clip, 3 + dx, 2 + dy, -1, 77, [4, 1, 3, 2][d]);
    }
}
