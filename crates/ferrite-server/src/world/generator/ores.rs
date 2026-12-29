//! `BiomeDecorator.generateOres` and `WorldGenMinable` (D12).
//!
//! A vein's draws do not depend on the blocks; only stone is replaced, and
//! a cell outside the world (`y` not in `0..256`) is air. This is the ore
//! pass at the start of `decorate`. `ChunkProviderGenerate.populate` still
//! runs structures, lakes and dungeons before it, so a chunk is not
//! decorated with these ores until that prefix exists.
//!
//! `tools/DumpOres1710.java` runs the same pass with the server jar's
//! `MathHelper`.

use super::caves::{floor, sin};
use super::terrain::{DIRT, GRAVEL};
use crate::world::random::JavaRandom;

const COAL: u16 = 16;
const IRON: u16 = 15;
const GOLD: u16 = 14;
const REDSTONE: u16 = 73;
const DIAMOND: u16 = 56;
const LAPIS: u16 = 21;

/// The random `ChunkProviderGenerate.populate` installs before structures,
/// lakes and decoration. `mapFeatures` is still off here: a structure that
/// intersects the chunk draws more, and then the ores move.
pub fn decoration_random(seed: i64, cx: i32, cz: i32) -> JavaRandom {
    let mut random = JavaRandom::new(seed);
    let a = random.next_long() / 2 * 2 + 1;
    let b = random.next_long() / 2 * 2 + 1;
    random.set_seed(
        i64::from(cx)
            .wrapping_mul(a)
            .wrapping_add(i64::from(cz).wrapping_mul(b))
            ^ seed,
    );
    random
}

/// `WorldGenMinable.generate`. `is_stone` is vanilla's
/// `isReplaceableOreGen` for the stone target: false outside the world.
/// Hills decoration places silverfish veins with the same generator.
pub(super) fn vein(
    random: &mut JavaRandom,
    x: i32,
    y: i32,
    z: i32,
    ore: u16,
    size: i32,
    mut is_stone: impl FnMut(i32, i32, i32) -> bool,
    mut set: impl FnMut(i32, i32, i32, u16),
) {
    let angle = random.next_float() * std::f32::consts::PI;
    // `(float)(at + 8) + sin * (float)size / 8`, added as floats, then widened.
    let end = |at: i32, wave: f32| f64::from(at as f32 + wave * size as f32 / 8.0);
    let x0 = end(x + 8, sin(angle));
    let x1 = end(x + 8, -sin(angle));
    let z0 = end(z + 8, super::caves::cos(angle));
    let z1 = end(z + 8, -super::caves::cos(angle));
    let y0 = f64::from(y + random.next_int_below(3) - 2);
    let y1 = f64::from(y + random.next_int_below(3) - 2);
    for step in 0..=size {
        let t = f64::from(step) / f64::from(size);
        let cx = x0 + (x1 - x0) * t;
        let cy = y0 + (y1 - y0) * t;
        let cz = z0 + (z1 - z0) * t;
        let wobble = random.next_double() * f64::from(size) / 16.0;
        let sine = sin(step as f32 * std::f32::consts::PI / size as f32);
        let radius = f64::from(sine + 1.0) * wobble + 1.0;
        let half = radius / 2.0;
        let (min_x, max_x) = (floor(cx - half), floor(cx + half));
        let (min_y, max_y) = (floor(cy - half), floor(cy + half));
        let (min_z, max_z) = (floor(cz - half), floor(cz + half));
        for bx in min_x..=max_x {
            let sx = (f64::from(bx) + 0.5 - cx) / half;
            if sx * sx >= 1.0 {
                continue;
            }
            for by in min_y..=max_y {
                let sy = (f64::from(by) + 0.5 - cy) / half;
                if sx * sx + sy * sy >= 1.0 {
                    continue;
                }
                for bz in min_z..=max_z {
                    let sz = (f64::from(bz) + 0.5 - cz) / half;
                    if sx * sx + sy * sy + sz * sz >= 1.0 {
                        continue;
                    }
                    if is_stone(bx, by, bz) {
                        set(bx, by, bz, ore);
                    }
                }
            }
        }
    }
}

