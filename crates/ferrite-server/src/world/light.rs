//! Light as vanilla 1.7.10 keeps it (D13).
//!
//! The server stores sky and block light per block and sends it in chunk
//! data; clients relight block changes themselves, so light changes are
//! not sent on their own. Each function follows one method of vanilla
//! (named in its documentation), with its order of reads and writes, since
//! the result of a light update depends on the order cells are visited:
//!
//! - [`Light::update`]: `World.updateLightByType` — the 32768-entry queue,
//!   the darkening pass that clears light no longer reached, then the
//!   brightening pass, within 17 blocks (taxicab) of the changed cell, and
//!   only where every chunk within 17 blocks is loaded;
//! - [`Light::set_block`]: `World.setBlock` with `Chunk.func_150807_a`: the
//!   height map and the column's sky light (`relightBlock`), the columns to
//!   recheck later (`propagateSkylightOcclusion`), then `func_147451_t` at
//!   the cell;
//! - [`Light::tick_chunk`]: what an active chunk does each tick —
//!   `enqueueRelightChecks` (8 columns of one section per tick, 4096 in all
//!   after loading) and `func_150804_b`: the rechecked gaps and the first
//!   lighting of a chunk with `LightPopulated` 0 (`func_150809_p`).
//!
//! Where vanilla would load a missing chunk to read a block, this reads air;
//! light itself never reaches unloaded chunks, as in vanilla.

use std::collections::HashMap;

use super::{Chunk, blocks};

/// Vanilla's `EnumSkyBlock`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    Sky,
    Block,
}

impl Kind {
    /// `defaultLightValue`: what an unloaded chunk reads as.
    fn default_value(self) -> u8 {
        match self {
            Self::Sky => 15,
            Self::Block => 0,
        }
    }
}

/// The loaded chunks of one dimension, by chunk coordinates.
pub trait Chunks {
    fn chunk(&self, x: i32, z: i32) -> Option<&Chunk>;
    /// A chunk to change; the caller marks it as modified.
    fn chunk_mut(&mut self, x: i32, z: i32) -> Option<&mut Chunk>;
}

impl<S: std::hash::BuildHasher> Chunks for HashMap<(i32, i32), Chunk, S> {
    fn chunk(&self, x: i32, z: i32) -> Option<&Chunk> {
        self.get(&(x, z))
    }

    fn chunk_mut(&mut self, x: i32, z: i32) -> Option<&mut Chunk> {
        self.get_mut(&(x, z))
    }
}

/// Vanilla keeps blocks within ±30 000 000 on X and Z.
const LIMIT: i32 = 30_000_000;
/// `World.lightUpdateBlockList`.
const QUEUE: usize = 32768;
/// The queue entry of the changed cell itself: offsets 32, 32, 32.
const ORIGIN: u32 = 32 | 32 << 6 | 32 << 12;
/// `Facing.offsetsXForSide` and friends: down, up, north, south, west, east.
const FACES: [(i32, i32, i32); 6] = [
    (0, -1, 0),
    (0, 1, 0),
    (0, 0, -1),
    (0, 0, 1),
    (-1, 0, 0),
    (1, 0, 0),
];

fn in_limits(x: i32, z: i32) -> bool {
    (-LIMIT..LIMIT).contains(&x) && (-LIMIT..LIMIT).contains(&z)
}

/// `World.checkChunksExist`: every chunk of the box is loaded.
pub fn chunks_exist(
    world: &impl Chunks,
    (x1, y1, z1): (i32, i32, i32),
    (x2, y2, z2): (i32, i32, i32),
) -> bool {
    if y2 < 0 || y1 >= 256 {
        return false;
    }
    (x1 >> 4..=x2 >> 4).all(|cx| (z1 >> 4..=z2 >> 4).all(|cz| world.chunk(cx, cz).is_some()))
}

/// `World.doChunksNearChunkExist`.
fn near_exist(world: &impl Chunks, x: i32, y: i32, z: i32, r: i32) -> bool {
    chunks_exist(world, (x - r, y - r, z - r), (x + r, y + r, z + r))
}

/// `World.getBlock`: air outside the world or (unlike vanilla, which loads
/// it) in an unloaded chunk.
pub fn block(world: &impl Chunks, x: i32, y: i32, z: i32) -> u16 {
    if !in_limits(x, z) || !(0..256).contains(&y) {
        return 0;
    }
    world
        .chunk(x >> 4, z >> 4)
        .map_or(0, |chunk| chunk.block_id(x & 15, y, z & 15))
}

/// `World.getSavedLightValue`: Y is clamped to the world; an unloaded
/// chunk reads the kind's default.
pub fn saved(world: &impl Chunks, kind: Kind, x: i32, y: i32, z: i32) -> u8 {
    let y = y.clamp(0, 255);
    if !in_limits(x, z) {
        return kind.default_value();
    }
    world
        .chunk(x >> 4, z >> 4)
        .map_or(kind.default_value(), |chunk| {
            chunk.saved_light(kind, x & 15, y, z & 15)
        })
}

/// `World.computeLightValue` (`func_98179_a`) with chunks from `get`. The
/// cell's chunk is looked up once; a neighbour across a chunk border in
/// its own chunk.
fn compute_by<'a>(
    get: impl Fn(i32, i32) -> Option<&'a Chunk>,
    kind: Kind,
    x: i32,
    y: i32,
    z: i32,
) -> i32 {
    let home = (x >> 4, z >> 4);
    let centre = if in_limits(x, z) {
        get(home.0, home.1)
    } else {
        None
    };
    // canBlockSeeTheSky
    if kind == Kind::Sky && centre.is_some_and(|chunk| y >= chunk.height_value(x & 15, z & 15)) {
        return 15;
    }
    let id = match centre {
        Some(chunk) if (0..256).contains(&y) => chunk.block_id(x & 15, y, z & 15),
        _ => 0,
    };
    let mut light = if kind == Kind::Sky { 0 } else { emission(id) };
    let mut blocking = opacity(id);
    if blocking >= 15 && emission(id) > 0 {
        blocking = 1;
    }
    if blocking < 1 {
        blocking = 1;
    }
    if blocking >= 15 {
        return 0;
    }
    if light >= 14 {
        return light;
    }
    for (dx, dy, dz) in FACES {
        let (nx, ny, nz) = (x + dx, y + dy, z + dz);
        let chunk = if (nx >> 4, nz >> 4) == home {
            centre
        } else if in_limits(nx, nz) {
            get(nx >> 4, nz >> 4)
        } else {
            None
        };
        let stored = saved_in(chunk, kind, nx, ny, nz);
        let around = i32::from(stored) - blocking;
        if around > light {
            light = around;
        }
        if light >= 14 {
            return light;
        }
    }
    light
}

