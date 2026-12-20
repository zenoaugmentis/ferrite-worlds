//! Stronghold start planning (D12): the first step of `StructureStrongholdStart`.
//!
//! Java 1.7.10 places the starting staircase (`SHStart`) as the first piece of
//! every stronghold start. Its orientation and bounding box are drawn from the
//! per-chunk structure random before any height adjustment, so they are
//! reproducible from the seed and the start chunk alone. The fixture parser
//! below reads the compact header-only fixture used by the tests.
use super::Bounds;
/// One `S` header row: a start chunk and its Java draw summary.
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Start {
    pub seed: i64,
    pub cx: i32,
    pub cz: i32,
    pub attempts: usize,
    pub count: usize,
    pub next_long: i64,
}

/// The first piece of a stronghold start: the starting staircase.
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StartStairs {
    pub orientation: i32,
    pub bounds: Bounds,
}
/// Plan the first step of a stronghold start at chunk `(cx, cz)`.
///
/// Mirrors `StructureStrongholdStart` + `Stairs2`: the per-chunk structure
/// random (seeded with the world multipliers) draws the orientation with
/// `nextInt(4)`, and the starting staircase is a 5×11×5 box anchored at
/// `(cx*16+2, 64, cz*16+2)`. The height shift happens later, so these bounds
/// are the pre-shift values Java records.
#[cfg(test)]
pub fn plan_start(seed: i64, multipliers: [i64; 2], cx: i32, cz: i32) -> StartStairs {
    let mut random = super::start_random(seed, multipliers, cx, cz);
    let orientation = random.next_int_below(4);
    let x = cx * 16 + 2;
    let z = cz * 16 + 2;
    let bounds = Bounds::new(x, 64, z, x + 4, 74, z + 4);
    StartStairs {
        orientation,
        bounds,
    }
}

/// Parse the compact header-only fixture into one [`Start`] per `S` row.
///
/// The fixture format is:
///
/// ```text
/// # sha256 <digest>
/// S <seed> <cx> <cz> <attempts> <count> <nextLong>
/// ```
///
/// The first line is a SHA-256 comment; every following line is one `S`
/// header. The fixture records only the headers (the full piece dump is too
/// large to persist), so `count` is the number of pieces Java produced for
/// that start but the pieces themselves are not present.
#[cfg(test)]
pub fn parse(fixture: &str) -> Vec<Start> {
    let mut starts = Vec::new();
    for line in fixture.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut fields = line.split_whitespace();
        assert_eq!(
            fields.next(),
            Some("S"),
            "expected 'S' header row: {line:?}"
        );
        let seed: i64 = fields.next().expect("seed").parse().expect("seed");
        let cx: i32 = fields.next().expect("cx").parse().expect("cx");
        let cz: i32 = fields.next().expect("cz").parse().expect("cz");
        let attempts: usize = fields.next().expect("attempts").parse().expect("attempts");
        let count: usize = fields.next().expect("count").parse().expect("count");
        let next_long: i64 = fields.next().expect("nextLong").parse().expect("nextLong");
        assert!(
            fields.next().is_none(),
            "seed {seed} ({cx}, {cz}): trailing header fields"
        );
        assert!(
            attempts > 0,
            "seed {seed} ({cx}, {cz}): attempts must be > 0"
        );
        assert!(count > 0, "seed {seed} ({cx}, {cz}): count must be > 0");
        starts.push(Start {
            seed,
            cx,
            cz,
            attempts,
            count,
            next_long,
        });
    }
    starts
}

/// A fully planned stronghold start: the attempt count, the `nextLong` drawn
/// after the start, and every placed piece (including dead ends).
#[derive(Clone, Debug)]
pub struct Plan {
    #[cfg(test)]
    pub attempts: usize,
    #[cfg(test)]
    pub next_long: i64,
    pub pieces: Vec<Piece>,
}
impl Plan {
    pub(super) fn place(
        &mut self,
        c: &mut super::Columns,
        r: &mut super::JavaRandom,
        clip: Bounds,
    ) -> bool {
        let mut hit = false;
        self.pieces.retain(|&p| {
            if !p.bounds.intersects(clip) {
                return true;
            }
            hit = true;
            if p.id == "SHPR" {
                portal::place(p, c, r, clip);
                true
            } else {
                passages::place(p, c, r, clip)
            }
        });
        hit
    }
}

/// One placed stronghold piece.
#[derive(Clone, Copy, Debug)]
pub struct Piece {
    pub id: &'static str,
    pub depth: i32,
    pub orientation: i32,
    pub bounds: Bounds,
    pub door: i32,
    pub variant: i32,
}

mod exits;
mod geometry;
mod passages;
pub(super) mod portal;
#[cfg(test)]
mod portal_test;

