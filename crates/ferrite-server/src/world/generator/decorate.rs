//! `BiomeDecorator.genDecorations` and the tree, plant and spring generators
//! it calls, then the hills extras (`BiomeGenHills.decorate`).
//!
//! A mutated biome uses its base biome's counts.
//! Virtual picks (tree, flower, grass) still dispatch on the biome that was
//! passed in, which for a mutated biome is the mutated one. Taiga M therefore
//! grows taiga trees and the default flower and tall grass.
//!

use super::biomes::{self, Biome, Decoration, Kind};
use super::lakes::{Columns, is_air, is_solid};
use super::ores;
use crate::world::random::JavaRandom;
mod dark;
mod ground;
mod ice;
mod mega;
mod mushroom;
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
    Birch(bool),
    Swamp,
    Big,
    Shrub,
    Jungle(i32),
    GiantJungle,
    Acacia,
    Mega(bool),
}

/// Decorates one chunk. `biome` is the id at block `(origin + 16, origin + 16)`.
pub fn decorate(
    columns: &mut Columns,
    random: &mut JavaRandom,
    origin_x: i32,
    origin_z: i32,
    biome: u8,
) {
    let biome = biomes::get(i32::from(biome));
    // A mutated forest decorates as its base biome (Java 1.7.10 behaviour).
    let biome = if biome.kind == Kind::ForestM {
        biomes::get(i32::from(
            biome.base.expect("mutated forest names its base"),
        ))
    } else {
        biome
    };
    let mut counts = counts(biome);
    // These biome-specific draws precede even the first ore vein.
    match biome.kind {
        Kind::Snow => {
            if biome.variant == 1 {
                ice::decorate(columns, random, origin_x, origin_z);
            }
        }
        Kind::Forest => {
            if biome.variant == 3 {
                for i in 0..4 {
                    for j in 0..4 {
                        let x = origin_x + i * 4 + 1 + 8 + random.next_int_below(3);
                        let z = origin_z + j * 4 + 1 + 8 + random.next_int_below(3);
                        let y = columns.height_of(x, z);
                        if random.next_int_below(20) == 0 {
                            mushroom::grow(columns, random, x, y, z);
                        } else if random.next_int_below(3) > 0 {
                            dark::grow(columns, random, x, y, z);
                        } else {
                            let tree = if random.next_int_below(5) == 0 {
                                Tree::Birch(false)
                            } else {
                                Tree::Oak
                            };
                            broadleaf(columns, random, x, y, z, tree);
                        }
                    }
                }
            }
            let patches = random.next_int_below(5) - 3 + if biome.variant == 1 { 2 } else { 0 };
            for _ in 0..patches {
                let meta = [1, 4, 5][random.next_int_below(3) as usize];
                for _ in 0..5 {
                    if double_plants(columns, random, origin_x, origin_z, meta) {
                        break;
                    }
                }
            }
        }
        Kind::Taiga => {
            if biome.variant != 0 {
                ground::boulders(columns, random, origin_x, origin_z);
            }
            for _ in 0..7 {
                double_plants(columns, random, origin_x, origin_z, 3);
            }
        }
        Kind::Savanna => {
            for _ in 0..7 {
                double_plants(columns, random, origin_x, origin_z, 2);
            }
        }
        Kind::Plains => {
            if flower_noise(origin_x + 8, origin_z + 8) < -0.8 {
                counts.flowers = 15;
                counts.grass = 5;
            } else {
                counts.flowers = 4;
                counts.grass = 10;
                for _ in 0..7 {
                    double_plants(columns, random, origin_x, origin_z, 2);
                }
            }
            if biome.variant == 1 {
                for _ in 0..10 {
                    double_plants(columns, random, origin_x, origin_z, 0);
                }
            }
        }
        _ => {}
    }
    super::populate::place_ores(columns, random, origin_x, origin_z);
    disks(columns, random, origin_x, origin_z, counts);
    trees(columns, random, origin_x, origin_z, biome, counts.trees);
    for _ in 0..counts.big_mushrooms {
        let (x, z) = offset(random, origin_x, origin_z);
        let y = columns.height_of(x, z);
        mushroom::grow(columns, random, x, y, z);
    }
    plants(columns, random, origin_x, origin_z, biome, counts);
    if counts.lakes {
        springs(columns, random, origin_x, origin_z);
    }
    if biome.kind == Kind::Jungle {
        let (x, z) = offset(random, origin_x, origin_z);
        let y = random.next_int_below(columns.height_of(x, z) * 2);
        for _ in 0..64 {
            let (a, b, c) = scatter(random, x, y, z);
            if matches!(columns.block(a, b, c).0, 0 | TALLGRASS | VINE | 32 | 78)
                && columns.block(a, b - 1, c).0 == GRASS
            {
                columns.set(a, b, c, 103, 0);
            }
        }
        // WorldGenVines starts at its exclusive ceiling of 128.
        for _ in 0..50 {
            offset(random, origin_x, origin_z);
        }
    }
    if biome.kind == Kind::Hills {
        hills(columns, random, origin_x, origin_z);
    }
}