/// `World.getSavedLightValue` in a chunk looked up already (`None`: not
/// loaded, or outside the world's limits).
fn saved_in(chunk: Option<&Chunk>, kind: Kind, x: i32, y: i32, z: i32) -> u8 {
    chunk.map_or(kind.default_value(), |chunk| {
        chunk.saved_light(kind, x & 15, y.clamp(0, 255), z & 15)
    })
}

/// The chunks around one chunk, each looked up when first needed: the
/// relight checks of a column read the same few chunks hundreds of times.
struct Near<'w, W: Chunks> {
    world: &'w W,
    cx: i32,
    cz: i32,
    slots: [std::cell::OnceCell<Option<&'w Chunk>>; 9],
}

impl<'w, W: Chunks> Near<'w, W> {
    fn new(world: &'w W, cx: i32, cz: i32) -> Self {
        Self {
            world,
            cx,
            cz,
            slots: Default::default(),
        }
    }

    fn chunk(&self, x: i32, z: i32) -> Option<&'w Chunk> {
        let (dx, dz) = (x - self.cx + 1, z - self.cz + 1);
        if (0..3).contains(&dx) && (0..3).contains(&dz) {
            *self.slots[(dx * 3 + dz) as usize].get_or_init(|| self.world.chunk(x, z))
        } else {
            self.world.chunk(x, z)
        }
    }

    /// `World.getBlock`.
    fn block(&self, x: i32, y: i32, z: i32) -> u16 {
        if !in_limits(x, z) || !(0..256).contains(&y) {
            return 0;
        }
        self.chunk(x >> 4, z >> 4)
            .map_or(0, |chunk| chunk.block_id(x & 15, y, z & 15))
    }

    /// Whether `func_147451_t` at the cell would change nothing: its stored
    /// light is what it computes, for every kind the dimension has.
    fn settled(&self, has_sky: bool, x: i32, y: i32, z: i32) -> bool {
        let chunk = if in_limits(x, z) {
            self.chunk(x >> 4, z >> 4)
        } else {
            None
        };
        let kinds: &[Kind] = if has_sky {
            &[Kind::Sky, Kind::Block]
        } else {
            &[Kind::Block]
        };
        kinds.iter().all(|&kind| {
            i32::from(saved_in(chunk, kind, x, y, z))
                == compute_by(|cx, cz| self.chunk(cx, cz), kind, x, y, z)
        })
    }
}

/// `World.getHeightValue`: 0 where the chunk is not loaded.
pub fn height(world: &impl Chunks, x: i32, z: i32) -> i32 {
    if !in_limits(x, z) {
        return 64;
    }
    world
        .chunk(x >> 4, z >> 4)
        .map_or(0, |chunk| chunk.height_value(x & 15, z & 15))
}

/// `World.getChunkHeightMapMinimum`.
fn height_minimum(world: &impl Chunks, x: i32, z: i32) -> i32 {
    if !in_limits(x, z) {
        return 64;
    }
    world
        .chunk(x >> 4, z >> 4)
        .map_or(0, |chunk| chunk.light.height_minimum)
}

/// Light opacity of a block ID, as `Block.getLightOpacity`.
fn opacity(id: u16) -> i32 {
    i32::from(blocks::opacity(id))
}

/// Light a block ID emits, as `Block.getLightValue`.
fn emission(id: u16) -> i32 {
    i32::from(blocks::light(id))
}

/// Vanilla's light engine with its reusable queue.
pub struct Light {
    queue: Vec<u32>,
    has_sky: bool,
    /// Chunks whose blocks or light changed: to be saved (vanilla's
    /// `isModified`).
    pub modified: Vec<(i32, i32)>,
    /// Chunks lit for the first time (`LightPopulated` set). Vanilla does
    /// not mark them modified: `save-all` leaves them, but a chunk leaving
    /// memory is always written.
    pub lit: Vec<(i32, i32)>,
}

impl Light {
    /// The engine of a dimension: the Overworld has sky light, the Nether
    /// and the End do not.
    pub fn new(has_sky: bool) -> Self {
        Self {
            queue: Vec::with_capacity(QUEUE),
            has_sky,
            modified: Vec::new(),
            lit: Vec::new(),
        }
    }

    fn mark(&mut self, cx: i32, cz: i32) {
        if self.modified.last() != Some(&(cx, cz)) {
            self.modified.push((cx, cz));
        }
    }

    /// `World.setLightValue`: only in loaded chunks, within Y 0..256. A
    /// missing section is created and the chunk's sky light map redone, as
    /// `Chunk.setLightValue` does.
    fn set_saved(&mut self, world: &mut impl Chunks, kind: Kind, x: i32, y: i32, z: i32, v: u8) {
        if !in_limits(x, z) || !(0..256).contains(&y) {
            return;
        }
        let has_sky = self.has_sky;
        let Some(chunk) = world.chunk_mut(x >> 4, z >> 4) else {
            return;
        };
        if chunk.ensure_section(y >> 4) {
            chunk.generate_skylight_map(has_sky);
        }
        chunk.set_saved_light(kind, x & 15, y, z & 15, v, has_sky);
        self.mark(x >> 4, z >> 4);
    }

