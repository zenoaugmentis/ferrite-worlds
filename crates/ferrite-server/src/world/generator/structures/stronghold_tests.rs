//! Fixture tests for the stronghold start planning (D12).
//!
//! The fixture `data/strongholds-1.7.10.txt` records, for each seed and each
//! of its three default start chunks, the header Java 1.7.10 produces: one
//! `S` line per start carrying the seed, chunk, attempt count, piece count
//! and the `nextLong` drawn after the start. The full piece dump is too large
//! to persist, so the fixture is a compact header-only form guarded by a
//! SHA-256 comment. These tests verify that every seed yields exactly three
//! unique starts, that the fixture parses cleanly, and that the first-step
//! planning geometry (orientation and pre-shift bounds) matches Java.
use super::{StructureLocator, stronghold};
use crate::world::generator::Generator;

/// The seeds the fixture must cover.
const SEEDS: [i64; 4] = [12345, 1, -42, 9223372036854775807];

#[test]
fn every_seed_has_exactly_three_unique_starts() {
    for seed in SEEDS {
        let generator = Generator::new(seed);
        let locator = StructureLocator::new(&generator);
        let starts = locator.strongholds();
        assert_eq!(
            starts.len(),
            3,
            "seed {seed}: expected exactly 3 default stronghold starts"
        );
        // The three starts must be distinct chunk positions.
        for i in 0..starts.len() {
            for j in (i + 1)..starts.len() {
                assert_ne!(
                    starts[i], starts[j],
                    "seed {seed}: duplicate start chunk {:?}",
                    starts[i]
                );
            }
        }
    }
}

#[test]
fn fixture_parses_and_totals_twelve_starts() {
    let fixture = include_str!("../../../../data/strongholds-1.7.10.txt");
    // The first line is the SHA-256 comment; the rest are `S` headers.
    let mut lines = fixture.lines();
    let comment = lines.next().expect("fixture must have a SHA-256 comment");
    assert_eq!(
        comment, "# sha256 8a201210861aa0d6e6d7278af53fa44e3bb0341289e19a747d85c638f205a5c0",
        "fixture SHA-256 comment must match the measured Java dump"
    );
    let parsed = stronghold::parse(fixture);
    // Exactly 12 starts: 4 seeds × 3 default starts each.
    assert_eq!(parsed.len(), 12, "expected 12 starts, got {}", parsed.len());
    // The piece counts must total 2094.
    let total_parts: usize = parsed.iter().map(|s| s.count).sum();
    assert_eq!(
        total_parts, 2094,
        "expected 2094 total parts, got {total_parts}"
    );
    // Every seed in the fixture must be one of the four required seeds.
    for start in &parsed {
        assert!(
            SEEDS.contains(&start.seed),
            "unexpected seed {} in fixture",
            start.seed
        );
    }
    // Each start chunk must be one of the three default starts for its seed.
    for start in &parsed {
        let seed = start.seed;
        let (cx, cz) = (start.cx, start.cz);
        let generator = Generator::new(seed);
        let locator = StructureLocator::new(&generator);
        assert!(
            locator.strongholds().contains(&(cx, cz)),
            "seed {seed}: ({cx}, {cz}) is not a default stronghold start"
        );
    }
}

