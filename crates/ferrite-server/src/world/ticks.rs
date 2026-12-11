//! The world's scheduled block updates, neighbour notifications and random
//! tick selection (D13), as vanilla 1.7.10's `WorldServer` runs them. The
//! blocks' own reactions (falling sand, flowing water, redstone) are D14:
//! here a reaction is a call into [`super::blocks`] that does nothing yet.

use std::collections::{BTreeMap, HashMap};

use super::blocks;

/// `WorldServer.tickUpdates` runs at most this many scheduled updates a tick.
pub const MAX_PER_TICK: usize = 1000;

/// One `TileTicks` entry of a chunk file: a block update `t` ticks from the
/// save (negative when overdue), at priority `p`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TileTick {
    pub block: u16,
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub t: i32,
    pub p: i32,
}

/// A scheduled update (`NextTickListEntry`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scheduled {
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub block: u16,
    /// The world age (`Time`) it is due at.
    pub time: i64,
    pub priority: i32,
}

/// Vanilla's order: due time, then priority, then creation (`tickEntryID`).
type Key = (i64, i32, u64);

/// The pending updates: `pendingTickListEntriesTreeSet` and the hash set
/// that keeps one entry per position and block.
#[derive(Default)]
pub struct ScheduledTicks {
    queue: BTreeMap<Key, Scheduled>,
    at: HashMap<(i32, i32, i32), Vec<Key>>,
    /// `NextTickListEntry.nextTickEntryID`: every entry made takes one, also
    /// one that is dropped as a duplicate.
    next_id: u64,
}

impl ScheduledTicks {
    pub fn len(&self) -> usize {
        self.queue.len()
    }

    pub fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    /// `func_147454_a` once the chunk is known to be loaded, and
    /// `func_147446_b` (a `TileTicks` entry being loaded): an update of
    /// `block` at `now + delay`. An update for air (or an ID vanilla does
    /// not know) gets time 0 and priority 0, so it is due at once. Nothing
    /// is added when the same block already waits at that position.
    pub fn schedule(
        &mut self,
        (x, y, z): (i32, i32, i32),
        block: u16,
        delay: i32,
        priority: i32,
        now: i64,
    ) {
        let id = self.next_id;
        self.next_id += 1;
        let air = blocks::info(block).is_none_or(|_| block == 0);
        let (time, priority) = if air {
            (0, 0)
        } else {
            (now + i64::from(delay), priority)
        };
        let waiting = self.at.entry((x, y, z)).or_default();
        if waiting
            .iter()
            .any(|key| blocks::same_block(self.queue[key].block, block))
        {
            return;
        }
        let key = (time, priority, id);
        waiting.push(key);
        self.queue.insert(
            key,
            Scheduled {
                x,
                y,
                z,
                block,
                time,
                priority,
            },
        );
    }

    /// The first part of `tickUpdates`: up to [`MAX_PER_TICK`] updates due
    /// by `now`, in order, taken off the queue.
    pub fn take_due(&mut self, now: i64) -> Vec<Scheduled> {
        let mut due = Vec::new();
        while due.len() < MAX_PER_TICK {
            let Some(entry) = self.queue.first_entry() else {
                break;
            };
            if entry.get().time > now {
                break;
            }
            let (key, update) = entry.remove_entry();
            let position = (update.x, update.y, update.z);
            if let Some(waiting) = self.at.get_mut(&position) {
                waiting.retain(|other| *other != key);
                if waiting.is_empty() {
                    self.at.remove(&position);
                }
            }
            due.push(update);
        }
        due
    }

    /// `getPendingBlockUpdates(chunk, false)` as the chunk is written:
    /// the updates with x in `cx*16-2 .. cx*16+16`, z likewise, in queue
    /// order, `t` relative to `now`. The window reaches 2 blocks into the
    /// chunks at lower x and z, so updates near those borders are written
    /// to two chunk files.
    pub fn for_chunk(&self, cx: i32, cz: i32, now: i64) -> Vec<TileTick> {
        let (x0, z0) = (cx * 16 - 2, cz * 16 - 2);
        let inside = |x: i32, z: i32| (x0..x0 + 18).contains(&x) && (z0..z0 + 18).contains(&z);
        self.queue
            .values()
            .filter(|update| inside(update.x, update.z))
            .map(|update| TileTick {
                block: if blocks::info(update.block).is_some() {
                    update.block
                } else {
                    0
                },
                x: update.x,
                y: update.y,
                z: update.z,
                t: (update.time - now) as i32,
                p: update.priority,
            })
            .collect()
    }
}