/// A mutated biome decorates with the base biome's `BiomeDecorator`.
fn counts(biome: &Biome) -> Decoration {
    match biome.kind {
        Kind::Mutated | Kind::ForestBirchM => {
            biomes::get(i32::from(biome.base.expect("mutated biome names its base"))).decoration
        }
        _ => biome.decoration,
    }
}

fn disks(
    columns: &mut Columns,
    random: &mut JavaRandom,
    origin_x: i32,
    origin_z: i32,
    counts: Decoration,
) {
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
                let replace = if sand {
                    id == DIRT || id == GRASS
                } else {
                    id == DIRT || id == CLAY
                };
                if replace {
                    columns.set(x + dx, y + dy, z + dz, block, 0);
                }
            }
        }
    }
}

fn trees(
    columns: &mut Columns,
    random: &mut JavaRandom,
    origin_x: i32,
    origin_z: i32,
    biome: &Biome,
    per_chunk: i32,
) {
    let mut count = per_chunk;
    if random.next_int_below(10) == 0 {
        count += 1;
    }
    for _ in 0..count {
        let (x, z) = offset(random, origin_x, origin_z);
        let y = columns.height_of(x, z);
        match pick_tree(random, biome) {
            Tree::Acacia => acacia(columns, random, x, y, z),
            Tree::Shrub => jungle_shrub(columns, random, x, y, z),
            Tree::GiantJungle => giant_jungle(columns, random, x, y, z),
            Tree::Mega(spruce) => mega::tree(columns, random, x, y, z, spruce),
            Tree::Spruce => {
                spruce(columns, random, x, y, z);
            }
            Tree::Pine => {
                pine(columns, random, x, y, z);
            }
            Tree::Big => {
                // The large tree uses its own RNG after this seed draw.
                big_oak(
                    columns,
                    JavaRandom::new(random.next_long()),
                    [x, y, z],
                    biome.base.unwrap_or(biome.id) as usize,
                );
            }
            tree => broadleaf(columns, random, x, y, z, tree),
        }
    }
}

