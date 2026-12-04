//! Where a new player appears, as vanilla 1.7.10 places them (D08).
//!
//! Vanilla takes the world spawn, moves it by a random offset of up to
//! `max(5, spawn-protection − 6)` blocks on X and Z (not in Adventure mode),
//! puts the feet on top of the highest block whose material blocks movement
//! (`getTopSolidOrLiquidBlock`; leaves do not count), and raises the player
//! while they would collide with a block.

use super::Chunk;

/// Vanilla's default `spawn-protection` in server.properties.
pub const DEFAULT_SPAWN_PROTECTION: i32 = 16;
/// The largest accepted `spawn-protection`: the 1.7.10 world ends at
/// ±30 000 000 blocks, so a wider offset has no meaning.
pub const MAX_SPAWN_PROTECTION: i32 = 30_000_000;

/// The half-width of vanilla's random spawn offset. Zero or negative
/// protection (off in vanilla) gives the minimum of 5.
pub fn fuzz_radius(spawn_protection: i32) -> i32 {
    spawn_protection
        .min(MAX_SPAWN_PROTECTION)
        .saturating_sub(6)
        .max(5)
}

/// Vanilla block IDs (1.7.10) whose material does not block movement:
/// air, plants, vines, liquids, fire, portals, circuits (rails, torches,
/// redstone, ladders, levers, buttons, repeaters, comparators, tripwire,
/// flower pots, skulls), snow layer, web and carpet. IDs outside vanilla
/// (mods) count as blocking.
const NON_BLOCKING: &[u16] = &[
    0, // air
    6, 31, 32, 37, 38, 39, 40, 59, 83, 104, 105, 106, 111, 115, 127, 141, 142,
    175, // plants, vine
    8, 9, 10, 11, // water, lava
    51, 90, 119, // fire, portals
    27, 28, 50, 55, 65, 66, 69, 75, 76, 77, 93, 94, 131, 132, 140, 143, 144, 149, 150,
    157, // circuits
    78, 30, 171, // snow layer, web, carpet
];
const LEAVES: &[u16] = &[18, 161];
/// Blocks that block movement by material but have no collision box.
const NO_COLLISION: &[u16] = &[63, 68, 70, 72, 147, 148]; // signs, pressure plates
/// Blocks with a collision box although their material does not block movement.
const THIN_COLLISION: &[u16] = &[65, 111, 144]; // ladder, lily pad, skull

/// Whether vanilla's `Material.blocksMovement()` is true for this block.
pub fn blocks_movement(id: u16) -> bool {
    !NON_BLOCKING.contains(&id)
}

/// Whether a player standing in this block would collide with it.
fn collides(id: u16, meta: u8) -> bool {
    if id == 78 {
        // Snow layer: a box of (meta & 7) / 8 blocks; layer 0 has no height.
        return meta & 7 != 0;
    }
    (blocks_movement(id) && !NO_COLLISION.contains(&id))
        || LEAVES.contains(&id)
        || THIN_COLLISION.contains(&id)
}

/// Vanilla `getTopSolidOrLiquidBlock`: one above the highest block that
/// blocks movement and is not leaves, scanning down from the top of the
/// highest stored section. `-1` when there is none. `x` and `z` are local.
pub fn top_solid(chunk: &Chunk, x: i32, z: i32) -> i32 {
    let Some(top) = chunk.top_section() else {
        return -1;
    };
    let mut y = top as i32 * 16 + 15;
    while y > 0 {
        if let Some(block) = chunk.block(x, y, z)
            && blocks_movement(block.id)
            && !LEAVES.contains(&block.id)
        {
            return y + 1;
        }
        y -= 1;
    }
    -1
}

/// Feet Y for a player put at `top_solid` in this column: raised by whole
/// blocks while the 1.8-block-tall player overlaps a colliding block.
pub fn spawn_y(chunk: &Chunk, x: i32, z: i32) -> i32 {
    let mut y = top_solid(chunk, x, z);
    let blocked = |y: i32| {
        chunk
            .block(x, y, z)
            .is_some_and(|block| collides(block.id, block.meta))
    };
    while y < 256 && (blocked(y) || blocked(y + 1)) {
        y += 1;
    }
    y
}

/// A small PRNG for the spawn offset: vanilla's offset is random as well,
/// so only the range has to match. xorshift64*.
pub struct SpawnRandom(u64);

impl SpawnRandom {
    pub fn from_clock() -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0x9e37_79b9_7f4a_7c15, |elapsed| elapsed.as_nanos() as u64);
        Self(nanos | 1)
    }

    /// Uniform in `0..bound`, like Java's `Random.nextInt(bound)`.
    pub fn next_int(&mut self, bound: i32) -> i32 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        let value = self.0.wrapping_mul(0x2545_f491_4f6c_dd1d);
        ((value >> 33) % bound.max(1) as u64) as i32
    }

    /// Vanilla's offset: `nextInt(2k) - k`, i.e. `-k..k`.
    pub fn offset(&mut self, radius: i32) -> i32 {
        self.next_int(radius.saturating_mul(2)) - radius
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn material_table_spot_checks() {
        for solid in [1, 2, 3, 12, 17, 20, 44, 53, 54, 63, 81, 85, 89] {
            assert!(blocks_movement(solid), "{solid} blocks movement");
        }
        for open in [0, 8, 9, 31, 37, 50, 55, 78, 106, 171, 175] {
            assert!(!blocks_movement(open), "{open} does not block movement");
        }
        // Leaves block movement but getTopSolidOrLiquidBlock skips them.
        assert!(blocks_movement(18) && collides(18, 0));
        assert!(!collides(63, 0) && collides(65, 0) && !collides(78, 0) && collides(78, 1));
        // Unknown (modded) IDs count as solid.
        assert!(blocks_movement(4095));
    }

    #[test]
    fn offset_stays_in_vanilla_range() {
        assert_eq!(fuzz_radius(DEFAULT_SPAWN_PROTECTION), 10);
        assert_eq!(fuzz_radius(0), 5);
        // Extremes do not overflow (debug builds panic on overflow).
        assert_eq!(fuzz_radius(i32::MIN), 5);
        assert_eq!(fuzz_radius(i32::MAX), MAX_SPAWN_PROTECTION - 6);
        let mut wide = SpawnRandom::from_clock();
        for radius in [fuzz_radius(i32::MAX), i32::MAX] {
            let offset = wide.offset(radius);
            assert!((-radius..radius).contains(&offset));
        }
        let mut random = SpawnRandom(42);
        let offsets: Vec<i32> = (0..2000).map(|_| random.offset(10)).collect();
        assert!(offsets.iter().all(|offset| (-10..10).contains(offset)));
        assert!(offsets.contains(&-10) && offsets.contains(&9));
    }
}