/// The weighted piece list, in the order Java 1.7.10 draws from it.
///
/// Each entry is `(id, weight, limit, min_depth)`. A `limit` of `None` means
/// the piece is unlimited; `min_depth` gates the piece on the parent depth.
const WEIGHTS: &[(&str, i32, Option<usize>, i32)] = &[
    ("SHS", 40, None, 0),
    ("SHPH", 5, Some(5), 0),
    ("SHLT", 20, None, 0),
    ("SHRT", 20, None, 0),
    ("SHRC", 10, Some(6), 0),
    ("SHSSD", 5, Some(5), 0),
    ("SHSD", 5, Some(5), 0),
    ("SH5C", 5, Some(4), 0),
    ("SHCC", 5, Some(4), 0),
    ("SHLi", 10, Some(2), 5),
    ("SHPR", 20, Some(1), 6),
];

/// Plan a full stronghold start at chunk `(cx, cz)`.
///
/// Mirrors `StructureStrongholdStart` + `StructureStart`: the per-chunk
/// structure random seeds the whole start, the starting staircase (`SHStart`)
/// is placed first, and then pieces are grown from its exits until every
/// limited piece type is exhausted or the layout stops fitting. The whole
/// layout is shifted vertically after each attempt so the portal room can be
/// found, and the RNG is carried across attempts.
pub fn plan(seed: i64, multipliers: [i64; 2], cx: i32, cz: i32) -> Plan {
    let mut rng = super::start_random(seed, multipliers, cx, cz);
    for _attempts in 1usize.. {
        let x = cx * 16 + 2;
        let z = cz * 16 + 2;
        let start = Piece {
            id: "SHStart",
            depth: 0,
            orientation: rng.next_int_below(4),
            bounds: Bounds::new(x, 64, z, x + 4, 74, z + 4),
            door: 0,
            variant: 0,
        };
        let mut pieces = vec![start];
        let mut pending: Vec<Piece> = vec![];
        let mut used = [0; 11];
        let mut last = None;
        let mut parent = start;
        loop {
            for exit in exits::exits(parent) {
                if parent.depth > 50 || (exit[0] - x).abs() > 112 || (exit[2] - z).abs() > 112 {
                    continue;
                }
                let depth = parent.depth + 1;
                let available = |i: usize| WEIGHTS[i].2.is_none_or(|limit| used[i] < limit);
                if !(0..11).any(|i| available(i) && WEIGHTS[i].2.is_some()) {
                    continue;
                }
                let total = (0..11)
                    .filter(|&i| available(i))
                    .map(|i| WEIGHTS[i].1)
                    .sum();
                let mut pick = None;
                if depth == 1 {
                    pick = geometry::make("SH5C", depth, exit, &pieces, &mut rng);
                }
                if pick.is_none() {
                    'rolls: for _ in 0..5 {
                        let mut roll = rng.next_int_below(total);
                        for (i, &(id, weight, limit, min)) in WEIGHTS.iter().enumerate() {
                            if limit.is_some_and(|l| used[i] >= l) {
                                continue;
                            }
                            roll -= weight;
                            if roll >= 0 {
                                continue;
                            }
                            if last == Some(i) || depth < min {
                                continue 'rolls;
                            }
                            if let Some(p) = geometry::make(id, depth, exit, &pieces, &mut rng) {
                                pick = Some(p);
                                used[i] += 1;
                                last = Some(i);
                                break 'rolls;
                            }
                        }
                    }
                }
                if let Some(p) =
                    pick.or_else(|| geometry::make("SHFC", depth, exit, &pieces, &mut rng))
                {
                    pieces.push(p);
                    pending.push(p);
                }
            }
            if pending.is_empty() {
                break;
            }
            parent = pending.remove(rng.next_int_below(pending.len() as i32) as usize);
        }
        // Shift the whole layout vertically so the portal room can be found.
        let min_y = pieces.iter().map(|p| p.bounds.min_y).min().unwrap_or(64);
        let max_y = pieces.iter().map(|p| p.bounds.max_y).max().unwrap_or(74);
        let mut top = max_y - min_y + 2;
        if top < 53 {
            top += rng.next_int_below(53 - top);
        }
        let offset = top - max_y;
        for p in &mut pieces {
            p.bounds.min_y += offset;
            p.bounds.max_y += offset;
        }
        // Check for the portal room; if present, the start is complete.
        if pieces.iter().any(|p| p.id == "SHPR") {
            return Plan {
                #[cfg(test)]
                attempts: _attempts,
                #[cfg(test)]
                next_long: rng.next_long(),
                pieces,
            };
        }
    }
    unreachable!()
}
