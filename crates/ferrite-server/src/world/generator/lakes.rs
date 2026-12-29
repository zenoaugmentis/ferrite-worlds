//! `WorldGenLakes` (`arx`).
//!
//! The ellipsoid draws always run once the surface has been walked down to
//! `y > 4`. A liquid in the upper half, or a non-solid block that is not
//! already the lake in the lower half, aborts after those draws and places
//! nothing. Water then turns lit dirt into grass (or mycelium). Lava turns
//! some solid rim blocks into stone. A water lake also freezes a source
//! block on the plane `local y == 4` when the column can freeze.

use super::noise::temperature_sample;
use super::terrain;
use crate::world::blocks::{self, BlockInfo};
use crate::world::generator::biomes;
use crate::world::light::{self, Kind, Light};
use crate::world::random::JavaRandom;
use crate::world::{Chunk, Dimension};

pub const WATER: u16 = 9;
pub const LAVA: u16 = 11;
const AIR: u16 = 0;
const STONE: u16 = 1;
const GRASS: u16 = 2;
const DIRT: u16 = 3;
const FLOWING_WATER: u16 = 8;
const ICE: u16 = 79;
const SNOW: u16 = 78;
/// `Blocks.packed_ice` (`ajn.cj`). Snow cannot sit on it.
const PACKED_ICE: u16 = 174;
const LEAVES: u16 = 18;
const LEAVES2: u16 = 161;
const MYCELIUM: u16 = 110;

/// The loaded chunks a lake or a dungeon writes, with vanilla's `setBlock`.
///
/// A missing chunk is generated and then run through `Chunk.populateChunk`.
/// That is `ChunkProviderServer` while `findingSpawnPoint` is set: `getBlock`
/// and `setBlock` both load.
pub struct Columns {
    // The lighting and decoration hot paths use the same integer chunk keys
    // as the loader. Population order is explicit and never follows this map.
    pub chunks: std::collections::HashMap<
        (i32, i32),
        Chunk,
        std::hash::BuildHasherDefault<crate::world::loading::KeyHasher>,
    >,
    pub light: Light,
    pub(super) terrain: terrain::Terrain,
    pub(super) seed: i64,
    pub(super) structures: bool,
    pub(super) structure_starts: super::structures::Structures,
    pub(super) oak_height: [i32; 256],
    raw_only: bool,
}

impl Columns {
    /// Structures off, matching a server with `generate-structures=false`.
    pub fn open(seed: i64) -> Self {
        Self::with_options(seed, false, false)
    }

    pub(super) fn with_options(seed: i64, structures: bool, raw_only: bool) -> Self {
        Self {
            chunks: Default::default(),
            light: Light::new(Dimension::Overworld.has_sky()),
            terrain: terrain::Terrain::new(seed),
            seed,
            structures,
            structure_starts: super::structures::Structures::default(),
            oak_height: [0; 256],
            raw_only,
        }
    }

    fn ensure(&mut self, cx: i32, cz: i32) {
        if !self.chunks.contains_key(&(cx, cz)) {
            if self.raw_only {
                self.generate(cx, cz);
            } else {
                self.load_chunk(cx, cz);
            }
        }
    }

    pub fn block(&mut self, x: i32, y: i32, z: i32) -> (u16, u8) {
        if !(0..256).contains(&y) {
            return (0, 0);
        }
        let key = (x >> 4, z >> 4);
        let chunk = match self.chunks.get(&key) {
            Some(chunk) => chunk,
            None => {
                self.ensure(key.0, key.1);
                let Some(chunk) = self.chunks.get(&key) else {
                    return (0, 0);
                };
                chunk
            }
        };
        chunk
            .block(x & 15, y, z & 15)
            .map(|sample| (sample.id, sample.meta))
            .unwrap_or((0, 0))
    }

    pub fn set(&mut self, x: i32, y: i32, z: i32, id: u16, meta: u8) {
        if !(0..256).contains(&y) {
            return;
        }
        self.ensure(x >> 4, z >> 4);
        let (old, old_meta) = self.block(x, y, z);
        self.light.set_block(&mut self.chunks, (x, y, z), id, meta);
        // Chunk.setBlock calls breakBlock even when only the leaf metadata
        // changes. The replacement receives its final metadata afterwards.
        if (old, old_meta) != (id, meta) {
            match old {
                LEAVES | LEAVES2 => self.mark_leaf_decay(x, y, z, 1),
                17 | 162 => self.mark_leaf_decay(x, y, z, 4),
                _ => {}
            }
        }
    }

