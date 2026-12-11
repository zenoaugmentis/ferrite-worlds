//! `BiomeDecorator.genDecorations` and the tree, plant and spring generators
//! it calls, then the hills extras (`BiomeGenHills.decorate`).
//!
//! `generateOres` already ran. A mutated biome uses its base biome's counts.
//! Virtual picks (tree, flower, grass) still dispatch on the biome that was
//! passed in, which for a mutated biome is the mutated one. Taiga M therefore
//! grows taiga trees and the default flower and tall grass.
//!
//! Oak and the big tree are not placed yet. Their own draws are skipped, so a
//! chunk that rolls one of them moves every later feature. Taiga type 0 and
//! the hills spruce do not roll them except on the rare hills branch.

use super::biomes::{self, Biome, Decoration, Kind};
use super::lakes::{is_air, is_solid, Columns};
use super::ores;
use crate::world::random::JavaRandom;

const STONE: u16 = 1;
const GRASS: u16 = 2;
const DIRT: u16 = 3;
const SAPLING: u16 = 6;
const LOG: u16 = 17;
const LEAVES: u16 = 18;
const SAND: u16 = 12;
const GRAVEL: u16 = 13;
const TALLGRASS: u16 = 31;
const YELLOW_FLOWER: u16 = 37;
const RED_FLOWER: u16 = 38;
const BROWN_MUSHROOM: u16 = 39;
const RED_MUSHROOM: u16 = 40;
const FARMLAND: u16 = 60;
const REEDS: u16 = 83;
const CLAY: u16 = 82;
const PUMPKIN: u16 = 86;
const SILVERFISH: u16 = 97;
const VINE: u16 = 106;
const EMERALD: u16 = 129;
const LEAVES2: u16 = 161;
const LOG2: u16 = 162;
const FLOWING_WATER: u16 = 8;
const STILL_WATER: u16 = 9;
const FLOWING_LAVA: u16 = 10;
/// Spruce and pine are leaf type 1. The decay bit is added later, when a log
/// replaces a leaf.
const NEEDLE_LEAVES: u8 = 1;

#[derive(Clone, Copy)]
enum Tree {
    Spruce,
    Pine,
    Oak,
    Big,
}

/// Decorates one chunk. `biome` is the id at block `(origin + 16, origin + 16)`.
pub fn decorate(columns: &mut Columns, random: &mut JavaRandom, origin_x: i32, origin_z: i32, biome: u8) {
    let biome = biomes::get(i32::from(biome));
    let counts = counts(biome);
    disks(columns, random, origin_x, origin_z, counts);
    trees(columns, random, origin_x, origin_z, biome, counts.trees);
    plants(columns, random, origin_x, origin_z, biome, counts);
    if counts.lakes {
        springs(columns, random, origin_x, origin_z);
    }
    if biome.kind == Kind::Hills {
        hills(columns, random, origin_x, origin_z);
    }
}

/// A mutated biome decorates with the base biome's `BiomeDecorator`.
fn counts(biome: &Biome) -> Decoration {
    match biome.kind {
        Kind::Mutated => biomes::get(i32::from(biome.base.expect("mutated biome names its base"))).decoration,
        _ => biome.decoration,
    }
}

fn disks(columns: &mut Columns, random: &mut JavaRandom, origin_x: i32, origin_z: i32, counts: Decoration) {
    // sandPerChunk2, then clay, then sandPerChunk (gravel in the sand shape).
    for _ in 0..counts.sand2 {
        let (x, z) = offset(random, origin_x, origin_z);
        let y = columns.top_solid(x, z);
        disk(columns, random, x, y, z, SAND, 7, 2, true);
    }
    for _ in 0..counts.clay {
        let (x, z) = offset(random, origin_x, origin_z);
        let y = columns.top_solid(x, z);
        disk(columns, random, x, y, z, CLAY, 4, 1, false);
    }
    for _ in 0..counts.sand {
        let (x, z) = offset(random, origin_x, origin_z);
        let y = columns.top_solid(x, z);
        disk(columns, random, x, y, z, GRAVEL, 6, 2, true);
    }
}

