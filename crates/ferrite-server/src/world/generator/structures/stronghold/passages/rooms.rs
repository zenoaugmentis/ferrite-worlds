use super::{Piece, Columns, JavaRandom, Bounds, set_block};
use super::super::portal::masonry;

pub(super) fn decorate(p: Piece, c: &mut Columns, r: &mut JavaRandom, clip: Bounds) {
    match p.id {
        "SHStart" | "SHSD" => {
            fill(&p, c, &clip, [1, 1, 4, 3, 3, 4], 0);
            for (x, y, z) in [
                (2, 6, 1),
                (1, 5, 1),
                (1, 5, 2),
                (1, 4, 3),
                (2, 4, 3),
                (3, 3, 3),
                (3, 3, 2),
                (3, 2, 1),
                (2, 2, 1),
                (1, 1, 1),
                (1, 1, 2),
            ] {
                set_block(&p, c, &clip, x, y, z, 98, 0);
            }
            for (x, y, z) in [
                (1, 6, 1),
                (1, 5, 3),
                (3, 4, 3),
                (3, 3, 1),
                (1, 2, 1),
                (1, 1, 3),
            ] {
                set_block(&p, c, &clip, x, y, z, 44, 0);
            }
        }
        "SHSSD" => {
            fill(&p, c, &clip, [1, 1, 7, 3, 3, 7], 0);
            for i in 0..6 {
                for x in 1..=3 {
                    set_block(
                        &p,
                        c,
                        &clip,
                        x,
                        6 - i,
                        1 + i,
                        67,
                        [3, 0, 2, 1][p.orientation as usize],
                    );
                    if i < 5 {
                        set_block(&p, c, &clip, x, 5 - i, 1 + i, 98, 0);
                    }
                }
            }
        }
        "SH5C" => {
            if p.variant & 1 != 0 {
                fill(&p, c, &clip, [0, 3, 1, 0, 5, 3], 0);
            }
            if p.variant & 4 != 0 {
                fill(&p, c, &clip, [9, 3, 1, 9, 5, 3], 0);
            }
            if p.variant & 2 != 0 {
                fill(&p, c, &clip, [0, 5, 7, 0, 7, 9], 0);
            }
            if p.variant & 8 != 0 {
                fill(&p, c, &clip, [9, 5, 7, 9, 7, 9], 0);
            }
            fill(&p, c, &clip, [5, 1, 10, 7, 3, 10], 0);
            masonry(&p, c, &clip, r, [1, 2, 1, 8, 2, 6]);
            masonry(&p, c, &clip, r, [4, 1, 5, 4, 4, 9]);
            masonry(&p, c, &clip, r, [8, 1, 5, 8, 4, 9]);
            masonry(&p, c, &clip, r, [1, 4, 7, 3, 4, 9]);
            masonry(&p, c, &clip, r, [1, 3, 5, 3, 3, 6]);
            masonry(&p, c, &clip, r, [5, 1, 7, 7, 1, 8]);
            fill(&p, c, &clip, [1, 3, 4, 3, 3, 4], 44);
            fill(&p, c, &clip, [1, 4, 6, 3, 4, 6], 44);
            fill(&p, c, &clip, [5, 1, 9, 7, 1, 9], 44);
            fill(&p, c, &clip, [5, 2, 7, 7, 2, 7], 44);
            fill(&p, c, &clip, [4, 5, 7, 4, 5, 9], 44);
            fill(&p, c, &clip, [8, 5, 7, 8, 5, 9], 44);
            fill(&p, c, &clip, [5, 5, 7, 7, 5, 9], 43);
            set_block(
                &p,
                c,
                &clip,
                6,
                5,
                6,
                50,
                [4, 1, 3, 2][p.orientation as usize],
            );
        }
        "SHPH" => {
            fill(&p, c, &clip, [1, 1, 10, 3, 3, 10], 0);
            for z in [1, 3, 7, 9] {
                masonry(&p, c, &clip, r, [4, 1, z, 4, 3, z]);
            }
            fill(&p, c, &clip, [4, 1, 4, 4, 3, 6], 101);
            fill(&p, c, &clip, [5, 1, 5, 7, 3, 5], 101);
            let door_meta = [3, 0, 3, 2][p.orientation as usize];
            for z in [2, 8] {
                set_block(
                    &p,
                    c,
                    &clip,
                    4,
                    3,
                    z,
                    101,
                    0,
                );
                set_block(
                    &p,
                    c,
                    &clip,
                    4,
                    1,
                    z,
                    71,
                    door_meta,
                );
                set_block(
                    &p,
                    c,
                    &clip,
                    4,
                    2,
                    z,
                    71,
                    door_meta + 8,
                );
            }
        }
        _ => {}
    }
}

fn fill(p: &Piece, c: &mut Columns, clip: &Bounds, [x0, y0, z0, x1, y1, z1]: [i32; 6], id: u16) {
    for y in y0..=y1 {
        for x in x0..=x1 {
            for z in z0..=z1 {
                set_block(p, c, clip, x, y, z, id, 0);
            }
        }
    }
}