/// Tree picker. Hills uses its own, then the default oak. A mutated biome
/// delegates to the base (`BiomeGenMutated` does not override the picker
/// itself; taiga's picker runs for Taiga M). Taiga type 0 is one pine in
/// three. Mega taiga (variant != 0) grows mega trees one in three.
fn pick_tree(random: &mut JavaRandom, biome: &Biome) -> Tree {
    let picker = match biome.kind {
        Kind::Mutated => biomes::get(i32::from(biome.base.expect("mutated biome names its base"))),
        _ => biome,
    };
    match picker.kind {
        Kind::Savanna | Kind::SavannaM => {
            if random.next_int_below(5) > 0 {
                Tree::Acacia
            } else {
                Tree::Oak
            }
        }
        Kind::Jungle => {
            if random.next_int_below(10) == 0 {
                Tree::Big
            } else if random.next_int_below(2) == 0 {
                Tree::Shrub
            } else if picker.variant == 0 && random.next_int_below(3) == 0 {
                Tree::GiantJungle
            } else {
                Tree::Jungle(4 + random.next_int_below(7))
            }
        }
        Kind::Swamp => Tree::Swamp,
        // Mesa plateau uses ordinary oak without the default big-oak roll.
        Kind::Mesa => Tree::Oak,
        Kind::Snow => Tree::Spruce,
        Kind::ForestBirchM => Tree::Birch(random.next_boolean()),
        Kind::Forest if picker.variant == 2 || random.next_int_below(5) == 0 => Tree::Birch(false),
        Kind::Forest => Tree::Oak,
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
        Kind::Taiga => {
            if random.next_int_below(3) == 0 {
                Tree::Mega(picker.variant == 2 || random.next_int_below(13) == 0)
            } else if random.next_int_below(3) == 0 {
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

type Point = [i32; 3];

/// Traverse the longest axis. Clearance rounds down, but log placement
/// rounds to the nearest block, including at negative world coordinates.
fn tree_line(c: &mut Columns, from: Point, to: Point, place: bool) -> Option<i32> {
    let delta: Point = std::array::from_fn(|i| to[i] - from[i]);
    let mut axis = 0;
    for i in 1..3 {
        if delta[i].abs() > delta[axis].abs() {
            axis = i;
        }
    }
    let steps = delta[axis].abs();
    if steps == 0 {
        return None;
    }
    for step in 0..=steps {
        let [x, y, z]: Point = std::array::from_fn(|i| {
            let slope = f64::from(delta[i]) / f64::from(steps);
            (f64::from(from[i]) + if place { 0.5 } else { 0.0 } + f64::from(step) * slope).floor()
                as i32
        });
        if place {
            let dx = x.abs_diff(from[0]);
            let dz = z.abs_diff(from[2]);
            let meta = if dx == 0 && dz == 0 {
                0
            } else if dx >= dz {
                4
            } else {
                8
            };
            c.set(x, y, z, LOG, meta);
        } else if !can_replace(c.block(x, y, z).0) {
            return Some(step);
        }
    }
    None
}

/// WorldGenBigTree at the decorator's default scale. Build the foliage
/// node list before writing any leaves so clearance sees only old blocks.
fn big_oak(c: &mut Columns, mut rng: JavaRandom, base: Point, key: usize) {
    let [x, y, z] = base;
    // Each biome reuses one large oak generator in the reference world.
    if c.oak_height[key] == 0 {
        c.oak_height[key] = 5 + rng.next_int_below(12);
    }
    let mut height = c.oak_height[key];
    if !matches!(c.block(x, y - 1, z).0, GRASS | DIRT | FARMLAND) {
        return;
    }
    if let Some(clear) = tree_line(c, base, [x, y + height - 1, z], false) {
        if clear < 6 {
            return;
        }
        height = clear;
        c.oak_height[key] = clear;
    }
    let trunk = y + (f64::from(height) * 0.618) as i32;
    let attempts = (1.382 + (f64::from(height) / 13.0).powi(2)) as i32;
    let mut nodes = vec![([x, y + height - 5, z], trunk)];
    let half = height as f32 * 0.5;
    for layer in (0..=height - 5).rev() {
        if f64::from(layer) < f64::from(height) * 0.3 {
            continue;
        }
        let radius = (half * half - (half - layer as f32).powi(2)).sqrt() * 0.5;
        let level = y + layer - 1;
        for _ in 0..attempts {
            let distance = f64::from(radius) * (f64::from(rng.next_float()) + 0.328);
            // The reference uses the decimal literal, not Math.PI.
            #[allow(clippy::approx_constant)]
            let angle = f64::from(rng.next_float()) * 2.0 * 3.14159;
            let xx = (distance * angle.sin() + f64::from(x) + 0.5).floor() as i32;
            let zz = (distance * angle.cos() + f64::from(z) + 0.5).floor() as i32;
            let node = [xx, level, zz];
            if tree_line(c, node, [xx, level + 5, zz], false).is_some() {
                continue;
            }
            let span = f64::from((xx - x).pow(2) + (zz - z).pow(2)).sqrt();
            let join = trunk.min((f64::from(level) - span * 0.381) as i32);
            if tree_line(c, [x, join, z], node, false).is_none() {
                nodes.push((node, join));
            }
        }
    }
    for &([xx, level, zz], _) in &nodes {
        for dy in 0..5 {
            let radius: i32 = if dy == 0 || dy == 4 { 2 } else { 3 };
            for dx in -radius..=radius {
                for dz in -radius..=radius {
                    if (2 * dx.abs() + 1).pow(2) + (2 * dz.abs() + 1).pow(2) <= (2 * radius).pow(2)
                        && air_or_leaves(c.block(xx + dx, level + dy, zz + dz).0)
                    {
                        c.set(xx + dx, level + dy, zz + dz, LEAVES, 0);
                    }
                }
            }
        }
    }
    tree_line(c, base, [x, trunk, z], true);
    for (node, join) in nodes {
        if f64::from(join - y) >= f64::from(height) * 0.2 {
            tree_line(c, [x, join, z], node, true);
        }
    }
}

fn trunk_vine(c: &mut Columns, r: &mut JavaRandom, x: i32, y: i32, z: i32, side: u8) {
    if r.next_int_below(3) > 0 && is_air(c.block(x, y, z).0) {
        c.set(x, y, z, VINE, side);
    }
}

fn jungle_shrub(c: &mut Columns, r: &mut JavaRandom, x: i32, mut y: i32, z: i32) {
    while y > 0 && air_or_leaves(c.block(x, y, z).0) {
        y -= 1;
    }
    if !matches!(c.block(x, y, z).0, GRASS | DIRT) {
        return;
    }
    y += 1;
    c.set(x, y, z, LOG, 3);
    for layer in 0..=2 {
        let radius: i32 = 2 - layer;
        for dx in -radius..=radius {
            for dz in -radius..=radius {
                if dx.abs() == radius && dz.abs() == radius && r.next_int_below(2) == 0 {
                    continue;
                }
                let id = c.block(x + dx, y + layer, z + dz).0;
                if !crate::world::blocks::info(id).is_some_and(|b| b.opaque_cube) {
                    c.set(x + dx, y + layer, z + dz, LEAVES, 0);
                }
            }
        }
    }
}

/// A canopy around a two-by-two trunk uses the nearest of four centers.
fn jungle_crown(c: &mut Columns, x: i32, y: i32, z: i32, radius: i32, wide: bool) {
    let edge = i32::from(wide);
    for dx in -radius..=radius + edge {
        for dz in -radius..=radius + edge {
            let a = dx - dx.clamp(0, edge);
            let b = dz - dz.clamp(0, edge);
            if a * a + b * b <= radius * radius && air_or_leaves(c.block(x + dx, y, z + dz).0) {
                c.set(x + dx, y, z + dz, LEAVES, 3);
            }
        }
    }
}

fn giant_jungle(c: &mut Columns, r: &mut JavaRandom, x: i32, y: i32, z: i32) {
    let height = 10 + r.next_int_below(3) + r.next_int_below(20);
    let top = y + height;
    if y < 2 || top >= 255 || !matches!(c.block(x, y - 1, z).0, GRASS | DIRT) {
        return;
    }
    for level in y..=top + 1 {
        let radius = if level == y { 1 } else { 2 };
        for xx in x - radius..=x + radius {
            for zz in z - radius..=z + radius {
                if !can_replace(c.block(xx, level, zz).0) {
                    return;
                }
            }
        }
    }
    for dx in 0..=1 {
        for dz in 0..=1 {
            c.set(x + dx, y - 1, z + dz, DIRT, 0);
        }
    }
    for level in top - 2..=top {
        jungle_crown(c, x, level, z, 3 + top - level, true);
    }
    let mut branch = top - 2 - r.next_int_below(4);
    while branch > y + height / 2 {
        let angle = r.next_float() * std::f32::consts::PI * 2.0;
        let (mut xx, mut zz) = (x, z);
        for i in 0..5 {
            xx = x + (1.5 + super::caves::cos(angle) * i as f32) as i32;
            zz = z + (1.5 + super::caves::sin(angle) * i as f32) as i32;
            c.set(xx, branch - 3 + i / 2, zz, LOG, 3);
        }
        for level in branch - 1 - r.next_int_below(2)..=branch {
            jungle_crown(c, xx, level, zz, 1 + branch - level, false);
        }
        branch -= 2 + r.next_int_below(4);
    }
    for level in y..top {
        for (dx, dz, side_x, side_z) in [(0, 0, 8, 1), (1, 0, 2, 1), (1, 1, 2, 4), (0, 1, 8, 4)] {
            if level == top - 1 && (dx != 0 || dz != 0) {
                continue;
            }
            if air_or_leaves(c.block(x + dx, level, z + dz).0) {
                c.set(x + dx, level, z + dz, LOG, 3);
                if level > y {
                    trunk_vine(c, r, x + 3 * dx - 1, level, z + dz, side_x);
                    trunk_vine(c, r, x + dx, level, z + 3 * dz - 1, side_z);
                }
            }
        }
    }
}

/// Small oak, birch and swamp trees share a layered canopy. The corner
/// roll is consumed even on the top layer where corners are always skipped.
fn acacia(c: &mut Columns, r: &mut JavaRandom, x: i32, y: i32, z: i32) {
    const DIRECTIONS: [(i32, i32); 4] = [(0, 1), (-1, 0), (0, -1), (1, 0)];
    let height = 5 + r.next_int_below(3) + r.next_int_below(3);
    if !tree_space(c, x, y, z, y + height, false) || !matches!(c.block(x, y - 1, z).0, GRASS | DIRT)
    {
        return;
    }
    c.set(x, y - 1, z, DIRT, 0);
    let direction = r.next_int_below(4);
    let bend = height - r.next_int_below(4) - 1;
    let length = 3 - r.next_int_below(3);
    let (dx, dz) = DIRECTIONS[direction as usize];
    let (mut xx, mut zz, mut top) = (x, z, 0);
    for level in 0..height {
        if (bend..bend + length).contains(&level) {
            xx += dx;
            zz += dz;
        }
        if air_or_leaves(c.block(xx, y + level, zz).0) {
            top = y + level;
            c.set(xx, top, zz, LOG2, 0);
        }
    }
    acacia_crown(c, xx, top, zz, 3);
    let branch = r.next_int_below(4);
    if branch == direction {
        return;
    }
    let (dx, dz) = DIRECTIONS[branch as usize];
    let start = bend - r.next_int_below(2) - 1;
    let length = 1 + r.next_int_below(3);
    let (mut xx, mut zz, mut top) = (x, z, 0);
    for level in start.max(1)..height.min(start + length) {
        xx += dx;
        zz += dz;
        if air_or_leaves(c.block(xx, y + level, zz).0) {
            top = y + level;
            c.set(xx, top, zz, LOG2, 0);
        }
    }
    if top > 0 {
        acacia_crown(c, xx, top, zz, 2);
    }
}

fn acacia_crown(c: &mut Columns, x: i32, y: i32, z: i32, radius: i32) {
    for dx in -radius..=radius {
        for dz in -radius..=radius {
            if dx.abs() == radius && dz.abs() == radius {
                continue;
            }
            if air_or_leaves(c.block(x + dx, y, z + dz).0) {
                c.set(x + dx, y, z + dz, LEAVES2, 0);
            }
            let upper =
                (dx.abs() <= 1 && dz.abs() <= 1) || (radius == 3 && dx.abs() + dz.abs() == 2);
            if upper && air_or_leaves(c.block(x + dx, y + 1, z + dz).0) {
                c.set(x + dx, y + 1, z + dz, LEAVES2, 0);
            }
        }
    }
}

fn tree_space(c: &mut Columns, x: i32, y: i32, z: i32, top: i32, swamp: bool) -> bool {
    if y < 1 || top >= 255 {
        return false;
    }
    for level in y..=top + 1 {
        let radius = if level == y {
            0
        } else if level >= top - 1 {
            2 + i32::from(swamp)
        } else {
            1
        };
        for xx in x - radius..=x + radius {
            for zz in z - radius..=z + radius {
                let id = c.block(xx, level, zz).0;
                let clear = if swamp {
                    air_or_leaves(id) || level == y && is_water(id)
                } else {
                    can_replace(id)
                };
                if !clear {
                    return false;
                }
            }
        }
    }
    true
}

fn broadleaf(c: &mut Columns, r: &mut JavaRandom, x: i32, mut y: i32, z: i32, tree: Tree) {
    let swamp = matches!(tree, Tree::Swamp);
    let birch = matches!(tree, Tree::Birch(_));
    let jungle = matches!(tree, Tree::Jungle(_));
    let mut height = if let Tree::Jungle(base) = tree {
        base + r.next_int_below(3)
    } else if swamp {
        5 + r.next_int_below(4)
    } else {
        4 + i32::from(birch) + r.next_int_below(3)
    };
    if matches!(tree, Tree::Birch(true)) {
        height += r.next_int_below(7);
    }
    while swamp && y > 0 && is_water(c.block(x, y - 1, z).0) {
        y -= 1;
    }
    let top = y + height;
    if !tree_space(c, x, y, z, top, swamp) {
        return;
    }
    let soil = c.block(x, y - 1, z).0;
    if !(matches!(soil, GRASS | DIRT) || !swamp && soil == FARMLAND) {
        return;
    }
    c.set(x, y - 1, z, DIRT, 0);
    let meta = if birch {
        2
    } else if jungle {
        3
    } else {
        0
    };
    let width = if swamp { 2 } else { 1 };
    for level in top - 3..=top {
        let radius = width - (level - top) / 2;
        for dx in -radius..=radius {
            for dz in -radius..=radius {
                if dx.abs() == radius
                    && dz.abs() == radius
                    && (r.next_int_below(2) == 0 || level == top)
                {
                    continue;
                }
                let id = c.block(x + dx, level, z + dz).0;
                // WorldGenSwamp checks opacity, not the small oak's air/leaf
                // predicate. Replacing a vine also changes later vine RNG draws.
                let replace = if swamp {
                    !crate::world::blocks::info(id).is_some_and(|b| b.opaque_cube)
                } else {
                    air_or_leaves(id)
                };
                if replace {
                    c.set(x + dx, level, z + dz, LEAVES, meta);
                }
            }
        }
    }
    for level in y..top {
        let id = c.block(x, level, z).0;
        if air_or_leaves(id) || swamp && is_water(id) {
            c.set(x, level, z, LOG, meta);
            if jungle && level > y {
                for (dx, dz, side) in [(-1, 0, 8), (1, 0, 2), (0, -1, 1), (0, 1, 4)] {
                    trunk_vine(c, r, x + dx, level, z + dz, side);
                }
            }
        }
    }
    if !swamp && !jungle {
        return;
    }
    for level in top - 3..=top {
        let radius = 2 - (level - top) / 2;
        for xx in x - radius..=x + radius {
            for zz in z - radius..=z + radius {
                if !matches!(c.block(xx, level, zz).0, LEAVES | LEAVES2) {
                    continue;
                }
                for (dx, dz, side) in [(-1, 0, 8), (1, 0, 2), (0, -1, 1), (0, 1, 4)] {
                    if r.next_int_below(4) != 0 {
                        continue;
                    }
                    for depth in 0..5 {
                        let yy = level - depth;
                        if !is_air(c.block(xx + dx, yy, zz + dz).0) {
                            break;
                        }
                        c.set(xx + dx, yy, zz + dz, VINE, side);
                    }
                }
            }
        }
    }
    if jungle && r.next_int_below(5) == 0 && height > 5 {
        for layer in 0..2 {
            for (dir, (dx, dz)) in [(0, -1), (1, 0), (0, 1), (-1, 0)].into_iter().enumerate() {
                if r.next_int_below(4 - layer) == 0 {
                    let age = r.next_int_below(3) as u8;
                    c.set(x + dx, top - 5 + layer, z + dz, 127, (age << 2) | dir as u8);
                }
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

fn plants(
    columns: &mut Columns,
    random: &mut JavaRandom,
    origin_x: i32,
    origin_z: i32,
    biome: &Biome,
    counts: Decoration,
) {
    for _ in 0..counts.flowers {
        let (x, z) = offset(random, origin_x, origin_z);
        let y = random.next_int_below(columns.height_of(x, z) + 32);
        let (id, meta) = flower(random, biome, x, z);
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
    for _ in 0..counts.dead_bush {
        let (x, z) = offset(random, origin_x, origin_z);
        let mut y = random.next_int_below(columns.height_of(x, z) * 2);
        while y > 0 && air_or_leaves(columns.block(x, y, z).0) {
            y -= 1;
        }
        patch(columns, random, x, y, z, 32, 0, 4, Stay::DeadBush);
    }
    for _ in 0..counts.waterlily {
        let (x, z) = offset(random, origin_x, origin_z);
        let mut y = random.next_int_below(columns.height_of(x, z) * 2);
        while y > 0 && is_air(columns.block(x, y - 1, z).0) {
            y -= 1;
        }
        patch(columns, random, x, y, z, 111, 0, 10, Stay::Lily);
    }
    for _ in 0..counts.mushrooms {
        if random.next_int_below(4) == 0 {
            let (x, z) = offset(random, origin_x, origin_z);
            let y = columns.height_of(x, z);
            patch(
                columns,
                random,
                x,
                y,
                z,
                BROWN_MUSHROOM,
                0,
                64,
                Stay::Mushroom,
            );
        }
        if random.next_int_below(8) == 0 {
            let (x, z) = offset(random, origin_x, origin_z);
            let y = random.next_int_below(columns.height_of(x, z) * 2);
            patch(
                columns,
                random,
                x,
                y,
                z,
                RED_MUSHROOM,
                0,
                64,
                Stay::Mushroom,
            );
        }
    }
    if random.next_int_below(4) == 0 {
        let (x, z) = offset(random, origin_x, origin_z);
        let y = random.next_int_below(columns.height_of(x, z) * 2);
        patch(
            columns,
            random,
            x,
            y,
            z,
            BROWN_MUSHROOM,
            0,
            64,
            Stay::Mushroom,
        );
    }
    if random.next_int_below(8) == 0 {
        let (x, z) = offset(random, origin_x, origin_z);
        let y = random.next_int_below(columns.height_of(x, z) * 2);
        patch(
            columns,
            random,
            x,
            y,
            z,
            RED_MUSHROOM,
            0,
            64,
            Stay::Mushroom,
        );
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
    for _ in 0..counts.cacti {
        let (x, z) = offset(random, origin_x, origin_z);
        let y = random.next_int_below(columns.height_of(x, z) * 2);
        for _ in 0..10 {
            let (xx, yy, zz) = scatter(random, x, y, z);
            if !is_air(columns.block(xx, yy, zz).0) {
                continue;
            }
            let bound = 1 + random.next_int_below(3);
            let height = 1 + random.next_int_below(bound);
            for level in yy..yy + height {
                if matches!(columns.block(xx, level - 1, zz).0, SAND | 81)
                    && [(-1, 0), (1, 0), (0, 1), (0, -1)]
                        .iter()
                        .all(|(dx, dz)| !is_solid(columns.block(xx + dx, level, zz + dz).0))
                {
                    columns.set(xx, level, zz, 81, 0);
                }
            }
        }
    }
}

/// Default flower name: two yellow, one red. Taiga's picker is not used for
/// Taiga M, and hills does not override it.
fn double_plants(
    columns: &mut Columns,
    random: &mut JavaRandom,
    ox: i32,
    oz: i32,
    meta: u8,
) -> bool {
    let (x, z) = offset(random, ox, oz);
    let y = random.next_int_below(columns.height_of(x, z) + 32);
    let mut placed = false;
    for _ in 0..64 {
        let (a, b, c) = scatter(random, x, y, z);
        if (1..255).contains(&b)
            && columns.block(a, b, c).0 == 0
            && columns.block(a, b + 1, c).0 == 0
            && matches!(columns.block(a, b - 1, c).0, GRASS | DIRT | FARMLAND)
        {
            columns.set(a, b, c, 175, meta);
            columns.set(a, b + 1, c, 175, 8);
            placed = true;
        }
    }
    placed
}

fn flower_noise(x: i32, z: i32) -> f64 {
    flower_noise_scaled(x, z, 200.0)
}
fn flower_noise_scaled(x: i32, z: i32, scale: f64) -> f64 {
    use super::noise::PerlinNoise;
    static NOISE: std::sync::OnceLock<PerlinNoise> = std::sync::OnceLock::new();
    NOISE
        .get_or_init(|| PerlinNoise::new(&mut JavaRandom::new(2345), 1))
        .value(f64::from(x) / scale, f64::from(z) / scale)
}
fn flower(random: &mut JavaRandom, biome: &Biome, x: i32, z: i32) -> (u16, u8) {
    if biome.kind == Kind::Forest && biome.variant == 1 {
        let noise = flower_noise_scaled(x, z, 48.0);
        let n = ((noise + 1.0) / 2.0).clamp(0.0, 0.9999);
        let index = (n * 9.0) as u8;
        return (RED_FLOWER, if index == 1 { 0 } else { index });
    }
    if biome.kind == Kind::Plains {
        if flower_noise(x, z) < -0.8 {
            return (RED_FLOWER, 4 + random.next_int_below(4) as u8);
        }
        return if random.next_int_below(3) > 0 {
            (RED_FLOWER, [0, 3, 8][random.next_int_below(3) as usize])
        } else {
            (YELLOW_FLOWER, 0)
        };
    }
    if biome.kind == Kind::Swamp {
        return (RED_FLOWER, 1);
    }
    if random.next_int_below(3) > 0 {
        (YELLOW_FLOWER, 0)
    } else {
        (RED_FLOWER, 0)
    }
}

/// Default tall grass is meta 1 and draws nothing. Taiga's fern roll is not
/// used for Taiga M.
fn tallgrass(random: &mut JavaRandom, biome: &Biome) -> (u16, u8) {
    let fern = (biome.kind == Kind::Jungle && random.next_int_below(4) == 0)
        || (biome.kind == Kind::Taiga && random.next_int_below(5) > 0);
    (TALLGRASS, if fern { 2 } else { 1 })
}

#[derive(Clone, Copy)]
enum Stay {
    Plant,
    Mushroom,
    Lily,
    DeadBush,
}

/// `WorldGenFlowers`: 64 tries, and each try draws all six offsets even when
/// the cell is rejected.
fn patch(
    columns: &mut Columns,
    random: &mut JavaRandom,
    x: i32,
    y: i32,
    z: i32,
    id: u16,
    meta: u8,
    tries: i32,
    stay: Stay,
) {
    for _ in 0..tries {
        let (nx, ny, nz) = scatter(random, x, y, z);
        if is_air(columns.block(nx, ny, nz).0) && stays(columns, nx, ny, nz, stay) {
            columns.set(nx, ny, nz, id, meta);
        }
    }
}

/// `WorldGenTallGrass` walks down through air and leaves, then 128 tries.
fn tall_patch(
    columns: &mut Columns,
    random: &mut JavaRandom,
    x: i32,
    mut y: i32,
    z: i32,
    id: u16,
    meta: u8,
) {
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
    let world = std::cell::RefCell::new(columns);
    ores::vein(
        random,
        x,
        y,
        z,
        SILVERFISH,
        8,
        |x, y, z| (0..256).contains(&y) && world.borrow_mut().block(x, y, z).0 == STONE,
        |x, y, z, id| world.borrow_mut().set(x, y, z, id, 0),
    );
}

fn offset(random: &mut JavaRandom, origin_x: i32, origin_z: i32) -> (i32, i32) {
    (
        origin_x + random.next_int_below(16) + 8,
        origin_z + random.next_int_below(16) + 8,
    )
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
        Stay::DeadBush => matches!(columns.block(x, y - 1, z).0, SAND | DIRT | 159 | 172),
        Stay::Lily => matches!(columns.block(x, y - 1, z), (STILL_WATER | FLOWING_WATER, 0)),
        Stay::Plant => matches!(columns.block(x, y - 1, z).0, GRASS | DIRT | FARMLAND),
        Stay::Mushroom => {
            let (below, meta) = columns.block(x, y - 1, z);
            below == 110
                || (below == DIRT && meta == 2)
                || ((matches!(below, LEAVES | LEAVES2)
                    || crate::world::blocks::info(below).is_some_and(|info| info.opaque_cube))
                    && full_light(columns, x, y, z) < 13)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_oaks_match_java_blocks_and_metadata() {
        // Recreate with Oracle1710 big-oak. FNV-1a over (block << 4 | meta).
        for (seed, expected) in [
            (1, 0x9bc0b8062cd952c5_u64),
            (2, 0x6a40c291d75fc359),
            (3, 0x8b84359fccecd9a5),
            (42, 0x64f73d635c42faf1),
            (12345, 0x85ac06ce6fabc6e5),
        ] {
            let mut columns = Columns::with_options(1, false, true);
            let x = (seed % 1000) * 64 + 8;
            for dx in -1..=1 {
                for dz in -1..=1 {
                    columns.generate((x >> 4) + dx, dz);
                }
            }
            columns.set(x, 159, 8, GRASS, 0);
            let mut source = JavaRandom::new(i64::from(seed));
            big_oak(
                &mut columns,
                JavaRandom::new(source.next_long()),
                [x, 160, 8],
                0,
            );
            let mut hash = 0xcbf29ce484222325_u64;
            for xx in x - 8..x + 8 {
                for zz in 0..16 {
                    for y in 160..180 {
                        let (id, meta) = columns.block(xx, y, zz);
                        hash = (hash ^ (u64::from(id) * 16 + u64::from(meta)))
                            .wrapping_mul(0x100000001b3);
                    }
                }
            }
            assert_eq!(hash, expected, "oak seed {seed}: {hash:016x}");
        }
    }
}