/// `World.notifyBlocksOfNeighborChange`: the order in which the six
/// neighbours of a changed block hear of it.
pub const NEIGHBORS: [(i32, i32, i32); 6] = [
    (-1, 0, 0),
    (1, 0, 0),
    (0, -1, 0),
    (0, 1, 0),
    (0, 0, -1),
    (0, 0, 1),
];

/// The neighbours of `(x, y, z)` in [`NEIGHBORS`] order.
pub fn neighbors(x: i32, y: i32, z: i32) -> [(i32, i32, i32); 6] {
    NEIGHBORS.map(|(dx, dy, dz)| (x + dx, y + dy, z + dz))
}

/// `WorldServer.updateLCG`: picks the blocks of random ticks.
pub struct UpdateLcg(i32);

impl UpdateLcg {
    pub fn new(seed: i32) -> Self {
        Self(seed)
    }

    /// The next step: `updateLCG = updateLCG * 3 + 1013904223`, then
    /// `updateLCG >> 2`.
    pub fn step(&mut self) -> i32 {
        self.0 = self.0.wrapping_mul(3).wrapping_add(1_013_904_223);
        self.0 >> 2
    }

    /// One random-tick pick inside a section: local (x, y, z).
    pub fn pick(&mut self) -> (i32, i32, i32) {
        let k = self.step();
        (k & 15, k >> 16 & 15, k >> 8 & 15)
    }
}

/// Random ticks per section and tick (`func_147456_g`'s `i3 < 3`).
pub const RANDOM_TICKS_PER_SECTION: usize = 3;

/// `java.util.Random`, for the draws vanilla's tick makes from
/// `World.rand` (vanilla seeds it from the clock; this server from the
/// world seed, so that a run can be repeated).
pub struct JavaRandom(i64);

impl JavaRandom {
    const MULTIPLIER: i64 = 0x5_DEEC_E66D;

    pub fn new(seed: i64) -> Self {
        Self((seed ^ Self::MULTIPLIER) & ((1 << 48) - 1))
    }

    fn next(&mut self, bits: u32) -> i32 {
        self.0 = (self.0.wrapping_mul(Self::MULTIPLIER).wrapping_add(0xB)) & ((1 << 48) - 1);
        (self.0 >> (48 - bits)) as i32
    }

    pub fn next_float(&mut self) -> f32 {
        self.next(24) as f32 / (1 << 24) as f32
    }

    pub fn next_int(&mut self) -> i32 {
        self.next(32)
    }