    /// A removed log reaches four blocks, a replaced leaf one. The
    /// reference requires an extra block of loaded space around the cube.
    fn mark_leaf_decay(&mut self, x: i32, y: i32, z: i32, radius: i32) {
        let reach = radius + 1;
        let (y0, y1) = (y - reach, y + reach);
        if y1 < 0 || y0 >= 256 {
            return;
        }
        let (x0, x1) = ((x - reach) >> 4, (x + reach) >> 4);
        let (z0, z1) = ((z - reach) >> 4, (z + reach) >> 4);
        for cx in x0..=x1 {
            for cz in z0..=z1 {
                if !self.chunks.contains_key(&(cx, cz)) {
                    return;
                }
            }
        }
        for dy in -radius..=radius {
            for dx in -radius..=radius {
                for dz in -radius..=radius {
                    let (nx, ny, nz) = (x + dx, y + dy, z + dz);
                    if (dx, dy, dz) == (0, 0, 0) || !(0..256).contains(&ny) {
                        continue;
                    }
                    let (id, meta) = self.block(nx, ny, nz);
                    if (id == LEAVES || id == LEAVES2) && meta & 8 == 0 {
                        let Some(chunk) = self.chunks.get_mut(&(nx >> 4, nz >> 4)) else {
                            continue;
                        };
                        chunk.set_block(nx & 15, ny, nz & 15, id, meta | 8);
                    }
                }
            }
        }
    }

    /// Generated chunks store tile positions in world coordinates, even at negative X/Z.
    pub(super) fn spawner(&mut self, x: i32, y: i32, z: i32, mob: &str) {
        use fastnbt::Value;
        if !(0..256).contains(&y) {
            return;
        }
        self.set(x, y, z, 52, 0);
        self.store_tile(
            x,
            y,
            z,
            "MobSpawner",
            [
                ("EntityId", Value::String(mob.into())),
                ("Delay", Value::Short(20)),
                ("MinSpawnDelay", Value::Short(200)),
                ("MaxSpawnDelay", Value::Short(800)),
                ("SpawnCount", Value::Short(4)),
                ("MaxNearbyEntities", Value::Short(6)),
                ("RequiredPlayerRange", Value::Short(16)),
                ("SpawnRange", Value::Short(4)),
            ],
        );
    }

    /// The block must already be placed. Replacing a tile of the same block
    /// type also replaces its data, even when the block ID did not change.
    pub(super) fn store_tile<const N: usize>(
        &mut self,
        x: i32,
        y: i32,
        z: i32,
        kind: &str,
        fields: [(&str, fastnbt::Value); N],
    ) {
        use fastnbt::Value;
        let chunk = self
            .chunks
            .get_mut(&(x >> 4, z >> 4))
            .expect("set loads the chunk");
        chunk.remove_tile_entity(x & 15, y, z & 15);
        let Some(Value::List(tiles)) = chunk.level_rest.get_mut("TileEntities") else {
            unreachable!("generated chunks initialize TileEntities")
        };
        let base = [
            ("id", Value::String(kind.into())),
            ("x", Value::Int(x)),
            ("y", Value::Int(y)),
            ("z", Value::Int(z)),
        ];
        tiles.push(Value::Compound(
            base.into_iter()
                .chain(fields)
                .map(|(k, v)| (k.into(), v))
                .collect(),
        ));
    }

    pub fn sky(&self, x: i32, y: i32, z: i32) -> u8 {
        light::saved(&self.chunks, Kind::Sky, x, y, z)
    }

    pub fn block_light(&self, x: i32, y: i32, z: i32) -> u8 {
        light::saved(&self.chunks, Kind::Block, x, y, z)
    }

    /// `World.getHeightValue`: the stored height map.
    pub fn height_of(&mut self, x: i32, z: i32) -> i32 {
        self.ensure(x >> 4, z >> 4);
        let (lx, lz) = (x & 15, z & 15);
        self.chunks
            .get(&(x >> 4, z >> 4))
            .map(|chunk| chunk.light.heights[(lz << 4 | lx) as usize])
            .unwrap_or(0)
    }

    /// `Chunk.getPrecipitationHeight`. The cached map is stale after every
    /// `setBlock`, so this scans. A block stops the scan when its material
    /// blocks movement or is a liquid. Leaves stop it. `y == 0` is not
    /// tested. Nothing found returns -1, and the result is one above the hit.
    pub fn precipitation(&mut self, x: i32, z: i32) -> i32 {
        self.ensure(x >> 4, z >> 4);
        for y in (1..=255).rev() {
            let id = self.block(x, y, z).0;
            if blocks_movement(id) || is_liquid(id) {
                return y + 1;
            }
        }
        -1
    }