/// `genStandardOre1`: `count` veins, `y` in `min_y..max_y`.
fn ore1(
    random: &mut JavaRandom,
    count: i32,
    ore: u16,
    size: i32,
    min_y: i32,
    max_y: i32,
    origin_x: i32,
    origin_z: i32,
    is_stone: &mut impl FnMut(i32, i32, i32) -> bool,
    set: &mut impl FnMut(i32, i32, i32, u16),
) {
    for _ in 0..count {
        let x = origin_x + random.next_int_below(16);
        let y = random.next_int_below(max_y - min_y) + min_y;
        let z = origin_z + random.next_int_below(16);
        vein(random, x, y, z, ore, size, &mut *is_stone, &mut *set);
    }
}

/// Dirt, gravel and the eight ores of a normal biome, at block origin
/// `(origin_x, origin_z)` (`chunkX * 16`, `chunkZ * 16`).
pub fn generate_ores(
    random: &mut JavaRandom,
    origin_x: i32,
    origin_z: i32,
    mut is_stone: impl FnMut(i32, i32, i32) -> bool,
    mut set: impl FnMut(i32, i32, i32, u16),
) {
    let mut stone = |x, y, z| (0..256).contains(&y) && is_stone(x, y, z);
    ore1(
        random, 20, DIRT, 32, 0, 256, origin_x, origin_z, &mut stone, &mut set,
    );
    ore1(
        random, 10, GRAVEL, 32, 0, 256, origin_x, origin_z, &mut stone, &mut set,
    );
    ore1(
        random, 20, COAL, 16, 0, 128, origin_x, origin_z, &mut stone, &mut set,
    );
    ore1(
        random, 20, IRON, 8, 0, 64, origin_x, origin_z, &mut stone, &mut set,
    );
    ore1(
        random, 2, GOLD, 8, 0, 32, origin_x, origin_z, &mut stone, &mut set,
    );
    ore1(
        random, 8, REDSTONE, 7, 0, 16, origin_x, origin_z, &mut stone, &mut set,
    );
    ore1(
        random, 1, DIAMOND, 7, 0, 16, origin_x, origin_z, &mut stone, &mut set,
    );
    // `genStandardOre2(1, lapis, 16, 16)`: two draws of 16 and no shift.
    let x = origin_x + random.next_int_below(16);
    let y = random.next_int_below(16) + random.next_int_below(16);
    let z = origin_z + random.next_int_below(16);
    vein(random, x, y, z, LAPIS, 6, &mut stone, &mut set);
}

#[cfg(test)]
mod tests {
    use super::*;

    const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const FNV_PRIME: u64 = 0x100_0000_01b3;

    fn mix(hash: &mut u64, value: i32) {
        *hash ^= u64::from(value as u32);
        *hash = hash.wrapping_mul(FNV_PRIME);
    }

    /// `tools/DumpOres1710.java` against `minecraft_server.1.7.10.jar`.
    #[test]
    fn standard_ores_match_the_server_jar() {
        let mut seeded = decoration_random(12_345, 3, -2);
        assert_eq!(seeded.next_int(), -1_529_284_029);

        let mut placed = 0;
        let mut hash = FNV_OFFSET;
        vein(
            &mut JavaRandom::new(1),
            8,
            16,
            8,
            DIAMOND,
            7,
            |_, y, _| (0..256).contains(&y),
            |x, y, z, id| {
                placed += 1;
                mix(&mut hash, x);
                mix(&mut hash, y);
                mix(&mut hash, z);
                mix(&mut hash, i32::from(id));
            },
        );
        assert_eq!((placed, hash), (12, 8_297_682_014_849_184_141));

        placed = 0;
        hash = FNV_OFFSET;
        generate_ores(
            &mut decoration_random(12_345, 0, 0),
            0,
            0,
            |_, _, _| true,
            |x, y, z, id| {
                placed += 1;
                mix(&mut hash, x);
                mix(&mut hash, y);
                mix(&mut hash, z);
                mix(&mut hash, i32::from(id));
            },
        );
        assert_eq!((placed, hash), (14_100, 16_178_509_494_263_224_548));
    }

    #[test]
    fn a_vein_does_not_replace_other_blocks_or_change_its_draws() {
        let after = |stone: bool| {
            let mut random = decoration_random(7, 1, 1);
            generate_ores(&mut random, 16, 32, |_, _, _| stone, |_, _, _, _| {});
            random.next_int()
        };
        assert_eq!(after(true), after(false));
    }

    #[test]
    fn stone_keeps_a_block_the_vein_does_not_own() {
        let mut kept = true;
        vein(
            &mut JavaRandom::new(1),
            8,
            16,
            8,
            DIAMOND,
            7,
            |_, _, _| false,
            |_, _, _, _| kept = false,
        );
        assert!(kept);
    }
}