    /// `World.computeLightValue` (`func_98179_a`).
    fn compute(world: &impl Chunks, kind: Kind, x: i32, y: i32, z: i32) -> i32 {
        compute_by(|cx, cz| world.chunk(cx, cz), kind, x, y, z)
    }

    /// `World.updateLightByType`. False when not every chunk within 17
    /// blocks is loaded (nothing changes then).
    pub fn update(&mut self, world: &mut impl Chunks, kind: Kind, x: i32, y: i32, z: i32) -> bool {
        if !near_exist(world, x, y, z, 17) {
            return false;
        }
        let at = |entry: u32| {
            (
                (entry & 63) as i32 - 32 + x,
                (entry >> 6 & 63) as i32 - 32 + y,
                (entry >> 12 & 63) as i32 - 32 + z,
            )
        };
        let entry = |ex: i32, ey: i32, ez: i32| {
            (ex - x + 32) as u32 | ((ey - y + 32) as u32) << 6 | ((ez - z + 32) as u32) << 12
        };
        let mut queue = std::mem::take(&mut self.queue);
        queue.clear();
        let stored = i32::from(saved(world, kind, x, y, z));
        let computed = Self::compute(world, kind, x, y, z);
        if computed > stored {
            queue.push(ORIGIN);
        } else if computed < stored {
            // Darkening: clear what the old light reached, collecting the
            // cells to light again.
            queue.push(ORIGIN | (stored as u32) << 18);
            let mut next = 0;
            while next < queue.len() {
                let item = queue[next];
                next += 1;
                let (ex, ey, ez) = at(item);
                let level = (item >> 18 & 15) as i32;
                if i32::from(saved(world, kind, ex, ey, ez)) != level {
                    continue;
                }
                self.set_saved(world, kind, ex, ey, ez, 0);
                if level == 0 {
                    continue;
                }
                let distance = (ex - x).abs() + (ey - y).abs() + (ez - z).abs();
                if distance >= 17 {
                    continue;
                }
                for (dx, dy, dz) in FACES {
                    let (nx, ny, nz) = (ex + dx, ey + dy, ez + dz);
                    let blocking = opacity(block(world, nx, ny, nz)).max(1);
                    let around = i32::from(saved(world, kind, nx, ny, nz));
                    if around == level - blocking && queue.len() < QUEUE {
                        queue.push(entry(nx, ny, nz) | ((level - blocking) as u32) << 18);
                    }
                }
            }
        }
        // Brightening, from every collected cell.
        let mut next = 0;
        while next < queue.len() {
            let item = queue[next];
            next += 1;
            let (ex, ey, ez) = at(item);
            let current = i32::from(saved(world, kind, ex, ey, ez));
            let light = Self::compute(world, kind, ex, ey, ez);
            if light == current {
                continue;
            }
            self.set_saved(world, kind, ex, ey, ez, light as u8);
            if light <= current {
                continue;
            }
            let distance = (ex - x).abs() + (ey - y).abs() + (ez - z).abs();
            if distance >= 17 || queue.len() >= QUEUE - 6 {
                continue;
            }
            for (nx, ny, nz) in [
                (ex - 1, ey, ez),
                (ex + 1, ey, ez),
                (ex, ey - 1, ez),
                (ex, ey + 1, ez),
                (ex, ey, ez - 1),
                (ex, ey, ez + 1),
            ] {
                if i32::from(saved(world, kind, nx, ny, nz)) < light {
                    queue.push(entry(nx, ny, nz));
                }
            }
        }
        self.queue = queue;
        true
    }

    /// [`Light::update`] where its result is not needed: when the stored
    /// light is already what the cell computes, vanilla's update changes
    /// nothing whether or not the chunks around are loaded, so they are
    /// not looked up. The same result, faster: most checks find nothing.
    fn refresh(&mut self, world: &mut impl Chunks, kind: Kind, x: i32, y: i32, z: i32) {
        if i32::from(saved(world, kind, x, y, z)) != Self::compute(world, kind, x, y, z) {
            self.update(world, kind, x, y, z);
        }
    }

    /// `func_147451_t` where its result is not needed (see [`Light::refresh`]).
    pub fn check_quietly(&mut self, world: &mut impl Chunks, x: i32, y: i32, z: i32) {
        if self.has_sky {
            self.refresh(world, Kind::Sky, x, y, z);
        }
        self.refresh(world, Kind::Block, x, y, z);
    }

    /// `World.func_147451_t`: sky light (where the dimension has it), then
    /// block light.
    pub fn check(&mut self, world: &mut impl Chunks, x: i32, y: i32, z: i32) -> bool {
        let mut changed = false;
        if self.has_sky {
            changed |= self.update(world, Kind::Sky, x, y, z);
        }
        changed |= self.update(world, Kind::Block, x, y, z);
        changed
    }

    /// `World.markBlocksDirtyVertical`: sky light of a column between two
    /// heights, both included.
    fn dirty_vertical(&mut self, world: &mut impl Chunks, x: i32, z: i32, y1: i32, y2: i32) {
        if self.has_sky {
            for y in y1.min(y2)..=y1.max(y2) {
                self.refresh(world, Kind::Sky, x, y, z);
            }
        }
    }