    /// `World.getTopSolidOrLiquidBlock`. Water does not stop the scan
    /// (`blocksMovement` is false), so the result is the first water or air
    /// above the floor. Leaves are skipped; sand runs before any tree.
    pub fn top_solid(&mut self, x: i32, z: i32) -> i32 {
        self.ensure(x >> 4, z >> 4);
        for y in (1..=255).rev() {
            let id = self.block(x, y, z).0;
            if blocks_movement(id) && id != 18 && id != 161 {
                return y + 1;
            }
        }
        -1
    }

    /// `Chunk.getBiomeGenForCoords` from the stored biome id.
    pub fn biome_id(&mut self, x: i32, z: i32) -> u8 {
        self.ensure(x >> 4, z >> 4);
        self.chunks
            .get(&(x >> 4, z >> 4))
            .and_then(|chunk| chunk.biome(x & 15, z & 15))
            .unwrap_or(0)
    }
}

fn info(id: u16) -> Option<&'static BlockInfo> {
    blocks::info(id)
}

pub fn is_solid(id: u16) -> bool {
    info(id).is_some_and(|info| info.solid)
}

pub fn is_liquid(id: u16) -> bool {
    info(id).is_some_and(|info| info.liquid)
}

/// Material is air. Terrain air is block 0; nothing else in 1.7.10 is.
pub fn is_air(id: u16) -> bool {
    id == 0
}

/// `Material.blocksMovement`. In 1.7.10 this matches `isSolid` except cobweb.
pub fn blocks_movement(id: u16) -> bool {
    id != 30 && is_solid(id)
}

/// `BiomeGenBase.getFloatTemperature`. At or below y 64 this is the biome's
/// base temperature. Above that, one octave of noise at `(x / 8, z / 8)` is
/// narrowed to `f32` before the rest of the expression.
pub fn temperature(id: u8, y: i32, x: i32, z: i32) -> f32 {
    let base = biomes::get(i32::from(id)).temperature;
    if y <= 64 {
        return base;
    }
    let noise = temperature_sample(f64::from(x) / 8.0, f64::from(z) / 8.0) as f32 * 4.0;
    base - (noise + y as f32 - 64.0) * 0.05 / 30.0
}

/// `World.canBlockFreeze` with `checkNeighbors = false` (`World.r`).
pub fn can_freeze(columns: &mut Columns, x: i32, y: i32, z: i32) -> bool {
    if !(0..256).contains(&y) {
        return false;
    }
    if temperature(columns.biome_id(x, z), y, x, z) > 0.15 {
        return false;
    }
    if columns.block_light(x, y, z) >= 10 {
        return false;
    }
    let (id, meta) = columns.block(x, y, z);
    (id == WATER || id == FLOWING_WATER) && meta == 0
}

/// `World.canSnowAt` with the neighbor check enabled. Populate passes true,
/// so a cold column is not accepted before the light and air tests.
pub fn can_snow(columns: &mut Columns, x: i32, y: i32, z: i32) -> bool {
    if !(0..256).contains(&y) {
        return false;
    }
    if temperature(columns.biome_id(x, z), y, x, z) > 0.15 {
        return false;
    }
    if columns.block_light(x, y, z) >= 10 {
        return false;
    }
    if !is_air(columns.block(x, y, z).0) {
        return false;
    }
    can_place_snow(columns, x, y, z)
}

/// The 16×16 square offset by 8, after decoration. Ice replaces the block
/// under the precipitation height; snow is placed on the height itself.
pub fn freeze_and_snow(columns: &mut Columns, origin_x: i32, origin_z: i32) {
    let x0 = origin_x + 8;
    let z0 = origin_z + 8;
    for dx in 0..16 {
        for dz in 0..16 {
            let x = x0 + dx;
            let z = z0 + dz;
            let y = columns.precipitation(x, z);
            if can_freeze(columns, x, y - 1, z) {
                columns.set(x, y - 1, z, ICE, 0);
            }
            if can_snow(columns, x, y, z) {
                columns.set(x, y, z, SNOW, 0);
            }
        }
    }
}

/// `BlockSnow.canPlaceBlockAt`. Leaves and a full snow stack are accepted.
/// Anything else must be an opaque cube that blocks movement.
fn can_place_snow(columns: &mut Columns, x: i32, y: i32, z: i32) -> bool {
    let (below, meta) = columns.block(x, y - 1, z);
    if below == ICE || below == PACKED_ICE {
        return false;
    }
    if below == LEAVES || below == LEAVES2 {
        return true;
    }
    if below == SNOW && meta & 7 == 7 {
        return true;
    }
    opaque_cube(below) && blocks_movement(below)
}

fn opaque_cube(id: u16) -> bool {
    info(id).is_some_and(|info| info.opaque_cube)
}