/// `WorldGenSand` (`sand` replaces grass) and `WorldGenClay` (vertical radius
/// 1, replaces dirt and clay). The radius draw is skipped when the surface
/// cell is not water.
fn disk(
    columns: &mut Columns,
    random: &mut JavaRandom,
    x: i32,
    y: i32,
    z: i32,
    block: u16,
    size: i32,
    vertical: i32,
    sand: bool,
) {
    if !is_water(columns.block(x, y, z).0) {
        return;
    }
    let radius = random.next_int_below(size - 2) + 2;
    for dx in -radius..=radius {
        for dz in -radius..=radius {
            if dx * dx + dz * dz > radius * radius {
                continue;
            }
            for dy in -vertical..=vertical {
                let id = columns.block(x + dx, y + dy, z + dz).0;
                let replace = if sand { id == DIRT || id == GRASS } else { id == DIRT || id == CLAY };
                if replace {
                    columns.set(x + dx, y + dy, z + dz, block, 0);
                }
            }
        }
    }
}

fn trees(columns: &mut Columns, random: &mut JavaRandom, origin_x: i32, origin_z: i32, biome: &Biome, per_chunk: i32) {
    let mut count = per_chunk;
    if random.next_int_below(10) == 0 {
        count += 1;
    }
    for _ in 0..count {
        let (x, z) = offset(random, origin_x, origin_z);
        let y = columns.height_of(x, z);
        match pick_tree(random, biome) {
            Tree::Spruce => {
                spruce(columns, random, x, y, z);
            }
            Tree::Pine => {
                pine(columns, random, x, y, z);
            }
            Tree::Oak | Tree::Big => {}
        }
    }
}

/// Tree picker. Hills uses its own, then the default oak. A mutated biome
/// delegates to the base (`BiomeGenMutated` does not override the picker
/// itself; taiga's picker runs for Taiga M). Taiga type 0 is one pine in
/// three. Mega taiga is not generated here.
fn pick_tree(random: &mut JavaRandom, biome: &Biome) -> Tree {
    let picker = match biome.kind {
        Kind::Mutated => biomes::get(i32::from(biome.base.expect("mutated biome names its base"))),
        _ => biome,
    };
    match picker.kind {
        Kind::Hills => {
            if random.next_int_below(3) > 0 {
                Tree::Spruce
            } else if random.next_int_below(10) == 0 {
                Tree::Big
            } else {
                Tree::Oak
            }
        }
        Kind::Taiga if picker.variant == 0 => {
            if random.next_int_below(3) == 0 {
                Tree::Pine
            } else {
                Tree::Spruce
            }
        }
        _ => {
            if random.next_int_below(10) == 0 {
                Tree::Big
            } else {
                Tree::Oak
            }
        }
    }
}