    /// Changes a block as `World.setBlock` with `Chunk.func_150807_a`, for
    /// what light needs: the block is stored (a section is made for a block
    /// other than air), the height map and the column's sky light follow
    /// (`relightBlock`, or `generateSkylightMap` for a new section at or
    /// above the height map), the column is marked for the gap check, and
    /// `func_147451_t` runs at the cell. False when nothing was stored.
    pub fn set_block(
        &mut self,
        world: &mut impl Chunks,
        (x, y, z): (i32, i32, i32),
        id: u16,
        meta: u8,
    ) -> bool {
        if !in_limits(x, z) || !(0..256).contains(&y) {
            return false;
        }
        let (cx, cz, lx, lz) = (x >> 4, z >> 4, x & 15, z & 15);
        let has_sky = self.has_sky;
        let Some(chunk) = world.chunk_mut(cx, cz) else {
            return false;
        };
        let column_height = chunk.light.heights[(lz << 4 | lx) as usize];
        let old = chunk.block_id(lx, y, lz);
        // Vanilla checks light at the cell even when nothing changed.
        let same = chunk
            .block(lx, y, lz)
            .is_some_and(|b| (b.id, b.meta) == (id, meta));
        let Some(created) = (!same)
            .then(|| chunk.set_block(lx, y, lz, id, meta))
            .flatten()
        else {
            self.check_quietly(world, x, y, z);
            return false;
        };
        let stored = if created && y >= column_height {
            chunk.generate_skylight_map(has_sky);
            true
        } else {
            let (new_opacity, old_opacity) = (opacity(id), opacity(old));
            if new_opacity > 0 {
                if y >= column_height {
                    self.relight_block(world, (cx, cz), lx, y + 1, lz);
                }
            } else if y == column_height - 1 {
                self.relight_block(world, (cx, cz), lx, y, lz);
            }
            if let Some(chunk) = world.chunk_mut(cx, cz)
                && new_opacity != old_opacity
                && (new_opacity < old_opacity
                    || chunk.saved_light(Kind::Sky, lx, y, lz) > 0
                    || chunk.saved_light(Kind::Block, lx, y, lz) > 0)
            {
                chunk.propagate_skylight_occlusion(lx, lz);
            }
            true
        };
        self.mark(cx, cz);
        self.check_quietly(world, x, y, z);
        stored
    }

    /// `Chunk.relightBlock` of chunk `(cx, cz)` at a local column: the new
    /// height map value from `y` down, the column's sky light, then sky
    /// light of the column and its four neighbours between the old and the
    /// new height.
    fn relight_block(
        &mut self,
        world: &mut impl Chunks,
        (cx, cz): (i32, i32),
        x: i32,
        y: i32,
        z: i32,
    ) {
        let has_sky = self.has_sky;
        let Some(chunk) = world.chunk(cx, cz) else {
            return;
        };
        let index = (z << 4 | x) as usize;
        let old = chunk.light.heights[index] & 255;
        let mut new = old.max(y);
        while new > 0 && opacity(chunk.block_id(x, new - 1, z)) == 0 {
            new -= 1;
        }
        if new == old {
            return;
        }
        let (wx, wz) = (cx * 16 + x, cz * 16 + z);
        self.dirty_vertical(world, wx, wz, new, old);
        let Some(chunk) = world.chunk_mut(cx, cz) else {
            return;
        };
        chunk.light.heights[index] = new;
        if has_sky {
            if new < old {
                for cell in new..old {
                    chunk.set_sky_if_section(x, cell, z, 15);
                }
            } else {
                for cell in old..new {
                    chunk.set_sky_if_section(x, cell, z, 0);
                }
            }
            let mut light = 15;
            let mut cell = new;
            while cell > 0 && light > 0 {
                cell -= 1;
                let blocking = opacity(chunk.block_id(x, cell, z)).max(1);
                light = (light - blocking).max(0);
                chunk.set_sky_if_section(x, cell, z, light as u8);
            }
        }
        let now = chunk.light.heights[index];
        let (low, high) = (old.min(now), old.max(now));
        if now < chunk.light.height_minimum {
            chunk.light.height_minimum = now;
        }
        self.mark(cx, cz);
        if has_sky {
            for (nx, nz) in [
                (wx - 1, wz),
                (wx + 1, wz),
                (wx, wz - 1),
                (wx, wz + 1),
                (wx, wz),
            ] {
                self.update_neighbor_height(world, (cx, cz), nx, nz, low, high);
            }
        }
    }

    /// `Chunk.updateSkylightNeighborHeight` of chunk `origin`, which counts
    /// as modified once the cells are updated.
    fn update_neighbor_height(
        &mut self,
        world: &mut impl Chunks,
        origin: (i32, i32),
        x: i32,
        z: i32,
        low: i32,
        high: i32,
    ) {
        if high > low && near_exist(world, x, 0, z, 16) {
            for y in low..high {
                self.refresh(world, Kind::Sky, x, y, z);
            }
            self.mark(origin.0, origin.1);
        }
    }

    /// `Chunk.checkSkylightNeighborHeight` of chunk `origin`.
    fn check_neighbor_height(
        &mut self,
        world: &mut impl Chunks,
        origin: (i32, i32),
        x: i32,
        z: i32,
        h: i32,
    ) {
        let y = height(world, x, z);
        if y > h {
            self.update_neighbor_height(world, origin, x, z, h, y + 1);
        } else if y < h {
            self.update_neighbor_height(world, origin, x, z, y, h + 1);
        }
    }

    /// `Chunk.recheckGaps` on the server: every column marked by a change
    /// of opacity relights the sky between its height and its neighbours'.
    fn recheck_gaps(&mut self, world: &mut impl Chunks, cx: i32, cz: i32) {
        if !near_exist(world, cx * 16 + 8, 0, cz * 16 + 8, 16) {
            return;
        }
        for x in 0..16 {
            for z in 0..16 {
                let index = (x + z * 16) as usize;
                let Some(chunk) = world.chunk_mut(cx, cz) else {
                    return;
                };
                if !chunk.light.sky_columns[index] {
                    continue;
                }
                chunk.light.sky_columns[index] = false;
                let h = chunk.height_value(x, z);
                let (wx, wz) = (cx * 16 + x, cz * 16 + z);
                let lowest = [(wx - 1, wz), (wx + 1, wz), (wx, wz - 1), (wx, wz + 1)]
                    .into_iter()
                    .map(|(nx, nz)| height_minimum(world, nx, nz))
                    .min()
                    .unwrap_or(0);
                self.check_neighbor_height(world, (cx, cz), wx, wz, lowest);
                for (nx, nz) in [(wx - 1, wz), (wx + 1, wz), (wx, wz - 1), (wx, wz + 1)] {
                    self.check_neighbor_height(world, (cx, cz), nx, nz, h);
                }
            }
        }
        if let Some(chunk) = world.chunk_mut(cx, cz) {
            chunk.light.gaps = false;
        }
    }