    pub fn next_int_below(&mut self, bound: i32) -> i32 {
        assert!(bound > 0);
        if (bound as u32).is_power_of_two() {
            return ((i64::from(bound) * i64::from(self.next(31))) >> 31) as i32;
        }
        loop {
            let bits = self.next(31);
            let value = bits % bound;
            // Java relies on int overflow here.
            if bits.wrapping_sub(value).wrapping_add(bound - 1) >= 0 {
                return value;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STONE: u16 = 1;
    const SAND: u16 = 12;

    #[test]
    fn due_updates_come_by_time_then_priority_then_creation() {
        let mut ticks = ScheduledTicks::default();
        ticks.schedule((0, 0, 0), STONE, 5, 0, 100);
        ticks.schedule((1, 0, 0), STONE, 3, 0, 100);
        ticks.schedule((2, 0, 0), STONE, 5, -1, 100);
        ticks.schedule((3, 0, 0), STONE, 5, 0, 100);
        assert!(ticks.take_due(102).is_empty());
        let order = |due: Vec<Scheduled>| due.iter().map(|u| u.x).collect::<Vec<_>>();
        assert_eq!(order(ticks.take_due(103)), [1]);
        assert_eq!(order(ticks.take_due(110)), [2, 0, 3]);
        assert!(ticks.is_empty());
    }

    #[test]
    fn one_update_per_position_and_block() {
        let mut ticks = ScheduledTicks::default();
        ticks.schedule((0, 0, 0), STONE, 5, 0, 0);
        ticks.schedule((0, 0, 0), STONE, 1, 0, 0); // dropped: stone waits there
        ticks.schedule((0, 0, 0), SAND, 2, 0, 0); // another block: kept
        ticks.schedule((0, 0, 0), 94, 2, 0, 0);
        ticks.schedule((0, 0, 0), 93, 9, 0, 0); // the other repeater form: dropped
        let due = ticks.take_due(10);
        let found: Vec<_> = due.iter().map(|u| (u.block, u.time)).collect();
        assert_eq!(found, [(SAND, 2), (94, 2), (STONE, 5)]);
        // Once run, the position is free again.
        ticks.schedule((0, 0, 0), STONE, 1, 0, 10);
        assert_eq!(ticks.len(), 1);
    }

    #[test]
    fn air_and_unknown_blocks_are_due_at_once() {
        let mut ticks = ScheduledTicks::default();
        ticks.schedule((0, 0, 0), 0, 50, 3, 1000);
        ticks.schedule((1, 0, 0), 300, 50, 3, 1000);
        let due = ticks.take_due(0);
        assert_eq!(due.len(), 2);
        assert!(due.iter().all(|u| u.time == 0 && u.priority == 0));
    }

    #[test]
    fn a_tick_runs_at_most_a_thousand() {
        let mut ticks = ScheduledTicks::default();
        for x in 0..2500 {
            ticks.schedule((x, 0, 0), STONE, 1, 0, 0);
        }
        assert_eq!(ticks.take_due(1).len(), 1000);
        assert_eq!(ticks.take_due(1).len(), 1000);
        assert_eq!(ticks.take_due(1).len(), 500);
    }

    #[test]
    fn a_chunk_file_gets_updates_up_to_two_blocks_past_its_low_borders() {
        let mut ticks = ScheduledTicks::default();
        for (x, z) in [
            (-3, 0),
            (-2, 0),
            (-1, 5),
            (0, 0),
            (15, 15),
            (16, 0),
            (5, -2),
            (5, -3),
        ] {
            ticks.schedule((x, 64, z), STONE, 10, 0, 0);
        }
        let xz = |list: Vec<TileTick>| list.iter().map(|t| (t.x, t.z)).collect::<Vec<_>>();
        assert_eq!(
            xz(ticks.for_chunk(0, 0, 4)),
            [(-2, 0), (-1, 5), (0, 0), (15, 15), (5, -2)]
        );
        // (-2, 0) and (-1, 5) belong to chunk -1 as well.
        assert_eq!(xz(ticks.for_chunk(-1, 0, 4)), [(-3, 0), (-2, 0), (-1, 5)]);
        assert!(
            ticks
                .for_chunk(0, 0, 4)
                .iter()
                .all(|t| t.t == 6 && t.block == STONE)
        );
    }

    #[test]
    fn neighbours_hear_in_vanilla_order() {
        assert_eq!(
            neighbors(10, 64, -5),
            [
                (9, 64, -5),
                (11, 64, -5),
                (10, 63, -5),
                (10, 65, -5),
                (10, 64, -6),
                (10, 64, -4)
            ]
        );
    }

    #[test]
    fn update_lcg_follows_vanilla() {
        // updateLCG = updateLCG * 3 + 1013904223, worked by hand from 0.
        let mut lcg = UpdateLcg::new(0);
        assert_eq!(lcg.step(), 1_013_904_223 >> 2);
        let second = 1_013_904_223_i32
            .wrapping_mul(3)
            .wrapping_add(1_013_904_223);
        assert_eq!(lcg.step(), second >> 2);
        let mut lcg = UpdateLcg::new(0);
        let k = 1_013_904_223 >> 2;
        assert_eq!(lcg.pick(), (k & 15, k >> 16 & 15, k >> 8 & 15));
        // The shift keeps the sign, as Java's >> does.
        let mut lcg = UpdateLcg::new(-1_000_000_000);
        assert!(lcg.step() < 0);
    }

    #[test]
    fn java_random_matches_the_jdk() {
        // new Random(42).nextInt() and new Random(42).nextInt(10), from the JDK.
        assert_eq!(JavaRandom::new(42).next_int(), -1_170_105_035);
        assert_eq!(JavaRandom::new(42).next_int_below(10), 0);
        assert_eq!(JavaRandom::new(42).next_int_below(16), 11);
        // About half the draws below 2^30 + 1 are rejected through Java's
        // int overflow; the sum of 1000 draws from new Random(7), by the JDK.
        let mut random = JavaRandom::new(7);
        let sum: i64 = (0..1000)
            .map(|_| i64::from(random.next_int_below((1 << 30) + 1)))
            .sum();
        assert_eq!(sum, 534_268_838_476);
    }
}