/// `WorldGenTaiga2`. The three height draws always run. A failed clearance
/// or a bad stump returns before the leaf-radius and trunk draws.
fn spruce(columns: &mut Columns, random: &mut JavaRandom, x: i32, y: i32, z: i32) -> bool {
    let height = random.next_int_below(4) + 6;
    let leaf_base = 1 + random.next_int_below(2);
    let layers = height - leaf_base;
    let radius_start = 2 + random.next_int_below(2);
    if y < 1 || y + height + 1 > 256 {
        return false;
    }
    let mut open = true;
    let mut yy = y;
    while yy <= y + height + 1 && open {
        let radius = if yy - y < leaf_base { 0 } else { radius_start };
        let mut bx = x - radius;
        while bx <= x + radius && open {
            let mut bz = z - radius;
            while bz <= z + radius && open {
                if !(0..256).contains(&yy) || !air_or_leaves(columns.block(bx, yy, bz).0) {
                    open = false;
                }
                bz += 1;
            }
            bx += 1;
        }
        yy += 1;
    }
    if !open {
        return false;
    }
    let ground = columns.block(x, y - 1, z).0;
    if !(ground == GRASS || ground == DIRT || ground == FARMLAND) || y >= 256 - height - 1 {
        return false;
    }
    columns.set(x, y - 1, z, DIRT, 0);
    let mut radius = random.next_int_below(2);
    let mut step = 1;
    let mut reset = 0;
    for layer in 0..=layers {
        let ly = y + height - layer;
        for bx in (x - radius)..=(x + radius) {
            for bz in (z - radius)..=(z + radius) {
                let (dx, dz) = ((bx - x).abs(), (bz - z).abs());
                if dx == radius && dz == radius && radius > 0 {
                    continue;
                }
                // `Block.j()` is the opaque flag. Leaves are opaque, so a
                // crown does not overwrite an earlier one.
                if !is_solid(columns.block(bx, ly, bz).0) {
                    columns.set(bx, ly, bz, LEAVES, NEEDLE_LEAVES);
                }
            }
        }
        if radius >= step {
            radius = reset;
            reset = 1;
            step += 1;
            if step > radius_start {
                step = radius_start;
            }
        } else {
            radius += 1;
        }
    }
    let shorten = random.next_int_below(3);
    for i in 0..(height - shorten) {
        let id = columns.block(x, y + i, z).0;
        if air_or_leaves(id) {
            columns.set(x, y + i, z, LOG, 1);
        }
    }
    true
}

/// `WorldGenTaiga1`. Every draw is up front. Clearance uses `canReplace`
/// (grass, dirt, logs, sapling, vine, air, leaves), which is wider than the
/// spruce material test.
fn pine(columns: &mut Columns, random: &mut JavaRandom, x: i32, y: i32, z: i32) -> bool {
    let height = random.next_int_below(5) + 7;
    let crown_at = height - random.next_int_below(2) - 3;
    let crown = height - crown_at;
    let radius_max = 1 + random.next_int_below(crown + 1);
    if y < 1 || y + height + 1 > 256 {
        return false;
    }
    let mut open = true;
    let mut yy = y;
    while yy <= y + height + 1 && open {
        let radius = if yy - y < crown_at { 0 } else { radius_max };
        let mut bx = x - radius;
        while bx <= x + radius && open {
            let mut bz = z - radius;
            while bz <= z + radius && open {
                if !(0..256).contains(&yy) || !can_replace(columns.block(bx, yy, bz).0) {
                    open = false;
                }
                bz += 1;
            }
            bx += 1;
        }
        yy += 1;
    }
    if !open {
        return false;
    }
    let ground = columns.block(x, y - 1, z).0;
    if !(ground == GRASS || ground == DIRT) || y >= 256 - height - 1 {
        return false;
    }
    columns.set(x, y - 1, z, DIRT, 0);
    let mut radius = 0;
    let mut ly = y + height;
    while ly >= y + crown_at {
        for bx in (x - radius)..=(x + radius) {
            for bz in (z - radius)..=(z + radius) {
                let (dx, dz) = ((bx - x).abs(), (bz - z).abs());
                if dx == radius && dz == radius && radius > 0 {
                    continue;
                }
                if !is_solid(columns.block(bx, ly, bz).0) {
                    columns.set(bx, ly, bz, LEAVES, NEEDLE_LEAVES);
                }
            }
        }
        if radius >= 1 && ly == y + crown_at + 1 {
            radius -= 1;
        } else if radius < radius_max {
            radius += 1;
        }
        ly -= 1;
    }
    for i in 0..height - 1 {
        let id = columns.block(x, y + i, z).0;
        if air_or_leaves(id) {
            columns.set(x, y + i, z, LOG, 1);
        }
    }
    true
}