    /// One tick of an active chunk, as `WorldServer.func_147456_g` does for
    /// light: `enqueueRelightChecks`, then `func_150804_b(false)`.
    pub fn tick_chunk(&mut self, world: &mut impl Chunks, cx: i32, cz: i32) {
        self.relight_checks(world, cx, cz);
        let Some(chunk) = world.chunk(cx, cz) else {
            return;
        };
        if chunk.light.gaps && self.has_sky {
            self.recheck_gaps(world, cx, cz);
        }
        let Some(chunk) = world.chunk(cx, cz) else {
            return;
        };
        let populate = !chunk.light_populated && chunk.terrain_populated;
        if !chunk.light.ticked
            && let Some(chunk) = world.chunk_mut(cx, cz)
        {
            chunk.light.ticked = true;
        }
        if populate {
            self.populate(world, cx, cz);
        }
    }

    /// `Chunk.enqueueRelightChecks` (from `World.func_147467_a`, every tick
    /// of an active chunk): 8 of the chunk's 4096 section columns
    /// per tick, each air cell (and the border cells of a missing section)
    /// with `func_147451_t`, glowing neighbours first.
    fn relight_checks(&mut self, world: &mut impl Chunks, cx: i32, cz: i32) {
        // The counter moves by up to 8 at once: the checks do not read it,
        // and a chunk is changed (copied while a player's copy is on its
        // way) only once a tick, and not at all after the last check.
        let Some(first) = world.chunk(cx, cz).map(|chunk| chunk.light.relight_checks) else {
            return;
        };
        if first >= 4096 {
            return;
        }
        let last = (first + 8).min(4096);
        if let Some(chunk) = world.chunk_mut(cx, cz) {
            chunk.light.relight_checks = last;
        }
        for queued in first..last {
            let section = (queued % 16) as i32;
            let x = (queued / 16 % 16) as i32;
            let z = (queued / 256) as i32;
            let (wx, wz) = (cx * 16 + x, cz * 16 + z);
            let mut k = 0;
            while k < 16 {
                // Vanilla checks each cell (glowing neighbours first) with
                // func_147451_t. Almost every check changes nothing; those
                // are found with the chunks around looked up once. The
                // first cell where a check would change something is
                // checked in full, then the search goes on from there.
                let mut work = ([(0, 0, 0); 7], 0);
                {
                    let near = Near::new(&*world, cx, cz);
                    let Some(chunk) = near.chunk(cx, cz) else {
                        return;
                    };
                    while k < 16 && work.1 == 0 {
                        let y = section * 16 + k;
                        k += 1;
                        let check = if chunk.has_section(section) {
                            chunk.block_id(x, y, z) == 0
                        } else {
                            y & 15 == 0 || y & 15 == 15 || x == 0 || x == 15 || z == 0 || z == 15
                        };
                        if !check {
                            continue;
                        }
                        let (cells, len) = &mut work;
                        for cell @ (nx, ny, nz) in [
                            (wx, y - 1, wz),
                            (wx, y + 1, wz),
                            (wx - 1, y, wz),
                            (wx + 1, y, wz),
                            (wx, y, wz - 1),
                            (wx, y, wz + 1),
                        ] {
                            if emission(near.block(nx, ny, nz)) > 0 {
                                cells[*len] = cell;
                                *len += 1;
                            }
                        }
                        cells[*len] = (wx, y, wz);
                        *len += 1;
                        if cells[..*len]
                            .iter()
                            .all(|&(cx, cy, cz)| near.settled(self.has_sky, cx, cy, cz))
                        {
                            *len = 0;
                        }
                    }
                }
                let (cells, len) = work;
                for &(nx, ny, nz) in &cells[..len] {
                    self.check_quietly(world, nx, ny, nz);
                }
            }
        }
    }

    /// `Chunk.func_150809_p`: the first lighting of a populated chunk. It
    /// succeeds once the chunks around are loaded; then the border columns
    /// of the four neighbours are lit again (`func_150801_a`).
    pub fn populate(&mut self, world: &mut impl Chunks, cx: i32, cz: i32) {
        let mut lit = true;
        if self.has_sky {
            if chunks_exist(
                world,
                (cx * 16 - 1, 0, cz * 16 - 1),
                (cx * 16 + 1, 63, cz * 16 + 1),
            ) {
                'columns: for x in 0..16 {
                    for z in 0..16 {
                        if !self.light_column(world, cx, cz, x, z) {
                            lit = false;
                            break 'columns;
                        }
                    }
                }
                if lit {
                    self.light_side(world, cx - 1, cz, 3);
                    self.light_side(world, cx + 1, cz, 1);
                    self.light_side(world, cx, cz - 1, 0);
                    self.light_side(world, cx, cz + 1, 2);
                }
            } else {
                lit = false;
            }
        }
        if let Some(chunk) = world.chunk_mut(cx, cz) {
            chunk.light_populated = lit;
            if lit {
                self.lit.push((cx, cz));
            }
        }
    }

    /// `Chunk.func_150801_a`: one border of a populated neighbour.
    fn light_side(&mut self, world: &mut impl Chunks, cx: i32, cz: i32, side: u8) {
        if !world
            .chunk(cx, cz)
            .is_some_and(|chunk| chunk.terrain_populated)
        {
            return;
        }
        for i in 0..16 {
            let (x, z) = match side {
                3 => (15, i),
                1 => (0, i),
                0 => (i, 15),
                _ => (i, 0),
            };
            self.light_column(world, cx, cz, x, z);
        }
    }

    /// `Chunk.func_150811_f`: lights one column from its top section down,
    /// below the first opaque block too while above Y 63 or no fully
    /// opaque block below 63 was met; then every glowing block below. False
    /// when a cell could not be lit (chunks around not loaded).
    fn light_column(&mut self, world: &mut impl Chunks, cx: i32, cz: i32, x: i32, z: i32) -> bool {
        let Some(chunk) = world.chunk(cx, cz) else {
            return false;
        };
        let top = chunk.top_filled_segment();
        let (wx, wz) = (cx * 16 + x, cz * 16 + z);
        let mut solid = false;
        let mut deep = false;
        let mut y = top + 16 - 1;
        while y > 63 || (y > 0 && !deep) {
            let Some(chunk) = world.chunk(cx, cz) else {
                return false;
            };
            let blocking = opacity(chunk.block_id(x, y, z));
            if blocking == 255 && y < 63 {
                deep = true;
            }
            if !solid && blocking > 0 {
                solid = true;
            } else if solid && blocking == 0 && !self.check(world, wx, y, wz) {
                return false;
            }
            y -= 1;
        }
        while y > 0 {
            if world
                .chunk(cx, cz)
                .is_some_and(|chunk| emission(chunk.block_id(x, y, z)) > 0)
            {
                self.check_quietly(world, wx, y, wz);
            }
            y -= 1;
        }
        true
    }
}

