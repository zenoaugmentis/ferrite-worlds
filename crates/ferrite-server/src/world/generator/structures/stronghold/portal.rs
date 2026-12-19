use super::super::{Columns, JavaRandom};
use super::{Bounds, Piece};

const STAIR_META: [u8; 4] = [2, 1, 3, 0];
const FRAME_META: [[u8; 4]; 4] = [
    [0, 2, 3, 1],
    [1, 3, 0, 2],
    [2, 0, 3, 1],
    [3, 1, 0, 2],
];

/// Translate local portal-room coordinates into world (x, z) for the piece
/// orientation. The world y is always `min_y + y`.
pub(super) fn transform(p: &Piece, x: i32, z: i32) -> (i32, i32) {
    match p.orientation {
        0 => (p.bounds.min_x + x, p.bounds.min_z + z),
        1 => (p.bounds.max_x - z, p.bounds.min_z + x),
        2 => (p.bounds.min_x + x, p.bounds.max_z - z),
        _ => (p.bounds.min_x + z, p.bounds.min_z + x),
    }
}

pub(super) fn set_block(
    p: &Piece,
    c: &mut Columns,
    clip: &Bounds,
    x: i32,
    y: i32,
    z: i32,
    id: u16,
    meta: u8,
) {
    let (wx, wz) = transform(p, x, z);
    let wy = p.bounds.min_y + y;
    if clip.contains(wx, wy, wz) {
        c.set(wx, wy, wz, id, meta);
    }
}

pub(super) fn masonry(
    p: &Piece,
    c: &mut Columns,
    clip: &Bounds,
    r: &mut JavaRandom,
    [x0, y0, z0, x1, y1, z1]: [i32; 6],
) {
    for y in y0..=y1 {
        for x in x0..=x1 {
            for z in z0..=z1 {
                let boundary = x == x0 || x == x1 || y == y0 || y == y1 || z == z0 || z == z1;
                if !boundary {
                    set_block(p, c, clip, x, y, z, 0, 0);
                    continue;
                }
                let f = r.next_float();
                let (id, meta) = if f < 0.2 {
                    (98, 2)
                } else if f < 0.5 {
                    (98, 1)
                } else if f < 0.55 {
                    (97, 2)
                } else {
                    (98, 0)
                };
                set_block(p, c, clip, x, y, z, id, meta);
            }
        }
    }
}

pub fn place(p: Piece, c: &mut Columns, r: &mut JavaRandom, clip: Bounds) {
    // Outer masonry shell [0,0,0,10,7,15] with an air interior; boundary
    // blocks draw a random variant even when outside the clip.
    masonry(&p, c, &clip, r, [0, 0, 0, 10, 7, 15]);

    // Iron bars across the entrance, leaving a doorway in the middle.
    for x in 4..=6 {
        for y in 1..=3 {
            let air = x == 5 && (y == 1 || y == 2);
            set_block(&p, c, &clip, x, y, 0, if air { 0 } else { 101 }, 0);
        }
    }

    // Masonry lintels, ledges and piers.
    masonry(&p, c, &clip, r, [1, 6, 1, 1, 6, 14]);
    masonry(&p, c, &clip, r, [9, 6, 1, 9, 6, 14]);
    masonry(&p, c, &clip, r, [2, 6, 1, 8, 6, 2]);
    masonry(&p, c, &clip, r, [2, 6, 14, 8, 6, 14]);
    masonry(&p, c, &clip, r, [1, 1, 1, 2, 1, 4]);
    masonry(&p, c, &clip, r, [8, 1, 1, 9, 1, 4]);

    // Lava pools flanking the entrance.
    for x in [1, 9] {
        for z in 1..=3 {
            set_block(&p, c, &clip, x, 1, z, 10, 0);
        }
    }

    masonry(&p, c, &clip, r, [3, 1, 8, 7, 1, 12]);

    // Lava trough down the middle of the room.
    for x in 4..=6 {
        for z in 9..=11 {
            set_block(&p, c, &clip, x, 1, z, 10, 0);
        }
    }

    // Iron bars set into the side walls.
    for x in [0, 10] {
        for y in [3, 4] {
            for z in [3, 5, 7, 9, 11, 13] {
                set_block(&p, c, &clip, x, y, z, 101, 0);
            }
        }
    }
    for x in [2, 4, 6, 8] {
        for y in [3, 4] {
            set_block(&p, c, &clip, x, y, 15, 101, 0);
        }
    }

    // Masonry steps leading up to the portal.
    masonry(&p, c, &clip, r, [4, 1, 5, 6, 1, 7]);
    masonry(&p, c, &clip, r, [4, 2, 6, 6, 2, 7]);
    masonry(&p, c, &clip, r, [4, 3, 7, 6, 3, 7]);

    // Stone-brick stairs.
    let stair_meta = STAIR_META[p.orientation as usize];
    for x in 4..=6 {
        for y in 1..=3 {
            set_block(&p, c, &clip, x, y, y + 3, 109, stair_meta);
        }
    }

    // End portal frames (meta bit 4 = eye of ender; drawn even outside clip).
    let frame_meta = FRAME_META[p.orientation as usize];

    for x in 4..=6 {
        let mut meta = frame_meta[0];
        if r.next_float() > 0.9 {
            meta += 4;
        }
        set_block(&p, c, &clip, x, 3, 8, 120, meta);
    }
    for x in 4..=6 {
        let mut meta = frame_meta[1];
        if r.next_float() > 0.9 {
            meta += 4;
        }
        set_block(&p, c, &clip, x, 3, 12, 120, meta);
    }
    for z in 9..=11 {
        let mut meta = frame_meta[2];
        if r.next_float() > 0.9 {
            meta += 4;
        }
        set_block(&p, c, &clip, 3, 3, z, 120, meta);
    }
    for z in 9..=11 {
        let mut meta = frame_meta[3];
        if r.next_float() > 0.9 {
            meta += 4;
        }
        set_block(&p, c, &clip, 7, 3, z, 120, meta);
    }

    // Silverfish spawner hidden under the stairs.
    let (sx, sz) = transform(&p, 5, 6);
    let sy = p.bounds.min_y + 3;
    if clip.contains(sx, sy, sz) {
        c.spawner(sx, sy, sz, "Silverfish");
    }
}