fn plants(columns: &mut Columns, random: &mut JavaRandom, origin_x: i32, origin_z: i32, biome: &Biome, counts: Decoration) {
    for _ in 0..counts.flowers {
        let (x, z) = offset(random, origin_x, origin_z);
        let y = random.next_int_below(columns.height_of(x, z) + 32);
        let (id, meta) = flower(random, biome);
        if id != 0 {
            patch(columns, random, x, y, z, id, meta, 64, Stay::Plant);
        }
    }
    for _ in 0..counts.grass {
        let (x, z) = offset(random, origin_x, origin_z);
        let y = random.next_int_below(columns.height_of(x, z) * 2);
        let (id, meta) = tallgrass(random, biome);
        tall_patch(columns, random, x, y, z, id, meta);
    }
    // Dead bush, waterlily, cactus and big mushrooms draw nothing when their
    // count is 0. The two mushroom rolls below the count, the extra ten
    // reeds and the pumpkin roll always run.
    for _ in 0..counts.mushrooms {
        if random.next_int_below(4) == 0 {
            let (x, z) = offset(random, origin_x, origin_z);
            let y = columns.height_of(x, z);
            patch(columns, random, x, y, z, BROWN_MUSHROOM, 0, 64, Stay::Mushroom);
        }
        if random.next_int_below(8) == 0 {
            let (x, z) = offset(random, origin_x, origin_z);
            let y = random.next_int_below(columns.height_of(x, z) * 2);
            patch(columns, random, x, y, z, RED_MUSHROOM, 0, 64, Stay::Mushroom);
        }
    }
    if random.next_int_below(4) == 0 {
        let (x, z) = offset(random, origin_x, origin_z);
        let y = random.next_int_below(columns.height_of(x, z) * 2);
        patch(columns, random, x, y, z, BROWN_MUSHROOM, 0, 64, Stay::Mushroom);
    }
    if random.next_int_below(8) == 0 {
        let (x, z) = offset(random, origin_x, origin_z);
        let y = random.next_int_below(columns.height_of(x, z) * 2);
        patch(columns, random, x, y, z, RED_MUSHROOM, 0, 64, Stay::Mushroom);
    }
    for _ in 0..counts.reeds {
        let (x, z) = offset(random, origin_x, origin_z);
        let y = random.next_int_below(columns.height_of(x, z) * 2);
        reeds(columns, random, x, y, z);
    }
    for _ in 0..10 {
        let (x, z) = offset(random, origin_x, origin_z);
        let y = random.next_int_below(columns.height_of(x, z) * 2);
        reeds(columns, random, x, y, z);
    }
    if random.next_int_below(32) == 0 {
        let (x, z) = offset(random, origin_x, origin_z);
        let y = random.next_int_below(columns.height_of(x, z) * 2);
        pumpkin(columns, random, x, y, z);
    }
}

/// Default flower name: two yellow, one red. Taiga's picker is not used for
/// Taiga M, and hills does not override it.
fn flower(random: &mut JavaRandom, biome: &Biome) -> (u16, u8) {
    let _ = biome;
    if random.next_int_below(3) > 0 {
        (YELLOW_FLOWER, 0)
    } else {
        (RED_FLOWER, 0)
    }
}

/// Default tall grass is meta 1 and draws nothing. Taiga's fern roll is not
/// used for Taiga M.
fn tallgrass(random: &mut JavaRandom, biome: &Biome) -> (u16, u8) {
    let _ = (random, biome);
    (TALLGRASS, 1)
}

#[derive(Clone, Copy)]
enum Stay {
    Plant,
    Mushroom,
}

/// `WorldGenFlowers`: 64 tries, and each try draws all six offsets even when
/// the cell is rejected.
fn patch(columns: &mut Columns, random: &mut JavaRandom, x: i32, y: i32, z: i32, id: u16, meta: u8, tries: i32, stay: Stay) {
    for _ in 0..tries {
        let (nx, ny, nz) = scatter(random, x, y, z);
        if is_air(columns.block(nx, ny, nz).0) && stays(columns, nx, ny, nz, stay) {
            columns.set(nx, ny, nz, id, meta);
        }
    }
}