/// Vanilla's `activeChunkSet`: the chunks within 7 of each player, in the
/// order vanilla's `HashSet<ChunkCoordIntPair>` iterates them (Java 8: by
/// bucket of the spread hash, then by insertion within a bucket), so that
/// light runs over them in vanilla's order. The set is cleared every tick
/// but keeps its table, so the bucket count is the largest it ever needed.
#[derive(Default)]
pub struct ActiveChunks {
    buckets: u32,
    /// The players' chunks the order was made for.
    centres: Vec<(i32, i32)>,
    order: Vec<(i32, i32)>,
}

impl ActiveChunks {
    const RADIUS: i32 = 7;

    /// The active chunks of players at these positions (x, z), in
    /// `playerEntities` order. Made again only when a player changed chunk.
    pub fn update(&mut self, players: impl IntoIterator<Item = (f64, f64)>) -> &[(i32, i32)] {
        // World.setActivePlayerChunksAndCheckLight: floor(pos / 16).
        let centres: Vec<(i32, i32)> = players
            .into_iter()
            .map(|(x, z)| ((x / 16.0).floor() as i32, (z / 16.0).floor() as i32))
            .collect();
        if centres == self.centres && self.buckets != 0 {
            return &self.order;
        }
        let mut seen = std::collections::HashSet::new();
        let mut inserted = Vec::new();
        for &(cx, cz) in &centres {
            for dx in -Self::RADIUS..=Self::RADIUS {
                for dz in -Self::RADIUS..=Self::RADIUS {
                    let pair = (cx + dx, cz + dz);
                    if seen.insert(pair) {
                        inserted.push(pair);
                    }
                }
            }
        }
        // HashMap grows from 16 buckets, doubling past 3/4 full.
        let mut buckets = self.buckets.max(16);
        while inserted.len() as u64 * 4 > u64::from(buckets) * 3 {
            buckets *= 2;
        }
        let bucket = |&(x, z): &(i32, i32)| {
            let h = chunk_pair_hash(x, z);
            (h ^ (h >> 16)) & (buckets - 1)
        };
        let mut order: Vec<(usize, (i32, i32))> = inserted.into_iter().enumerate().collect();
        order.sort_by_key(|(at, pair)| (bucket(pair), *at));
        self.buckets = buckets;
        self.centres = centres;
        self.order = order.into_iter().map(|(_, pair)| pair).collect();
        &self.order
    }
}

/// `ChunkCoordIntPair.hashCode`.
fn chunk_pair_hash(x: i32, z: i32) -> u32 {
    let i = 1_664_525_i32.wrapping_mul(x).wrapping_add(1_013_904_223);
    let j = 1_664_525_i32
        .wrapping_mul(z ^ -559_038_737)
        .wrapping_add(1_013_904_223);
    (i ^ j) as u32
}

/// The light state vanilla keeps in a loaded chunk besides the arrays.
#[derive(Clone, Debug)]
pub struct ChunkLight {
    /// `heightMap`: the Y above the highest block with light opacity.
    pub heights: [i32; 256],
    /// `heightMapMinimum`: 0 for a chunk read from disk (vanilla sets it
    /// only in `generateSkylightMap` and lowers it in `relightBlock`).
    pub height_minimum: i32,
    /// `updateSkylightColumns` and `isGapLightingUpdated`.
    pub sky_columns: [bool; 256],
    pub gaps: bool,
    /// `queuedLightChecks`: how far `enqueueRelightChecks` got since the
    /// chunk was loaded.
    pub relight_checks: u32,
    /// `field_150815_m`: ticked as an active chunk at least once.
    pub ticked: bool,
}

impl ChunkLight {
    pub fn new(heights: [i32; 256]) -> Self {
        Self {
            heights,
            height_minimum: 0,
            sky_columns: [false; 256],
            gaps: false,
            // Chunk's constructor sets queuedLightChecks to 4096: a chunk
            // read from disk has no checks left. Only the generator resets
            // it (ChunkProviderGenerate.provideChunk, D12).
            relight_checks: 4096,
            ticked: false,
        }
    }
}

impl Chunk {
    /// `Chunk.resetRelightChecks`: a new chunk from the generator has all
    /// 4096 relight checks ahead of it.
    pub fn reset_relight_checks(&mut self) {
        self.light.relight_checks = 0;
    }

    /// `Chunk.getHeightValue`.
    pub fn height_value(&self, x: i32, z: i32) -> i32 {
        self.light.heights[(z << 4 | x) as usize]
    }