/// Places one lake. `liquid` is still water (9) or still lava (11).
pub fn lake(
    columns: &mut Columns,
    random: &mut JavaRandom,
    mut x: i32,
    mut y: i32,
    mut z: i32,
    liquid: u16,
) -> bool {
    x -= 8;
    z -= 8;
    while y > 5 && is_air(columns.block(x, y, z).0) {
        y -= 1;
    }
    if y <= 4 {
        return false;
    }
    y -= 4;
    let mut mask = [false; 16 * 16 * 8];
    let count = random.next_int_below(4) + 4;
    for _ in 0..count {
        let rx = random.next_double() * 6.0 + 3.0;
        let ry = random.next_double() * 4.0 + 2.0;
        let rz = random.next_double() * 6.0 + 3.0;
        let cx = random.next_double() * (16.0 - rx - 2.0) + 1.0 + rx / 2.0;
        let cy = random.next_double() * (8.0 - ry - 4.0) + 2.0 + ry / 2.0;
        let cz = random.next_double() * (16.0 - rz - 2.0) + 1.0 + rz / 2.0;
        for lx in 1..15 {
            for lz in 1..15 {
                for ly in 1..7 {
                    let dx = (f64::from(lx) - cx) / (rx / 2.0);
                    let dy = (f64::from(ly) - cy) / (ry / 2.0);
                    let dz = (f64::from(lz) - cz) / (rz / 2.0);
                    if dx * dx + dy * dy + dz * dz < 1.0 {
                        mask[((lx * 16 + lz) * 8 + ly) as usize] = true;
                    }
                }
            }
        }
    }
    let at = |lx: i32, ly: i32, lz: i32| mask[((lx * 16 + lz) * 8 + ly) as usize];
    for lx in 0..16 {
        for lz in 0..16 {
            for ly in 0..8 {
                if at(lx, ly, lz) {
                    continue;
                }
                let edge = (lx < 15 && at(lx + 1, ly, lz))
                    || (lx > 0 && at(lx - 1, ly, lz))
                    || (lz < 15 && at(lx, ly, lz + 1))
                    || (lz > 0 && at(lx, ly, lz - 1))
                    || (ly < 7 && at(lx, ly + 1, lz))
                    || (ly > 0 && at(lx, ly - 1, lz));
                if !edge {
                    continue;
                }
                let id = columns.block(x + lx, y + ly, z + lz).0;
                if ly >= 4 && is_liquid(id) {
                    return false;
                }
                if ly < 4 && !is_solid(id) && id != liquid {
                    return false;
                }
            }
        }
    }
    for lx in 0..16 {
        for lz in 0..16 {
            for ly in 0..8 {
                if !at(lx, ly, lz) {
                    continue;
                }
                let id = if ly >= 4 { AIR } else { liquid };
                columns.set(x + lx, y + ly, z + lz, id, 0);
            }
        }
    }
    for lx in 0..16 {
        for lz in 0..16 {
            for ly in 4..8 {
                if !at(lx, ly, lz) {
                    continue;
                }
                let (bx, by, bz) = (x + lx, y + ly - 1, z + lz);
                if columns.block(bx, by, bz).0 != DIRT {
                    continue;
                }
                if columns.sky(bx, by + 1, bz) == 0 {
                    continue;
                }
                let top = biomes::get(i32::from(columns.biome_id(bx, bz))).top;
                let id = if top == MYCELIUM { MYCELIUM } else { GRASS };
                columns.set(bx, by, bz, id, 0);
            }
        }
    }
    if liquid == LAVA {
        for lx in 0..16 {
            for lz in 0..16 {
                for ly in 0..8 {
                    if at(lx, ly, lz) {
                        continue;
                    }
                    let edge = (lx < 15 && at(lx + 1, ly, lz))
                        || (lx > 0 && at(lx - 1, ly, lz))
                        || (lz < 15 && at(lx, ly, lz + 1))
                        || (lz > 0 && at(lx, ly, lz - 1))
                        || (ly < 7 && at(lx, ly + 1, lz))
                        || (ly > 0 && at(lx, ly - 1, lz));
                    if !edge {
                        continue;
                    }
                    if ly >= 4 && random.next_int_below(2) == 0 {
                        continue;
                    }
                    if is_solid(columns.block(x + lx, y + ly, z + lz).0) {
                        columns.set(x + lx, y + ly, z + lz, STONE, 0);
                    }
                }
            }
        }
    }
    if liquid == WATER {
        for lx in 0..16 {
            for lz in 0..16 {
                if can_freeze(columns, x + lx, y + 4, z + lz) {
                    columns.set(x + lx, y + 4, z + lz, ICE, 0);
                }
            }
        }
    }
    true
}