/// `WorldGenTallGrass` walks down through air and leaves, then 128 tries.
fn tall_patch(columns: &mut Columns, random: &mut JavaRandom, x: i32, mut y: i32, z: i32, id: u16, meta: u8) {
    while y > 0 && air_or_leaves(columns.block(x, y, z).0) {
        y -= 1;
    }
    patch(columns, random, x, y, z, id, meta, 128, Stay::Plant);
}

/// `WorldGenReed`. The height draw runs only after a water neighbour of the
/// block under the try is found. `canBlockStay` then stacks the plant.
fn reeds(columns: &mut Columns, random: &mut JavaRandom, x: i32, y: i32, z: i32) {
    for _ in 0..20 {
        let nx = x + random.next_int_below(4) - random.next_int_below(4);
        let nz = z + random.next_int_below(4) - random.next_int_below(4);
        if !is_air(columns.block(nx, y, nz).0) || !water_beside(columns, nx, y - 1, nz) {
            continue;
        }
        let band = random.next_int_below(3) + 1;
        let height = 2 + random.next_int_below(band);
        for i in 0..height {
            if reed_stay(columns, nx, y + i, nz) {
                columns.set(nx, y + i, nz, REEDS, 0);
            }
        }
    }
}

/// `WorldGenPumpkin`. The facing draw runs only when the block is placed.
fn pumpkin(columns: &mut Columns, random: &mut JavaRandom, x: i32, y: i32, z: i32) {
    for _ in 0..64 {
        let (nx, ny, nz) = scatter(random, x, y, z);
        if is_air(columns.block(nx, ny, nz).0) && columns.block(nx, ny - 1, nz).0 == GRASS {
            let facing = random.next_int_below(4) as u8;
            columns.set(nx, ny, nz, PUMPKIN, facing);
        }
    }
}

/// Fifty water springs, then twenty lava springs. A spring that fails the
/// stone pocket draws nothing further. A source has metadata 0, so its tick
/// does not draw. Overworld water then spreads one step at metadata 1, and
/// lava at metadata 2.
fn springs(columns: &mut Columns, random: &mut JavaRandom, origin_x: i32, origin_z: i32) {
    for _ in 0..50 {
        let x = origin_x + random.next_int_below(16) + 8;
        let band = random.next_int_below(248) + 8;
        let y = random.next_int_below(band);
        let z = origin_z + random.next_int_below(16) + 8;
        spring(columns, x, y, z, FLOWING_WATER, 1);
    }
    for _ in 0..20 {
        let x = origin_x + random.next_int_below(16) + 8;
        let inner = random.next_int_below(240) + 8;
        let mid = random.next_int_below(inner) + 8;
        let y = random.next_int_below(mid);
        let z = origin_z + random.next_int_below(16) + 8;
        spring(columns, x, y, z, FLOWING_LAVA, 2);
    }
}

fn spring(columns: &mut Columns, x: i32, y: i32, z: i32, flowing: u16, spread: u8) {
    if columns.block(x, y + 1, z).0 != STONE || columns.block(x, y - 1, z).0 != STONE {
        return;
    }
    let here = columns.block(x, y, z).0;
    if !is_air(here) && here != STONE {
        return;
    }
    let mut stone = 0;
    let mut air = 0;
    for (dx, dz) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
        let id = columns.block(x + dx, y, z + dz).0;
        if id == STONE {
            stone += 1;
        }
        if is_air(id) {
            air += 1;
        }
    }
    if stone == 3 && air == 1 {
        // The tick stores the still form, then `h` writes the flowing block
        // one step out with flag 3. That notification puts the source back.
        columns.set(x, y, z, flowing, 0);
        for (dx, dz) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
            if is_air(columns.block(x + dx, y, z + dz).0) {
                columns.set(x + dx, y, z + dz, flowing, spread);
            }
        }
    }
}