    /// `Chunk.getSavedLightValue`: a missing section reads the kind's
    /// default above the height map and 0 below it.
    pub fn saved_light(&self, kind: Kind, x: i32, y: i32, z: i32) -> u8 {
        let Some(section) = self.section(y >> 4) else {
            return if y >= self.height_value(x, z) {
                kind.default_value()
            } else {
                0
            };
        };
        let index = ((y & 15) << 8 | z << 4 | x) as usize;
        match kind {
            Kind::Sky => super::nibble(section.sky_light.as_deref(), index),
            Kind::Block => super::nibble(Some(&section.block_light), index),
        }
    }

    fn set_saved_light(&mut self, kind: Kind, x: i32, y: i32, z: i32, v: u8, has_sky: bool) {
        let index = ((y & 15) << 8 | z << 4 | x) as usize;
        let Some(section) = self.section_mut(y >> 4) else {
            return;
        };
        match kind {
            Kind::Sky if has_sky => {
                if let Some(sky) = &mut section.sky_light {
                    super::set_nibble(sky, index, v);
                }
            }
            Kind::Sky => {}
            Kind::Block => super::set_nibble(&mut section.block_light, index, v),
        }
    }

    fn set_sky_if_section(&mut self, x: i32, y: i32, z: i32, v: u8) {
        self.set_saved_light(Kind::Sky, x, y, z, v, true);
    }

    /// `Chunk.propagateSkylightOcclusion`.
    fn propagate_skylight_occlusion(&mut self, x: i32, z: i32) {
        self.light.sky_columns[(x + z * 16) as usize] = true;
        self.light.gaps = true;
    }