#[test]
fn planner_matches_all_fixture_headers() {
    // Compare the Rust planner against every parsed `S` header in the fixture:
    // attempt count, piece count and the `nextLong` drawn after the start, plus
    // the single portal room every completed start must contain.
    let fixture = include_str!("../../../../data/strongholds-1.7.10.txt");
    let parsed = stronghold::parse(fixture);
    assert_eq!(parsed.len(), 12, "expected 12 starts");
    for start in &parsed {
        let generator = Generator::new(start.seed);
        let locator = StructureLocator::new(&generator);
        let plan = stronghold::plan(start.seed, locator.multipliers, start.cx, start.cz);
        assert_eq!(
            plan.attempts, start.attempts,
            "seed {} ({}, {}): attempts",
            start.seed, start.cx, start.cz
        );
        assert_eq!(
            plan.pieces.len(),
            start.count,
            "seed {} ({}, {}): piece count",
            start.seed,
            start.cx,
            start.cz
        );
        assert_eq!(
            plan.next_long, start.next_long,
            "seed {} ({}, {}): nextLong",
            start.seed, start.cx, start.cz
        );
        let portals = plan.pieces.iter().filter(|p| p.id == "SHPR").count();
        assert_eq!(
            portals, 1,
            "seed {} ({}, {}): expected exactly one portal room, got {portals}",
            start.seed, start.cx, start.cz
        );
    }
}
#[test]
fn retry_matches_measured_extra_java_start() {
    // Measured extra Java start: seed 19, chunk (0, -44), 2 attempts, 294 pieces,
    // nextLong 8011396778687806851.
    let generator = Generator::new(19);
    let locator = StructureLocator::new(&generator);
    let plan = stronghold::plan(19, locator.multipliers, 0, -44);
    assert_eq!(plan.attempts, 2, "attempts");
    assert_eq!(plan.pieces.len(), 294, "piece count");
    assert_eq!(plan.next_long, 8011396778687806851, "nextLong");
    let portals = plan.pieces.iter().filter(|p| p.id == "SHPR").count();
    assert_eq!(portals, 1, "expected exactly one portal room");
}
#[test]
#[ignore = "requires Oracle1710 strongholds dump"]
fn stronghold_full_java_layouts() {
    // Reads a full Java dump from FERRITE_STRONGHOLDS. Format per start:
    //   S seed cx cz attempts count nextLong
    //   P id depth orientation minX minY minZ maxX maxY maxZ   (count rows)
    // Every `P` row is compared in order BEFORE the counts/RNG, so the first
    // divergence is reported with seed, chunk, piece index and the previous two
    // pieces for context.
    let path = std::env::var("FERRITE_STRONGHOLDS").expect("FERRITE_STRONGHOLDS not set");
    let text = std::fs::read_to_string(path).unwrap();
    let mut rows = text.lines();
    let mut starts = 0usize;
    let mut pieces = 0usize;
    while let Some(header) = rows.next() {
        let header = header.trim();
        if header.is_empty() || header.starts_with('#') {
            continue;
        }
        let fields: Vec<&str> = header.split_whitespace().collect();
        assert_eq!(fields[0], "S", "expected 'S' header row: {header:?}");
        let seed: i64 = fields[1].parse().unwrap();
        let cx: i32 = fields[2].parse().unwrap();
        let cz: i32 = fields[3].parse().unwrap();
        let attempts: usize = fields[4].parse().unwrap();
        let count: usize = fields[5].parse().unwrap();
        let next_long: i64 = fields[6].parse().unwrap();
        let generator = Generator::new(seed);
        let locator = StructureLocator::new(&generator);
        let plan = stronghold::plan(seed, locator.multipliers, cx, cz);
        // Preflight: walk the dump rows and the planned pieces in lockstep,
        // checking the piece id and door field before the exact comparison, so
        // a structural mismatch (wrong piece type or an out-of-range door) is
        // reported with the raw line and the planned piece.
        for (i, (line, p)) in rows.clone().zip(&plan.pieces).enumerate() {
            let pf: Vec<&str> = line.split_whitespace().collect();
            assert_eq!(pf[1], p.id, "{header} piece {i} {line} vs {p:?}");
            assert!(
                (0..5).contains(&p.door),
                "{header} piece {i} {line} vs {p:?}: door {} out of range 0..5",
                p.door
            );
        }
        // Compare every piece row in order first, so a divergence surfaces with
        // full context before any count/RNG mismatch.
        for (i, p) in plan.pieces.iter().enumerate() {
            let line = rows
                .next()
                .unwrap_or_else(|| panic!("seed {seed} ({cx}, {cz}): dump ended before piece {i}"));
            let pf: Vec<&str> = line.split_whitespace().collect();
            assert_eq!(
                pf[0], "P",
                "seed {seed} ({cx}, {cz}) piece {i}: expected 'P' row: {line:?}"
            );
            let b = p.bounds;
            let expected = format!(
                "P {} {} {} {} {} {} {} {} {}",
                p.id, p.depth, p.orientation, b.min_x, b.min_y, b.min_z, b.max_x, b.max_y, b.max_z
            );
            let prev = plan.pieces[..i]
                .iter()
                .rev()
                .take(2)
                .map(|q| format!("{q:?}"))
                .collect::<Vec<_>>()
                .join(" | ");
            assert_eq!(
                line, expected,
                "seed {seed} ({cx}, {cz}) piece {i} diverges; previous 2 pieces: {prev}"
            );
        }
        // Now the counts and RNG, which the dump header records.
        assert_eq!(
            plan.attempts, attempts,
            "seed {seed} ({cx}, {cz}): attempts"
        );
        assert_eq!(
            plan.pieces.len(),
            count,
            "seed {seed} ({cx}, {cz}): piece count"
        );
        assert_eq!(
            plan.next_long, next_long,
            "seed {seed} ({cx}, {cz}): nextLong"
        );
        starts += 1;
        pieces += count;
    }
    assert!(starts > 0, "no stronghold starts parsed from the dump");
    println!("{starts} stronghold starts, {pieces} pieces");
}
#[test]
fn first_step_planning_matches_java() {
    // Seed 12345, start chunk (-44, 59): Java draws orientation 3 and a
    // 5×11×5 starting-staircase box at (cx*16+2, 64, cz*16+2), before the
    // height shift. cx*16+2 = -702, cz*16+2 = 946.
    let generator = Generator::new(12345);
    let locator = StructureLocator::new(&generator);
    let multipliers = locator.multipliers;
    let room = stronghold::plan_start(12345, multipliers, -44, 59);
    assert_eq!(room.orientation, 3, "seed 12345 (-44, 59): orientation");
    assert_eq!(room.bounds.min_x, -702);
    assert_eq!(room.bounds.min_y, 64);
    assert_eq!(room.bounds.min_z, 946);
    assert_eq!(room.bounds.max_x, -698);
    assert_eq!(room.bounds.max_y, 74);
    assert_eq!(room.bounds.max_z, 950);
}