/// Single emerald blocks, then seven monster-egg veins. Coordinates have no
/// `+ 8`. The vein is `WorldGenMinable` of size 8.
fn hills(columns: &mut Columns, random: &mut JavaRandom, origin_x: i32, origin_z: i32) {
    let count = 3 + random.next_int_below(6);
    for _ in 0..count {
        let x = origin_x + random.next_int_below(16);
        let y = random.next_int_below(28) + 4;
        let z = origin_z + random.next_int_below(16);
        if columns.block(x, y, z).0 == STONE {
            columns.set(x, y, z, EMERALD, 0);
        }
    }
    for _ in 0..7 {
        let x = origin_x + random.next_int_below(16);
        let y = random.next_int_below(64);
        let z = origin_z + random.next_int_below(16);
        place_vein(columns, random, x, y, z);
    }
}

fn place_vein(columns: &mut Columns, random: &mut JavaRandom, x: i32, y: i32, z: i32) {
    let world = columns as *mut Columns;
    ores::vein(
        random,
        x,
        y,
        z,
        SILVERFISH,
        8,
        |x, y, z| {
            // SAFETY: the two callbacks do not run at the same time, and
            // neither holds a borrow of `columns` after it returns.
            unsafe { (0..256).contains(&y) && (*world).block(x, y, z).0 == STONE }
        },
        |x, y, z, id| unsafe { (*world).set(x, y, z, id, 0) },
    );
}

fn offset(random: &mut JavaRandom, origin_x: i32, origin_z: i32) -> (i32, i32) {
    (origin_x + random.next_int_below(16) + 8, origin_z + random.next_int_below(16) + 8)
}

fn scatter(random: &mut JavaRandom, x: i32, y: i32, z: i32) -> (i32, i32, i32) {
    let nx = x + random.next_int_below(8) - random.next_int_below(8);
    let ny = y + random.next_int_below(4) - random.next_int_below(4);
    let nz = z + random.next_int_below(8) - random.next_int_below(8);
    (nx, ny, nz)
}

fn stays(columns: &mut Columns, x: i32, y: i32, z: i32, stay: Stay) -> bool {
    if !(0..256).contains(&y) {
        return false;
    }
    match stay {
        Stay::Plant => matches!(columns.block(x, y - 1, z).0, GRASS | DIRT | FARMLAND),
        Stay::Mushroom => {
            let below = columns.block(x, y - 1, z).0;
            below == 110 || (is_solid(below) && below != LEAVES && below != LEAVES2 && full_light(columns, x, y, z) < 13)
        }
    }
}

fn full_light(columns: &Columns, x: i32, y: i32, z: i32) -> u8 {
    columns.sky(x, y, z).max(columns.block_light(x, y, z))
}

fn water_beside(columns: &mut Columns, x: i32, y: i32, z: i32) -> bool {
    is_water(columns.block(x - 1, y, z).0)
        || is_water(columns.block(x + 1, y, z).0)
        || is_water(columns.block(x, y, z - 1).0)
        || is_water(columns.block(x, y, z + 1).0)
}

fn reed_stay(columns: &mut Columns, x: i32, y: i32, z: i32) -> bool {
    let below = columns.block(x, y - 1, z).0;
    below == REEDS || matches!(below, GRASS | DIRT | SAND) && water_beside(columns, x, y - 1, z)
}

fn is_water(id: u16) -> bool {
    id == FLOWING_WATER || id == STILL_WATER
}

fn air_or_leaves(id: u16) -> bool {
    is_air(id) || id == LEAVES || id == LEAVES2
}

fn can_replace(id: u16) -> bool {
    air_or_leaves(id) || matches!(id, GRASS | DIRT | LOG | LOG2 | SAPLING | VINE)
}