    /// `Chunk.generateSkylightMap`: the height map of every column from the
    /// top section down (a column of air keeps its old value), and sky
    /// light from the top down while it lasts.
    pub fn generate_skylight_map(&mut self, has_sky: bool) {
        let top = self.top_filled_segment();
        self.light.height_minimum = i32::MAX;
        for x in 0..16 {
            for z in 0..16 {
                let mut y = top + 16 - 1;
                while y > 0 {
                    if opacity(self.block_id(x, y - 1, z)) != 0 {
                        self.light.heights[(z << 4 | x) as usize] = y;
                        if y < self.light.height_minimum {
                            self.light.height_minimum = y;
                        }
                        break;
                    }
                    y -= 1;
                }
                if has_sky {
                    let mut light = 15;
                    let mut cell = top + 16 - 1;
                    loop {
                        let mut blocking = opacity(self.block_id(x, cell, z));
                        if blocking == 0 && light != 15 {
                            blocking = 1;
                        }
                        light -= blocking;
                        if light > 0 {
                            self.set_sky_if_section(x, cell, z, light as u8);
                        }
                        cell -= 1;
                        if !(cell > 0 && light > 0) {
                            break;
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::Dimension;
    use fastnbt::{ByteArray, IntArray, Value};

    const STONE: u16 = 1;
    const GLOWSTONE: u16 = 89;

    /// Stone up to y = 3, lit as vanilla leaves such a chunk: sky 15 above
    /// the stone, 0 in it, no block light.
    fn flat_chunk(x: i32, z: i32, lit: bool) -> Chunk {
        let mut blocks = vec![0i8; 4096];
        blocks[..1024].fill(STONE as i8);
        let mut sky = vec![0i8; 2048];
        sky[512..].fill(-1);
        let section = Value::Compound(HashMap::from([
            ("Y".into(), Value::Byte(0)),
            ("Blocks".into(), Value::ByteArray(ByteArray::new(blocks))),
            (
                "Data".into(),
                Value::ByteArray(ByteArray::new(vec![0; 2048])),
            ),
            (
                "BlockLight".into(),
                Value::ByteArray(ByteArray::new(vec![0; 2048])),
            ),
            (
                "SkyLight".into(),
                Value::ByteArray(ByteArray::new(if lit { sky } else { vec![0; 2048] })),
            ),
        ]));
        let level = Value::Compound(HashMap::from([
            ("xPos".into(), Value::Int(x)),
            ("zPos".into(), Value::Int(z)),
            ("TerrainPopulated".into(), Value::Byte(1)),
            ("LightPopulated".into(), Value::Byte(i8::from(lit))),
            (
                "HeightMap".into(),
                Value::IntArray(IntArray::new(vec![4; 256])),
            ),
            ("Sections".into(), Value::List(vec![section])),
        ]));
        let nbt = fastnbt::to_bytes(&HashMap::from([("Level", level)])).unwrap();
        Chunk::decode(&nbt, Dimension::Overworld, x, z).unwrap()
    }

    /// Chunks -3..=3 around (0, 0): every update near the middle has the
    /// 17 blocks around it loaded.
    fn world() -> HashMap<(i32, i32), Chunk> {
        let mut world = HashMap::new();
        for x in -3..=3 {
            for z in -3..=3 {
                world.insert((x, z), flat_chunk(x, z, true));
            }
        }
        world
    }

    #[test]
    fn a_glowing_block_lights_by_taxicab_distance_across_chunks() {
        let mut world = world();
        let mut light = Light::new(true);
        // At x 15 of chunk (0, 0): its light reaches into chunk (1, 0).
        assert!(light.set_block(&mut world, (15, 8, 8), GLOWSTONE, 0));
        for (x, y, z, want) in [
            (15, 8, 8, 15),
            (16, 8, 8, 14),
            (18, 9, 8, 11),
            (15, 8, 1, 8),
            (15, 4, 8, 11),
        ] {
            assert_eq!(saved(&world, Kind::Block, x, y, z), want, "at {x} {y} {z}");
        }
        // In the stone, no light; the sky is untouched.
        assert_eq!(saved(&world, Kind::Block, 15, 3, 8), 0);
        assert_eq!(saved(&world, Kind::Sky, 16, 8, 8), 15);
        assert!(light.modified.contains(&(0, 0)) && light.modified.contains(&(1, 0)));
        // Taken away, the light goes everywhere.
        assert!(light.set_block(&mut world, (15, 8, 8), 0, 0));
        for (x, y, z) in [(15, 8, 8), (16, 8, 8), (18, 9, 8), (15, 4, 8)] {
            assert_eq!(saved(&world, Kind::Block, x, y, z), 0, "at {x} {y} {z}");
        }
    }

    #[test]
    fn light_crosses_a_section_border() {
        let mut world = world();
        let mut light = Light::new(true);
        // y 16 is the first of section 1, which does not exist yet: setting
        // the block makes it, with sky light the sky map gives it.
        light.set_block(&mut world, (8, 16, 8), GLOWSTONE, 0);
        assert_eq!(saved(&world, Kind::Block, 8, 15, 8), 14);
        assert_eq!(saved(&world, Kind::Block, 8, 17, 8), 14);
        assert_eq!(saved(&world, Kind::Sky, 8, 17, 8), 15);
        assert_eq!(height(&world, 8, 8), 17);
    }

    #[test]
    fn a_roof_shades_the_cells_under_it_and_the_height_map_follows() {
        let mut world = world();
        let mut light = Light::new(true);
        light.set_block(&mut world, (8, 10, 8), STONE, 0);
        assert_eq!(height(&world, 8, 8), 11);
        // Under one block, light comes from the sides: 15 - 1.
        assert_eq!(saved(&world, Kind::Sky, 8, 9, 8), 14);
        assert_eq!(saved(&world, Kind::Sky, 8, 4, 8), 14);
        light.set_block(&mut world, (8, 10, 8), 0, 0);
        assert_eq!(height(&world, 8, 8), 4);
        assert_eq!(saved(&world, Kind::Sky, 8, 9, 8), 15);
    }

    #[test]
    fn a_ticked_chunk_is_lit_once_its_neighbours_are_loaded() {
        // Sky as generated, but a glowing block in the stone was never lit:
        // func_150809_p checks the glowing blocks under the ground.
        let mut unlit = flat_chunk(0, 0, true);
        unlit.light_populated = false;
        unlit.set_block(8, 2, 8, GLOWSTONE, 0).unwrap();
        let mut world = world();
        world.insert((0, 0), unlit.clone());
        let mut light = Light::new(true);
        assert_eq!(saved(&world, Kind::Block, 8, 2, 8), 0);
        light.tick_chunk(&mut world, 0, 0);
        let chunk = world.chunk(0, 0).unwrap();
        assert!(chunk.light_populated && chunk.ticked());
        assert_eq!(saved(&world, Kind::Block, 8, 2, 8), 15);
        assert_eq!(light.lit, [(0, 0)]);
        // Without its neighbours it waits.
        let mut alone = HashMap::from([((0, 0), unlit)]);
        light.tick_chunk(&mut alone, 0, 0);
        assert!(!alone[&(0, 0)].light_populated);
        assert_eq!(saved(&alone, Kind::Block, 8, 2, 8), 0);
    }

    #[test]
    fn only_a_new_chunk_rechecks_its_light() {
        let mut world = world();
        // A dark air cell above the ground, as a broken light map has it.
        world
            .get_mut(&(0, 0))
            .unwrap()
            .set_saved_light(Kind::Sky, 8, 8, 8, 0, true);
        let mut light = Light::new(true);
        // Read from disk: vanilla's chunk starts with no checks left.
        for _ in 0..512 {
            light.tick_chunk(&mut world, 0, 0);
        }
        assert_eq!(saved(&world, Kind::Sky, 8, 8, 8), 0);
        // From the generator: 8 columns a tick, all 4096 in 512 ticks.
        world.get_mut(&(0, 0)).unwrap().reset_relight_checks();
        for _ in 0..512 {
            light.tick_chunk(&mut world, 0, 0);
        }
        assert_eq!(saved(&world, Kind::Sky, 8, 8, 8), 15);
        assert!(light.modified.contains(&(0, 0)));
    }

    /// What the relight checks of a tick cost on new, lit chunks:
    /// `cargo test --release -p ferrite-server --lib light_tick_cost -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn light_tick_cost() {
        // The server's chunk map hashes as the loader's does.
        let mut world: HashMap<
            _,
            _,
            std::hash::BuildHasherDefault<crate::world::loading::KeyHasher>,
        > = world().into_iter().collect();
        // As if generated: every relight check ahead.
        for chunk in world.values_mut() {
            chunk.reset_relight_checks();
        }
        let mut light = Light::new(true);
        let started = std::time::Instant::now();
        // 512 ticks: every relight check of 25 chunks.
        for _ in 0..512 {
            for x in -2..=2 {
                for z in -2..=2 {
                    light.tick_chunk(&mut world, x, z);
                }
            }
        }
        println!(
            "one chunk's light tick: {:?}",
            started.elapsed() / (512 * 25)
        );
        assert!(light.modified.is_empty(), "lit chunks need no change");
    }

    #[test]
    fn active_chunks_are_those_within_seven_of_a_player() {
        let mut set = ActiveChunks::default();
        let active = set.update([(8.0, 8.0), (8.0 + 16.0 * 20.0, 8.0)]).to_vec();
        assert_eq!(active.len(), 2 * 15 * 15);
        assert!(active.contains(&(-7, 7)) && active.contains(&(27, -7)));
        assert!(!active.contains(&(8, 0)));
        // One player: the order of a Java HashSet of 225 pairs, not the
        // order they were added in.
        let mut fresh = ActiveChunks::default();
        let one = fresh.update([(0.5, 0.5)]).to_vec();
        assert_eq!(one.len(), 225);
        assert_ne!(one[..3], [(-7, -7), (-7, -6), (-7, -5)]);
        // Vanilla clears the set but keeps its table: after two players,
        // one player's chunks come in the order of the larger table.
        let after = set.update([(0.5, 0.5)]).to_vec();
        assert_eq!(after.len(), 225);
        assert_ne!(after, one);
        let mut sorted = (after.clone(), one.clone());
        sorted.0.sort_unstable();
        sorted.1.sort_unstable();
        assert_eq!(sorted.0, sorted.1);
    }
}
