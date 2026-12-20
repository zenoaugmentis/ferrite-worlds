//! The world side of players, run on the tick thread.
//!
//! D08: place a joining player like vanilla 1.7.10 and send the chunks of
//! the view square around them, nearest first, at most one Map Chunk Bulk of
//! 5 columns per player per tick.
//!
//! D09: check every movement packet like vanilla (`world::movement`), keep
//! the view square centred on the player (moved after 8 blocks into another
//! chunk, as vanilla's `PlayerManager` does; D11), unload columns that leave it on the
//! client, and drop a chunk from memory once no player's view holds it.
//!
//! D10: break blocks by hand and place them in creative like vanilla, send
//! the changes to every client that has the column, and save changed
//! chunks (on unload, every 900 ticks, on `save-all` and on stop) and each
//! player's position (`playerdata/<uuid>.dat`, on leave and with the world).

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender};
use std::time::Instant;

use ferrite_protocol::interact::{
    self as packets, BlockRecord, Digging, EFFECT_BLOCK_BREAK, ItemStack, Placement,
};
use ferrite_protocol::play::{MAX_BULK_COLUMNS, PlayerMovement, PlayerPosition};
use ferrite_server::metrics::SessionMetrics;
use ferrite_server::world::collision::BlockView;
use ferrite_server::world::interact::{self, DIG_REACH_SQ, EARLY_FINISH, PLACE_REACH_SQ};
use ferrite_server::world::light::{self, Chunks, Kind, Light};
use ferrite_server::world::loading::{ChunkKey, ChunkLoader, ChunkState, RequestStatus};
use ferrite_server::world::movement::{Correction, MovePacket, Mover, Outcome, Rules};
use ferrite_server::world::player_data::{PlayerData, PlayerFiles};
use ferrite_server::world::spawn::{SpawnRandom, fuzz_radius, spawn_y};
use ferrite_server::world::ticks::{self, JavaRandom, ScheduledTicks, UpdateLcg};
use ferrite_server::world::{Chunk, Dimension, LevelInfo, blocks, save_level_time};
use tokio::sync::mpsc::Sender as Outbox;
use tokio::sync::mpsc::error::TrySendError;
use tokio::sync::watch;

use crate::players::{ChunkColumn, Outgoing, SessionId, UnloadColumn};

/// Requests from network tasks and the console to the world thread.
pub enum WorldRequest {
    Join {
        session: SessionId,
        name: String,
        /// Names the player's file in `playerdata`.
        uuid: String,
        outbox: Outbox<Outgoing>,
        /// Teleports and corrections: only the latest matters, and it must
        /// not wait behind chunks in `outbox`.
        position: watch::Sender<Option<PlayerPosition>>,
        kick: Arc<watch::Sender<Option<String>>>,
    },
    Leave {
        session: SessionId,
    },
    Move {
        session: SessionId,
        movement: PlayerMovement,
    },
    /// The network task wrote a chunk batch to the client's socket.
    Written {
        session: SessionId,
        batch: u64,
        columns: Vec<(i32, i32)>,
    },
    /// Digging, placing and the held item (D10).
    Act {
        session: SessionId,
        action: Action,
    },
    /// A console line other than `stop`.
    Console(String),
}

/// A client packet about blocks or the held item.
#[derive(Debug)]
pub enum Action {
    Dig(Digging),
    Place(Placement),
    /// The hotbar slot in hand.
    HeldItem(i16),
    /// Entity Action: 1 starts sneaking, 2 stops.
    Entity(u8),
    /// A creative player put a stack into a window slot.
    Creative {
        slot: i16,
        stack: Option<ItemStack>,
    },
}

/// Handle for network tasks.
pub type WorldSender = Sender<WorldRequest>;

pub struct GameOptions {
    pub view_distance: i32,
    pub spawn_protection: i32,
    pub creative: bool,
    /// Adventure players may not break or place blocks by hand.
    pub adventure: bool,
    pub allow_flight: bool,
    /// Where the world and its `playerdata` are.
    pub world_dir: PathBuf,
    /// Chunk I/O threads, for the metrics report (D11).
    pub io_threads: usize,
    /// Measure the session (`--metrics`, D11). Off, nothing is collected.
    pub metrics: bool,
}

/// Vanilla saves players and changed chunks every 900 ticks (45 s).
const AUTOSAVE_TICKS: u64 = 900;
/// Hotbar size; window slots 36..=44 hold it.
const HOTBAR: usize = 9;

/// Vanilla recentres a player's chunks after 8 blocks (squared: 64).
const RECENTRE_DISTANCE_SQ: f64 = 64.0;
/// Vanilla repeats an unconfirmed teleport every 20 ticks.
const RESEND_TICKS: u64 = 20;
/// A player held at the same chunk is logged again after 5 s.
const HELD_LOG_TICKS: u64 = 100;
/// Falls shorter than this are not logged (a jump falls about 1.25).
const LOGGED_FALL: f32 = 2.0;

/// What happened to the chunks of one player's first view square.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Stats {
    /// Already loaded (or loading) when this player needed it.
    from_cache: usize,
    /// Read from disk for this player.
    from_disk: usize,
    sent: usize,
    /// Stored but not yet populated or lit: vanilla does not send these.
    not_ready: usize,
    /// Not in the world (never generated).
    missing: usize,
    failed: usize,
}

enum Phase {
    /// Waiting for the chunk of the spawn column.
    Placing {
        x: i32,
        z: i32,
    },
    Playing,
}

/// Changed blocks of one column, to send together.
type ColumnChanges = ((i32, i32), Vec<(i32, i32, i32)>);

/// A dig in progress: where it started, and the tick it started.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Dig {
    at: (i32, i32, i32),
    tick: u64,
}

struct Player {
    name: String,
    uuid: String,
    /// The player's file as read (or new): its unknown tags are kept.
    data: PlayerData,
    /// The file exists but could not be read: it is never overwritten
    /// until a later read succeeds (see [`write_player`]).
    file_unreadable: bool,
    outbox: Outbox<Outgoing>,
    position: watch::Sender<Option<PlayerPosition>>,
    kick: Arc<watch::Sender<Option<String>>>,
    phase: Phase,
    mover: Option<Mover>,
    /// Chunks of the current view square.
    view: HashSet<(i32, i32)>,
    /// Chunks of the view still to send, nearest first.
    pending: Vec<(i32, i32)>,
    /// Columns queued to and written to the client.
    client: ClientChunks,
    /// Columns that left the view and still have to be unloaded on the
    /// client, with what the client had of them (to restore on re-entry).
    unloads: Vec<UnloadColumn>,
    /// Position of the last recentring.
    managed: (f64, f64),
    /// Chunks this player found in the loader when it first needed them.
    seen: HashSet<(i32, i32)>,
    stats: Stats,
    /// The first view square is complete and was logged.
    first_view_logged: bool,
    /// Tick of the last teleport sent while waiting for confirmation.
    last_teleport_tick: u64,
    /// The chunk the player was last held at and the tick it was logged.
    held_logged: Option<((i32, i32), u64)>,
    sneaking: bool,
    held_slot: usize,
    /// What a creative player put in the hotbar. Survival players have
    /// no inventory yet: their hands are empty.
    hotbar: [Option<ItemStack>; HOTBAR],
    /// The last dig started (vanilla's partially destroyed block).
    dig: Option<Dig>,
    /// A dig finished too early, broken once its time is up.
    finishing: Option<Dig>,
    /// Blocks to send to this client, as they are when sent.
    changed: Vec<(i32, i32, i32)>,
}

/// The data of a player who left before it was written.
struct UnsavedPlayer {
    name: String,
    data: PlayerData,
    file_unreadable: bool,
}

/// Writes a player's file. A file that could not be read is read again
/// first: if it reads now, its tags are kept with the new position; if it
/// still does not, it is left as it is and the write counts as failed, so
/// a passing read error never replaces the file (and the inventory and
/// tags of mods in it). Vanilla starts such a player afresh and overwrites
/// it; Ferrite does not.
fn write_player(
    files: &PlayerFiles,
    uuid: &str,
    data: &mut PlayerData,
    file_unreadable: &mut bool,
) -> Result<(), String> {
    if *file_unreadable {
        match files.load(uuid) {
            Ok(file) => {
                if let Some(file) = file {
                    data.keep_tags_of(file);
                }
                *file_unreadable = false;
            }
            Err(error) => {
                return Err(format!(
                    "its file could not be read and is kept unchanged: {error}"
                ));
            }
        }
    }
    files.save(uuid, data).map_err(|error| error.to_string())
}

/// The world's clock as the network threads read it: a joining player gets
/// it right after Spawn Position, before its position, as vanilla's
/// `initializeConnectionToPlayer` sends it.
pub struct Clock {
    age: std::sync::atomic::AtomicI64,
    day: std::sync::atomic::AtomicI64,
    daylight_cycle: bool,
}

impl Clock {
    fn set(&self, age: i64, day: i64) {
        self.age.store(age, std::sync::atomic::Ordering::Relaxed);
        self.day.store(day, std::sync::atomic::Ordering::Relaxed);
    }

    /// S→C Time Update with the clock as it is now.
    pub fn frame(&self) -> Vec<u8> {
        ferrite_protocol::play::encode_time_update(
            self.age.load(std::sync::atomic::Ordering::Relaxed),
            self.day.load(std::sync::atomic::Ordering::Relaxed),
            self.daylight_cycle,
        )
    }
}

pub struct Game {
    loader: ChunkLoader,
    files: PlayerFiles,
    /// Players who left while their file could not be written, by UUID:
    /// written again by every save, and taken back if they rejoin first.
    unsaved_players: HashMap<String, UnsavedPlayer>,
    /// Loaded chunks changed since they were last saved.
    dirty: HashSet<(i32, i32)>,
    /// Vanilla's light engine for the Overworld (D13).
    light: Light,
    /// The world's clock (D13): age (`Time`) and time of day (`DayTime`).
    time: i64,
    day_time: i64,
    clock: Arc<Clock>,
    /// Scheduled block updates (D13).
    scheduled: ScheduledTicks,
    /// `updateLCG` and `World.rand`, seeded from the world seed.
    lcg: UpdateLcg,
    world_random: JavaRandom,
    /// `ambientTickCountdown`: ticks until cave sounds are tried.
    ambient_countdown: i32,
    /// Players in the order they entered the world (`playerEntities`).
    entered: Vec<SessionId>,
    /// `activeChunkSet` and its order.
    active: light::ActiveChunks,
    level: LevelInfo,
    options: GameOptions,
    random: SpawnRandom,
    requests: Receiver<WorldRequest>,
    players: HashMap<SessionId, Player>,
    /// How many players' views hold each chunk.
    viewers: HashMap<(i32, i32), u32>,
    light_halo: HashSet<(i32, i32)>,
    tick: u64,
    metrics: Option<SessionMetrics>,
}

/// What one client has of each column: queued to its connection, and
/// written to its socket. Movement is checked only against written columns:
/// until then the client cannot stand on them.
#[derive(Default)]
struct ClientChunks {
    /// Queued or written columns and the batch that carries each.
    queued: HashMap<(i32, i32), u64>,
    written: HashSet<(i32, i32)>,
    /// Columns that left the view and whose unload is not queued yet. They
    /// keep receiving write reports, so a column coming back stays exact.
    leaving: HashMap<(i32, i32), Held>,
    next_batch: u64,
}

/// What the client has of a column that left the view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Held {
    batch: u64,
    written: bool,
}

impl ClientChunks {
    /// Columns queued and not yet written to the socket.
    fn pending(&self) -> usize {
        self.queued
            .keys()
            .filter(|column| !self.written.contains(column))
            .count()
    }

    fn queue(&mut self, columns: &[(i32, i32)]) -> u64 {
        let batch = self.next_batch;
        self.next_batch += 1;
        for &column in columns {
            self.queued.insert(column, batch);
        }
        batch
    }

    /// A batch reached the socket. A column queued again since (after an
    /// unload) waits for its own batch.
    fn written(&mut self, batch: u64, columns: &[(i32, i32)]) {
        for column in columns {
            if self.queued.get(column) == Some(&batch) {
                self.written.insert(*column);
            } else if let Some(held) = self.leaving.get_mut(column)
                && held.batch == batch
            {
                held.written = true;
            }
        }
    }

    fn has(&self, column: (i32, i32)) -> bool {
        self.written.contains(&column)
    }

    /// The client has the column or will have it: changes to it must
    /// follow the copy on its way.
    fn may_have(&self, column: (i32, i32)) -> bool {
        self.queued.contains_key(&column) || self.leaving.contains_key(&column)
    }

    #[cfg(test)]
    fn is_queued(&self, column: (i32, i32)) -> bool {
        self.queued.contains_key(&column)
    }

    /// A column leaves the view; `true` if the client may have it and it
    /// must be unloaded there.
    fn leave(&mut self, column: (i32, i32)) -> bool {
        let Some(batch) = self.queued.remove(&column) else {
            return false;
        };
        let written = self.written.remove(&column);
        self.leaving.insert(column, Held { batch, written });
        true
    }

    /// A column back in view before its unload was queued: it stays with
    /// the client as it is (`true`), with no new send needed.
    fn come_back(&mut self, column: (i32, i32)) -> bool {
        let Some(held) = self.leaving.remove(&column) else {
            return false;
        };
        self.queued.insert(column, held.batch);
        if held.written {
            self.written.insert(column);
        }
        true
    }

    /// The unloads of these columns are queued: later reports of their old
    /// batches no longer count.
    fn unloaded(&mut self, columns: impl IntoIterator<Item = (i32, i32)>) {
        for column in columns {
            self.leaving.remove(&column);
        }
    }
}

/// The loaded Overworld chunks, as the light engine reads and changes them.
struct Loaded<'a>(&'a mut ChunkLoader);

impl Chunks for Loaded<'_> {
    fn chunk(&self, x: i32, z: i32) -> Option<&Chunk> {
        match self.0.state(overworld(x, z)) {
            Some(ChunkState::Ready(chunk)) => Some(chunk),
            _ => None,
        }
    }

    fn chunk_mut(&mut self, x: i32, z: i32) -> Option<&mut Chunk> {
        self.0.chunk_mut(overworld(x, z))
    }
}

/// Blocks a player may be checked against: loaded and written to them.
struct PlayerView<'a> {
    loader: &'a ChunkLoader,
    client: &'a ClientChunks,
}

impl BlockView for PlayerView<'_> {
    fn block(&self, x: i32, y: i32, z: i32) -> Option<(u16, u8)> {
        // Above and below the world there is only air, in every column.
        if !(0..256).contains(&y) {
            return Some((0, 0));
        }
        let (cx, cz) = (x.div_euclid(16), z.div_euclid(16));
        if !self.client.has((cx, cz)) {
            return None;
        }
        match self.loader.state(overworld(cx, cz)) {
            Some(ChunkState::Ready(chunk)) => chunk
                .block(x.rem_euclid(16), y, z.rem_euclid(16))
                .map(|block| (block.id, block.meta)),
            _ => None,
        }
    }
}

impl Game {
    pub fn new(
        loader: ChunkLoader,
        level: LevelInfo,
        options: GameOptions,
        requests: Receiver<WorldRequest>,
    ) -> Self {
        Self {
            loader,
            files: PlayerFiles::new(&options.world_dir),
            unsaved_players: HashMap::new(),
            dirty: HashSet::new(),
            light: Light::new(true),
            time: level.time,
            day_time: level.day_time,
            clock: Arc::new(Clock {
                age: level.time.into(),
                day: level.day_time.into(),
                daylight_cycle: level.daylight_cycle,
            }),
            scheduled: ScheduledTicks::default(),
            lcg: UpdateLcg::new(JavaRandom::new(level.seed).next_int()),
            world_random: JavaRandom::new(level.seed ^ 0x5eed),
            ambient_countdown: 0,
            entered: Vec::new(),
            active: light::ActiveChunks::default(),
            level,
            random: SpawnRandom::from_clock(),
            requests,
            players: HashMap::new(),
            viewers: HashMap::new(),
            light_halo: HashSet::new(),
            tick: 0,
            metrics: options
                .metrics
                .then(|| SessionMetrics::new(options.io_threads)),
            options,
        }
    }

    /// The clock for the network threads.
    pub fn clock(&self) -> Arc<Clock> {
        Arc::clone(&self.clock)
    }

    /// What the session measured so far (D11), with `--metrics`.
    pub fn metrics(&self) -> Option<&SessionMetrics> {
        self.metrics.as_ref()
    }

    /// One server tick.
    pub fn tick(&mut self, publish_budget: usize) {
        let started = Instant::now();
        self.tick += 1;
        if self.tick == 1 {
            // World's constructor: rand.nextInt(12000).
            self.ambient_countdown = self.world_random.next_int_below(12000);
        }
        // MinecraftServer.updateTimeLightAndEntities: the clock goes out
        // every 20 ticks, before the world ticks.
        if self.tick.is_multiple_of(20) {
            let frame = self.time_frame();
            // Login already sends the clock. A slow spawn chunk must not
            // let another periodic update overtake the initial position.
            for player in self.players.values().filter(|p| p.mover.is_some()) {
                let _ = player.outbox.try_send(Outgoing::Frames(frame.clone()));
            }
        }
        // Vanilla ticks the world before it reads the clients' packets and
        // the console.
        self.tick_world();
        while let Ok(request) = self.requests.try_recv() {
            match request {
                WorldRequest::Join {
                    session,
                    name,
                    uuid,
                    outbox,
                    position,
                    kick,
                } => self.join(session, name, uuid, outbox, position, kick),
                WorldRequest::Leave { session } => self.leave(session),
                WorldRequest::Act { session, action } => self.act(session, action),
                WorldRequest::Move { session, movement } => self.movement(session, movement),
                WorldRequest::Written {
                    session,
                    batch,
                    columns,
                } => {
                    if let Some(player) = self.players.get_mut(&session) {
                        player.client.written(batch, &columns);
                    }
                }
                WorldRequest::Console(line) => self.console(&line),
            }
        }
        for key in self.loader.publish_ready(publish_budget) {
            self.chunk_loaded(key);
        }
        // Failed writes stay unsaved in the loader and are retried by the
        // next save; report them as they come.
        for failure in self.loader.poll_writes() {
            let ChunkKey { x, z, .. } = failure.key;
            println!("Saving chunk ({x}, {z}) failed: {}", failure.error);
        }
        let sessions: Vec<SessionId> = self.players.keys().copied().collect();
        for session in sessions {
            self.advance(session);
        }
        if self.tick.is_multiple_of(AUTOSAVE_TICKS) {
            self.save(false);
        }
        self.measure(started);
    }

    /// The world's part of a tick (`WorldServer.tick`), D13: every active
    /// chunk (`func_147456_g`) checks its light. Unloaded chunks within the
    /// radius are skipped; vanilla would load them.
    fn tick_world(&mut self) {
        self.time += 1;
        if self.level.daylight_cycle {
            self.day_time += 1;
        }
        self.clock.set(self.time, self.day_time);
        self.run_scheduled();

        // func_147456_g: the active chunks, a light check near a player,
        // then each chunk's sounds, light, weather and random ticks.
        let placed: Vec<(f64, f64, f64)> = self
            .entered
            .iter()
            .filter_map(|session| self.players.get(session)?.mover.as_ref())
            .map(|mover| (mover.x, mover.y, mover.z))
            .collect();
        let active = self
            .active
            .update(placed.iter().map(|&(x, _, z)| (x, z)))
            .to_vec();
        if self.ambient_countdown > 0 {
            self.ambient_countdown -= 1;
        }
        if !placed.is_empty() {
            let (x, y, z) = placed[self.world_random.next_int_below(placed.len() as i32) as usize];
            let mut near = |at: f64| at.floor() as i32 + self.world_random.next_int_below(11) - 5;
            let (x, y, z) = (near(x), near(y), near(z));
            self.light
                .check_quietly(&mut Loaded(&mut self.loader), x, y, z);
        }
        for (cx, cz) in active {
            // Vanilla loads an active chunk that is not loaded; this
            // server leaves it out.
            if Loaded(&mut self.loader).chunk(cx, cz).is_none() {
                continue;
            }
            if self.ambient_countdown == 0 {
                self.cave_sound(cx, cz, &placed);
            }
            self.light.tick_chunk(&mut Loaded(&mut self.loader), cx, cz);
            // Lightning needs a thunderstorm, which this server has not.
            self.world_random.next_int_below(100_000);
            if self.world_random.next_int_below(16) == 0 {
                // Ice and snow pick a column (D14 makes them form).
                self.lcg.step();
            }
            let loaded = Loaded(&mut self.loader);
            let chunk = loaded.chunk(cx, cz).expect("checked above");
            for section in chunk.random_tick_sections() {
                for _ in 0..ticks::RANDOM_TICKS_PER_SECTION {
                    let (x, y, z) = self.lcg.pick();
                    let id = chunk.block_id(x, section * 16 + y, z);
                    // A block that ticks randomly reacts here (D14).
                    let _ = blocks::ticks_randomly(id);
                }
            }
        }
        let visible: HashSet<_> = self
            .players
            .values()
            .flat_map(|p| p.view.iter().copied())
            .collect();
        let mut targets: Vec<_> = visible
            .iter()
            .copied()
            .filter(|&(x, z)| {
                matches!(
                    self.loader.state(overworld(x, z)),
                    Some(ChunkState::Ready(c)) if c.needs_initial_light()
                )
            })
            .collect();
        targets.sort_unstable();

        // Initial lighting reads a 5x5 neighbourhood around each target, so
        // every chunk within a 2-chunk halo of a target must be loaded too.
        // The halo is the 17-block (2-chunk) ring of chunks that are not
        // themselves visible but are needed as light sources for the targets.
        let mut halo = HashSet::new();
        for &(x, z) in &targets {
            for dx in -2..=2 {
                for dz in -2..=2 {
                    let p = (x + dx, z + dz);
                    if !visible.contains(&p) {
                        halo.insert(p);
                    }
                }
            }
        }

        let old = std::mem::replace(&mut self.light_halo, halo);
        for &p in self.light_halo.difference(&old) {
            *self.viewers.entry(p).or_insert(0) += 1;
        }
        let released: Vec<_> = old.difference(&self.light_halo).copied().collect();
        for p in released {
            self.release(p);
        }
        for &(x, z) in &self.light_halo {
            let k = overworld(x, z);
            if self.loader.state(k).is_none() {
                let _ = self.loader.request(k);
            }
        }

        let mut remaining = 4;
        for (x, z) in targets {
            if (-2..=2).all(|dx| {
                (-2..=2).all(|dz| {
                    matches!(
                        self.loader.state(overworld(x + dx, z + dz)),
                        Some(ChunkState::Ready(_))
                    )
                })
            }) {
                self.light.populate(&mut Loaded(&mut self.loader), x, z);
                remaining -= 1;
                if remaining == 0 {
                    break;
                }
            }
        }
        self.dirty.extend(self.light.modified.drain(..));
        // The first streaming pass may have skipped this column before
        // its neighbours arrived. Retry on the lighting transition only.
        for coord in self.light.lit.drain(..) {
            self.dirty.insert(coord);
            for player in self.players.values_mut() {
                if player.view.contains(&coord)
                    && !player.client.may_have(coord)
                    && !player.pending.contains(&coord)
                {
                    player.pending.push(coord);
                }
            }
        }
    }

    /// `World.func_147467_a`: in a dark, empty cell of the chunk near a
    /// player (but not within 2 blocks), a cave sound, then a pause of
    /// 6000..18000 ticks.
    fn cave_sound(&mut self, cx: i32, cz: i32, players: &[(f64, f64, f64)]) {
        let k = self.lcg.step();
        let (x, z, y) = (cx * 16 + (k & 15), cz * 16 + (k >> 8 & 15), k >> 16 & 127);
        let world = Loaded(&mut self.loader);
        let id = light::block(&world, x, y, z);
        let air = id == 0 || blocks::info(id).is_none();
        if !air {
            return;
        }
        let full = light::saved(&world, Kind::Sky, x, y, z).max(light::saved(
            &world,
            Kind::Block,
            x,
            y,
            z,
        ));
        if i32::from(full) > self.world_random.next_int_below(8)
            || light::saved(&world, Kind::Sky, x, y, z) > 0
        {
            return;
        }
        let (sx, sy, sz) = (f64::from(x) + 0.5, f64::from(y) + 0.5, f64::from(z) + 0.5);
        let distance = |&(px, py, pz): &(f64, f64, f64)| {
            (px - sx).powi(2) + (py - sy).powi(2) + (pz - sz).powi(2)
        };
        // getClosestPlayer within 8: the first of the nearest.
        let closest = players.iter().map(distance).filter(|&d| d < 64.0).fold(
            None,
            |best: Option<f64>, d| match best {
                Some(b) if b <= d => Some(b),
                _ => Some(d),
            },
        );
        if closest.is_none_or(|d| d <= 4.0) {
            return;
        }
        let pitch = 0.8 + self.world_random.next_float() * 0.2;
        let frame = ferrite_protocol::play::encode_sound_effect(
            "ambient.cave.cave",
            sx,
            sy,
            sz,
            0.7,
            pitch,
        );
        for player in self.players.values() {
            if let Some(mover) = &player.mover
                && distance(&(mover.x, mover.y, mover.z)) < 16.0 * 16.0
            {
                let _ = player.outbox.try_send(Outgoing::Frames(frame.clone()));
            }
        }
        self.ambient_countdown = self.world_random.next_int_below(12000) + 6000;
    }

    /// `WorldServer.tickUpdates`: the scheduled updates due now, at most
    /// 1000. An update whose block is still there runs it (D14 gives the
    /// blocks their reactions); one in an unloaded chunk is dropped, as
    /// vanilla's reschedule there finds no chunk.
    fn run_scheduled(&mut self) {
        for update in self.scheduled.take_due(self.time) {
            let world = Loaded(&mut self.loader);
            let (x, y, z) = (update.x, update.y, update.z);
            if !(0..256).contains(&y) || world.chunk(x >> 4, z >> 4).is_none() {
                continue;
            }
            let id = light::block(&world, x, y, z);
            if id != 0 && blocks::info(id).is_some() && blocks::same_block(id, update.block) {
                // The block's updateTick (D14).
            }
        }
    }

    /// A chunk read from disk: its `TileTicks` join the queue, as vanilla's
    /// `func_147446_b` loads them.
    fn chunk_loaded(&mut self, key: ChunkKey) {
        if key.dimension != Dimension::Overworld {
            return;
        }
        let Some(chunk) = self.loader.chunk_mut(key) else {
            return;
        };
        if chunk.take_initial_save() {
            self.dirty.insert((key.x, key.z));
        }
        for tick in chunk.take_tile_ticks() {
            self.scheduled.schedule(
                (tick.x, tick.y, tick.z),
                tick.block,
                tick.t,
                tick.p,
                self.time,
            );
        }
    }

    /// Queues the chunk's write with the scheduled updates of its area.
    /// Returns whether the file's `TileTicks` would change.
    fn refresh_tile_ticks(&mut self, (x, z): (i32, i32)) -> bool {
        let list = self.scheduled.for_chunk(x, z, self.time);
        self.loader
            .chunk_mut(overworld(x, z))
            .is_some_and(|chunk| chunk.set_tile_ticks(list))
    }

    /// S→C Time Update with the world's clock.
    fn time_frame(&self) -> Vec<u8> {
        self.clock.frame()
    }

    /// `World.notifyBlocksOfNeighborChange`: the six neighbours of a
    /// changed block hear of it in vanilla's order; each loaded one reacts
    /// (D14 gives blocks their reactions).
    fn notify_neighbors(&mut self, x: i32, y: i32, z: i32) {
        for (nx, ny, nz) in ticks::neighbors(x, y, z) {
            let world = Loaded(&mut self.loader);
            if !(0..256).contains(&ny) || world.chunk(nx >> 4, nz >> 4).is_none() {
                continue;
            }
            // onNeighborBlockChange of light::block(&world, nx, ny, nz) (D14).
        }
    }

    /// Records this tick's time, the queues and the finished reads.
    fn measure(&mut self, started: Instant) {
        let Some(metrics) = &mut self.metrics else {
            return;
        };
        let stats = self.loader.take_stats();
        metrics.read_us.extend(stats.read_us);
        metrics.wait_us.extend(stats.wait_us);
        metrics.delayed += stats.delayed;
        metrics.load_queue.push(self.loader.outstanding() as u64);
        let sending: usize = self
            .players
            .values()
            .map(|player| player.client.pending())
            .sum();
        metrics.send_queue.push(sending as u64);
        metrics.tick_us.push_duration(started.elapsed());
    }

    /// Saves every player and every changed chunk, as vanilla's autosave
    /// and `save-all` do; with `wait`, until the chunks are on disk.
    /// Chunks whose last write failed are written again. With `wait`,
    /// returns whether everything is on disk; without, whether queuing
    /// went well (results come in later ticks).
    pub fn save(&mut self, wait: bool) -> bool {
        let mut ok = true;
        let sessions: Vec<SessionId> = self.players.keys().copied().collect();
        for session in sessions {
            ok &= self.save_player(session);
        }
        ok &= self.save_left_players();
        if let Err(error) = self.loader.retry_failed() {
            println!("Saving chunks failed: {error}");
            ok = false;
        }
        // saveLevel comes first, then the chunks.
        if let Err(error) = save_level_time(&self.options.world_dir, self.time, self.day_time) {
            println!("Saving level.dat failed: {error}");
            ok = false;
        }
        let mut dirty: Vec<(i32, i32)> = self.dirty.drain().collect();
        dirty.sort_unstable();
        for (x, z) in dirty {
            self.refresh_tile_ticks((x, z));
            if let Err(error) = self.loader.save(overworld(x, z)) {
                println!("Saving chunk ({x}, {z}) failed: {error}");
                // Still changed: the next save tries again.
                self.dirty.insert((x, z));
                ok = false;
            }
        }
        if wait {
            match self.loader.flush() {
                Ok(failures) => {
                    for failure in &failures {
                        let ChunkKey { x, z, .. } = failure.key;
                        println!("Saving chunk ({x}, {z}) failed: {}", failure.error);
                    }
                    ok &= failures.is_empty();
                }
                Err(error) => {
                    println!("Saving chunks failed: {error}");
                    ok = false;
                }
            }
        }
        ok
    }

    /// Writes the player's file; `false` if that failed.
    fn save_player(&mut self, session: SessionId) -> bool {
        let Some(player) = self.players.get_mut(&session) else {
            return true;
        };
        let Some(mover) = &player.mover else {
            return true; // never placed: nothing new to keep
        };
        player.data.pos = Some((mover.x, mover.y, mover.z));
        player.data.rotation = (mover.yaw, mover.pitch);
        player.data.on_ground = mover.on_ground();
        player.data.fall_distance = mover.fall_distance();
        match write_player(
            &self.files,
            &player.uuid,
            &mut player.data,
            &mut player.file_unreadable,
        ) {
            Ok(()) => true,
            Err(error) => {
                println!("Saving player {} failed: {error}", player.name);
                false
            }
        }
    }

    /// Writes again the players who left unsaved; `false` if any still fails.
    fn save_left_players(&mut self) -> bool {
        let mut ok = true;
        let mut uuids: Vec<String> = self.unsaved_players.keys().cloned().collect();
        uuids.sort_unstable();
        for uuid in uuids {
            let Some(unsaved) = self.unsaved_players.get_mut(&uuid) else {
                continue;
            };
            match write_player(
                &self.files,
                &uuid,
                &mut unsaved.data,
                &mut unsaved.file_unreadable,
            ) {
                Ok(()) => {
                    self.unsaved_players.remove(&uuid);
                }
                Err(error) => {
                    println!("Saving player {} failed: {error}", unsaved.name);
                    ok = false;
                }
            }
        }
        ok
    }

    fn join(
        &mut self,
        session: SessionId,
        name: String,
        uuid: String,
        outbox: Outbox<Outgoing>,
        position: watch::Sender<Option<PlayerPosition>>,
        kick: Arc<watch::Sender<Option<String>>>,
    ) {
        // The same player still here (logged in again): it leaves first,
        // saved, so this session reads where it was.
        let older: Vec<SessionId> = self
            .players
            .iter()
            .filter(|(_, player)| player.uuid == uuid)
            .map(|(session, _)| *session)
            .collect();
        for older in older {
            self.leave(older);
        }
        // Data that left unsaved is newer than the file.
        let (data, file_unreadable) = match self.unsaved_players.remove(&uuid) {
            Some(unsaved) => (Some(unsaved.data), unsaved.file_unreadable),
            None => match self.files.load(&uuid) {
                Ok(data) => (data, false),
                Err(error) => {
                    // Vanilla starts such a player afresh, as new, and so
                    // does Ferrite; but the file is kept (see write_player).
                    println!(
                        "Failed to load player data for {name}: {error}; \
                         the file is kept and not overwritten until it can be read"
                    );
                    (None, true)
                }
            },
        };
        let saved = data
            .as_ref()
            .and_then(|data| data.pos.map(|pos| (pos, data.clone())));
        let mut player = Player {
            name,
            uuid,
            data: data.unwrap_or_default(),
            file_unreadable,
            outbox,
            position,
            kick,
            phase: Phase::Playing,
            mover: None,
            view: HashSet::new(),
            pending: Vec::new(),
            client: ClientChunks::default(),
            unloads: Vec::new(),
            managed: (0.0, 0.0),
            seen: HashSet::new(),
            stats: Stats::default(),
            first_view_logged: false,
            last_teleport_tick: 0,
            held_logged: None,
            sneaking: false,
            held_slot: 0,
            hotbar: Default::default(),
            dig: None,
            finishing: None,
            changed: Vec::new(),
        };
        // A known player comes back where the file says (D10).
        if let Some(((x, y, z), data)) = saved {
            let mut mover = Mover::new(x, y, z);
            mover.yaw = data.rotation.0;
            mover.pitch = data.rotation.1;
            mover.restore(data.on_ground, data.fall_distance);
            player.managed = (x, z);
            player.mover = Some(mover);
            self.players.insert(session, player);
            self.entered.push(session);
            self.send_position(session);
            self.recentre(session, true);
            return;
        }
        let (mut x, _, mut z) = self.level.spawn;
        // Vanilla 1.7.10: a random offset in the Overworld, except in Adventure.
        if self.level.game_type != 2 {
            let radius = fuzz_radius(self.options.spawn_protection);
            // level.dat may hold any spawn; stay in range instead of wrapping.
            x = x.saturating_add(self.random.offset(radius));
            z = z.saturating_add(self.random.offset(radius));
        }
        player.phase = Phase::Placing { x, z };
        self.players.insert(session, player);
        self.entered.push(session);
    }

    fn leave(&mut self, session: SessionId) {
        self.entered.retain(|other| *other != session);
        let saved = self.save_player(session);
        if let Some(player) = self.players.remove(&session) {
            if !saved {
                // Kept until a save writes it, or until the player is back.
                self.unsaved_players.insert(
                    player.uuid.clone(),
                    UnsavedPlayer {
                        name: player.name.clone(),
                        data: player.data.clone(),
                        file_unreadable: player.file_unreadable,
                    },
                );
            }
            for chunk in player.view {
                self.release(chunk);
            }
        }
    }

    /// One fewer view holds the chunk; with none left it leaves memory.
    fn release(&mut self, chunk: (i32, i32)) {
        if let Some(count) = self.viewers.get_mut(&chunk) {
            *count -= 1;
            if *count == 0 {
                self.viewers.remove(&chunk);
                // A changed chunk is written before it leaves memory; a
                // later read is queued after the write. Vanilla writes every
                // chunk it unloads; unchanged ones are the same on disk,
                // except for a first lighting.
                let ticks = self.refresh_tile_ticks(chunk);
                if (self.dirty.remove(&chunk) || ticks)
                    && let Err(error) = self.loader.save(overworld(chunk.0, chunk.1))
                {
                    // The I/O thread is gone; keep the chunk in memory.
                    println!("Saving chunk {chunk:?} failed: {error}");
                    self.dirty.insert(chunk);
                    return;
                }
                self.loader.unload(overworld(chunk.0, chunk.1));
            }
        }
    }

    fn advance(&mut self, session: SessionId) {
        let Some(player) = self.players.get_mut(&session) else {
            return;
        };
        match player.phase {
            Phase::Placing { x, z } => {
                let key = overworld(x.div_euclid(16), z.div_euclid(16));
                let y = match self.loader.state(key) {
                    Some(ChunkState::Ready(chunk)) => {
                        spawn_y(chunk, x.rem_euclid(16), z.rem_euclid(16))
                    }
                    // Missing: this world type is not generated yet (flat, large
                    // biomes, amplified), or the read failed. The stored
                    // spawn height is the fallback.
                    Some(ChunkState::Missing | ChunkState::Failed(_)) => self.level.spawn.1,
                    Some(ChunkState::Loading) => return,
                    None => {
                        let _ = self.loader.request(key);
                        return;
                    }
                };
                let mover = Mover::new(f64::from(x) + 0.5, f64::from(y), f64::from(z) + 0.5);
                player.managed = (mover.x, mover.z);
                player.mover = Some(mover);
                player.phase = Phase::Playing;
                self.send_position(session);
                self.recentre(session, true);
            }
            Phase::Playing => {
                self.resend_unconfirmed(session);
                self.finish_dig(session);
                self.flush_unloads(session);
                self.flush_changes(session);
                self.stream(session);
            }
        }
    }

    /// Sends the mover's position as a teleport.
    fn send_position(&mut self, session: SessionId) {
        let tick = self.tick;
        let Some(player) = self.players.get_mut(&session) else {
            return;
        };
        let Some(mover) = &player.mover else {
            return;
        };
        player.position.send_replace(Some(PlayerPosition {
            x: mover.x,
            y: mover.y,
            z: mover.z,
            yaw: mover.yaw,
            pitch: mover.pitch,
            on_ground: false,
        }));
        player.last_teleport_tick = tick;
    }

    fn resend_unconfirmed(&mut self, session: SessionId) {
        let Some(player) = self.players.get(&session) else {
            return;
        };
        let waiting = player
            .mover
            .as_ref()
            .is_some_and(Mover::awaiting_confirmation);
        if waiting && self.tick - player.last_teleport_tick >= RESEND_TICKS {
            self.send_position(session);
        }
    }

    fn movement(&mut self, session: SessionId, movement: PlayerMovement) {
        let rules = Rules {
            creative: self.options.creative,
            allow_flight: self.options.allow_flight,
        };
        let Some(player) = self.players.get_mut(&session) else {
            return;
        };
        let Some(mover) = player.mover.as_mut() else {
            return; // not placed yet: nothing to confirm
        };
        let view = PlayerView {
            loader: &self.loader,
            client: &player.client,
        };
        let packet = MovePacket {
            position: movement.position,
            look: movement.look,
            on_ground: movement.on_ground,
        };
        match mover.process(&packet, &view, rules) {
            Outcome::Ignored => return,
            Outcome::Accepted { fall } => {
                if let Some(fall) = fall.filter(|fall| fall.distance >= LOGGED_FALL) {
                    println!(
                        "{} fell {:.3} blocks: {} damage (health is not simulated yet)",
                        player.name, fall.distance, fall.damage
                    );
                }
            }
            Outcome::Corrected(why) => {
                match why {
                    Correction::MovedWrongly => println!("{} moved wrongly!", player.name),
                    Correction::MovedTooQuickly => println!("{} moved too quickly!", player.name),
                    Correction::IntoBlock => {}
                    Correction::ChunkNotReady { x, z } => {
                        // While held, the client confirms and tries again
                        // every second: log a chunk once per 5 s.
                        let repeat = player.held_logged.is_some_and(|(chunk, tick)| {
                            chunk == (x, z) && self.tick - tick < HELD_LOG_TICKS
                        });
                        if !repeat {
                            player.held_logged = Some(((x, z), self.tick));
                            println!(
                                "{} held at ({:?}, {:?}, {:?}): chunk ({x}, {z}) is not ready",
                                player.name, mover.x, mover.y, mover.z
                            );
                        }
                    }
                }
                self.send_position(session);
            }
            Outcome::Kick(reason) => {
                println!("{} was kicked: {reason}", player.name);
                player.kick.send_replace(Some(reason.to_owned()));
                return;
            }
        }
        self.recentre(session, false);
    }

    /// Moves the view square with the player, as vanilla's `PlayerManager`:
    /// after 8 blocks into another chunk ([`moves_view`]), new chunks are queued nearest first and chunks that
    /// left the view are unloaded on the client and released.
    fn recentre(&mut self, session: SessionId, force: bool) {
        let radius = self.options.view_distance;
        let Some(player) = self.players.get_mut(&session) else {
            return;
        };
        let Some(mover) = &player.mover else {
            return;
        };
        let (x, z) = (mover.x, mover.z);
        if !force && !moves_view(player.managed, (x, z)) {
            return;
        }
        player.managed = (x, z);
        let (cx, cz) = (vanilla_chunk(x), vanilla_chunk(z));
        let square = view_square(cx, cz, radius);
        let wanted: HashSet<(i32, i32)> = square.iter().copied().collect();

        let released: Vec<(i32, i32)> = player.view.difference(&wanted).copied().collect();
        for &chunk in &released {
            player.view.remove(&chunk);
            player.pending.retain(|&pending| pending != chunk);
            if player.client.leave(chunk) {
                let biomes = match self.loader.state(overworld(chunk.0, chunk.1)) {
                    Some(ChunkState::Ready(column)) => column.biomes(),
                    _ => [255; 256],
                };
                let unload = UnloadColumn {
                    x: chunk.0,
                    z: chunk.1,
                    biomes: Box::new(biomes),
                };
                player.unloads.push(unload);
            }
        }
        let mut added = Vec::new();
        for chunk in square {
            if player.view.insert(chunk) {
                // A column re-entering before its unload went out stays,
                // if the server still holds it. One dropped from memory
                // meanwhile (it left every view) is unloaded and sent
                // again: the reload is read like any other column.
                let in_memory = self.loader.state(overworld(chunk.0, chunk.1)).is_some();
                if in_memory && player.client.come_back(chunk) {
                    player.unloads.retain(|u| (u.x, u.z) != chunk);
                } else {
                    player.pending.push(chunk);
                }
                added.push(chunk);
            }
        }
        player
            .pending
            .sort_by_key(|&(px, pz)| (px - cx).pow(2) + (pz - cz).pow(2));
        for chunk in added {
            *self.viewers.entry(chunk).or_insert(0) += 1;
        }
        for chunk in released {
            self.release(chunk);
        }
    }

    fn flush_unloads(&mut self, session: SessionId) {
        let Some(player) = self.players.get_mut(&session) else {
            return;
        };
        if player.unloads.is_empty() {
            return;
        }
        let columns = std::mem::take(&mut player.unloads);
        let coords: Vec<(i32, i32)> = columns.iter().map(|u| (u.x, u.z)).collect();
        match player.outbox.try_send(Outgoing::Unload(columns)) {
            Ok(()) => player.client.unloaded(coords),
            Err(TrySendError::Full(Outgoing::Unload(columns))) => player.unloads = columns,
            Err(_) => {}
        }
    }

    /// Requests what the player still needs and sends up to one bulk of
    /// finished columns, keeping nearest-first order among them.
    fn stream(&mut self, session: SessionId) {
        let Some(player) = self.players.get_mut(&session) else {
            return;
        };
        let pending = &mut player.pending;
        let mut batch = Vec::new();
        let mut queue_full = false;
        let mut index = 0;
        while index < pending.len() {
            let (cx, cz) = pending[index];
            // A column sent again after leaving the view waits until its
            // unload is queued: otherwise the copy could overtake the unload
            // and the late unload would remove it from the client.
            if player.unloads.iter().any(|u| (u.x, u.z) == (cx, cz)) {
                index += 1;
                continue;
            }
            let key = overworld(cx, cz);
            if self.loader.state(key).is_none() {
                let first = !player.seen.contains(&(cx, cz));
                if queue_full {
                    index += 1;
                    continue;
                }
                match self.loader.request(key) {
                    Ok(RequestStatus::Queued) => {
                        if first {
                            player.stats.from_disk += 1;
                        }
                    }
                    Ok(RequestStatus::AlreadyRequested) => {
                        if first {
                            player.stats.from_cache += 1;
                        }
                    }
                    Ok(RequestStatus::QueueFull) | Err(_) => {
                        queue_full = true;
                        index += 1;
                        continue;
                    }
                }
                player.seen.insert((cx, cz));
            } else if player.seen.insert((cx, cz)) {
                player.stats.from_cache += 1;
            }
            let finished = match self.loader.state(key) {
                Some(ChunkState::Ready(chunk)) if chunk.ready_for_client() => {
                    if batch.len() == MAX_BULK_COLUMNS {
                        index += 1;
                        continue;
                    }
                    batch.push(ChunkColumn {
                        x: cx,
                        z: cz,
                        chunk: chunk.clone(),
                    });
                    true
                }
                Some(ChunkState::Ready(_)) => {
                    player.stats.not_ready += 1;
                    true
                }
                Some(ChunkState::Missing) => {
                    player.stats.missing += 1;
                    true
                }
                Some(ChunkState::Failed(error)) => {
                    eprintln!("ferrite-server: chunk ({cx}, {cz}): {error}");
                    player.stats.failed += 1;
                    true
                }
                Some(ChunkState::Loading) | None => false,
            };
            if finished {
                pending.remove(index);
            } else {
                index += 1;
            }
        }

        if !batch.is_empty() {
            let count = batch.len();
            let coords: Vec<(i32, i32)> = batch.iter().map(|c| (c.x, c.z)).collect();
            // The batch number is taken only when the send succeeds.
            let number = player.client.next_batch;
            let message = Outgoing::Chunks {
                batch: number,
                columns: batch,
            };
            match player.outbox.try_send(message) {
                Ok(()) => {
                    player.stats.sent += count;
                    let queued = player.client.queue(&coords);
                    debug_assert_eq!(queued, number);
                }
                Err(TrySendError::Full(_)) => {
                    // The connection is behind: keep the columns for next tick.
                    for (offset, chunk) in coords.into_iter().enumerate() {
                        pending.insert(offset, chunk);
                    }
                    return;
                }
                Err(TrySendError::Closed(_)) => {
                    self.leave(session);
                    return;
                }
            }
        }

        if pending.is_empty() && !player.first_view_logged {
            player.first_view_logged = true;
            let stats = player.stats;
            println!(
                "Sent {} chunks to {}: {} from cache, {} from disk; skipped {} not populated, {} missing, {} failed",
                stats.sent,
                player.name,
                stats.from_cache,
                stats.from_disk,
                stats.not_ready,
                stats.missing,
                stats.failed
            );
        }
    }

    fn act(&mut self, session: SessionId, action: Action) {
        // Vanilla 1.7.10: an adventure player's hand breaks nothing
        // (`isCurrentToolAdventureModeExempt`) and may not edit
        // (`allowEdit`); the client is told the blocks back.
        if self.options.adventure {
            match &action {
                Action::Dig(Digging {
                    status: 0..=2,
                    x,
                    y,
                    z,
                    ..
                }) => {
                    return self.tell(session, *x, *y, *z);
                }
                &Action::Place(Placement {
                    x, y, z, direction, ..
                }) => {
                    if direction != 255 && interact::in_world(x, z) {
                        self.tell(session, x, y, z);
                        if let Some((ax, ay, az)) = interact::offset(x, y, z, direction) {
                            self.tell(session, ax, ay, az);
                        }
                    }
                    return;
                }
                _ => {}
            }
        }
        match action {
            Action::Dig(digging) => self.dig(session, digging),
            Action::Place(placement) => self.place(session, placement),
            Action::HeldItem(slot) => {
                let Some(player) = self.players.get_mut(&session) else {
                    return;
                };
                match usize::try_from(slot).ok().filter(|&slot| slot < HOTBAR) {
                    Some(slot) => player.held_slot = slot,
                    None => println!("{} tried to set an invalid carried item", player.name),
                }
            }
            Action::Entity(code) => {
                if let Some(player) = self.players.get_mut(&session) {
                    match code {
                        1 => player.sneaking = true,
                        2 => player.sneaking = false,
                        _ => {}
                    }
                }
            }
            Action::Creative { slot, stack } => {
                // Vanilla: only in creative, window slots 1..=44, a stack of
                // 1..=64 with a damage of at least 0. Only the hotbar is
                // kept: it is what placing uses.
                if !self.options.creative {
                    return;
                }
                let valid = stack
                    .as_ref()
                    .is_none_or(|stack| stack.damage >= 0 && (1..=64).contains(&stack.count));
                if !(1..36 + HOTBAR as i16).contains(&slot) || !valid {
                    return;
                }
                if let Some(player) = self.players.get_mut(&session)
                    && slot >= 36
                {
                    player.hotbar[(slot - 36) as usize] = stack;
                }
            }
        }
    }

    /// The player, placed and with the column of `(x, z)` on its client.
    fn actor(&self, session: SessionId, x: i32, z: i32) -> Option<(&Player, &Mover)> {
        let player = self.players.get(&session)?;
        let mover = player.mover.as_ref()?;
        player
            .client
            .has((x.div_euclid(16), z.div_euclid(16)))
            .then_some((player, mover))
    }

    /// C→S Player Digging, as vanilla's `processPlayerDigging` and
    /// `ItemInWorldManager`.
    fn dig(&mut self, session: SessionId, digging: Digging) {
        let Digging {
            status,
            x,
            y,
            z,
            face,
        } = digging;
        if !matches!(status, 0..=2) || !interact::in_world(x, z) {
            return; // drop item, release use: no items yet
        }
        let tick = self.tick;
        let creative = self.options.creative;
        let Some((_, mover)) = self.actor(session, x, z) else {
            return;
        };
        let (dx, dy, dz) = (
            mover.x - (f64::from(x) + 0.5),
            mover.y - (f64::from(y) + 0.5) + 1.5,
            mover.z - (f64::from(z) + 0.5),
        );
        if dx * dx + dy * dy + dz * dz > DIG_REACH_SQ {
            return;
        }
        let speed = self.dig_speed(session, x, y, z);
        let Some(player) = self.players.get_mut(&session) else {
            return;
        };
        match status {
            0 if creative => {
                if !self.extinguish(session, x, y, z, face) {
                    self.harvest(session, x, y, z);
                    // Vanilla answers a creative break at once.
                    self.tell(session, x, y, z);
                }
            }
            0 => {
                self.extinguish(session, x, y, z, face);
                let solid = self.block_at(x, y, z).is_some_and(|(id, _)| id != 0);
                if solid && speed >= 1.0 {
                    self.harvest(session, x, y, z);
                } else if let Some(player) = self.players.get_mut(&session) {
                    player.dig = Some(Dig {
                        at: (x, y, z),
                        tick,
                    });
                }
            }
            2 => {
                if let Some(dig) = player.dig.filter(|dig| dig.at == (x, y, z)) {
                    let solid = self.block_at(x, y, z).is_some_and(|(id, _)| id != 0);
                    if solid {
                        let done = speed * (tick - dig.tick + 1) as f32;
                        if done >= EARLY_FINISH {
                            self.harvest(session, x, y, z);
                        } else if let Some(player) = self.players.get_mut(&session)
                            && player.finishing.is_none()
                        {
                            player.finishing = Some(dig);
                        }
                    }
                }
                if self.block_at(x, y, z).is_some_and(|(id, _)| id != 0) {
                    self.tell(session, x, y, z);
                }
            }
            _ => {
                if self.block_at(x, y, z).is_some_and(|(id, _)| id != 0) {
                    self.tell(session, x, y, z);
                }
            }
        }
    }

    /// Vanilla's `updateBlockRemoving`: a dig finished early breaks the
    /// block once the full time has passed.
    fn finish_dig(&mut self, session: SessionId) {
        let Some(dig) = self
            .players
            .get(&session)
            .and_then(|player| player.finishing)
        else {
            return;
        };
        let (x, y, z) = dig.at;
        let solid = self.block_at(x, y, z).is_some_and(|(id, _)| id != 0);
        let done = self.dig_speed(session, x, y, z) * (self.tick - dig.tick + 1) as f32;
        if !solid || done >= 1.0 {
            if let Some(player) = self.players.get_mut(&session) {
                player.finishing = None;
            }
            if solid {
                self.harvest(session, x, y, z);
            }
        }
    }

    /// Share of the block broken per tick by this player's empty hand.
    fn dig_speed(&self, session: SessionId, x: i32, y: i32, z: i32) -> f32 {
        let Some(mover) = self.players.get(&session).and_then(|p| p.mover.as_ref()) else {
            return 0.0;
        };
        let Some(info) = self.block_at(x, y, z).and_then(|(id, _)| blocks::info(id)) else {
            return 0.0; // unknown (mod) blocks are not broken by hand
        };
        let eyes = (mover.y + 1.62).floor() as i32;
        let eyes_in_water = matches!(
            self.block_at(mover.x.floor() as i32, eyes, mover.z.floor() as i32),
            Some((8 | 9, _))
        );
        interact::hand_dig_speed(info, mover.on_ground(), eyes_in_water)
    }

    /// Vanilla's `extinguishFire`: fire on the clicked face goes out.
    fn extinguish(&mut self, session: SessionId, x: i32, y: i32, z: i32, face: u8) -> bool {
        let Some((fx, fy, fz)) = interact::offset(x, y, z, face) else {
            return false;
        };
        if self.block_at(fx, fy, fz).map(|(id, _)| id) != Some(51) {
            return false;
        }
        self.effect_to_others(session, 1004, fx, fy, fz, 0);
        self.set_block(fx, fy, fz, 0, 0);
        true
    }

    /// The player breaks a block (`tryHarvestBlock`). Nothing drops: there
    /// are no item entities yet.
    fn harvest(&mut self, session: SessionId, x: i32, y: i32, z: i32) {
        let Some((id, meta)) = self.block_at(x, y, z) else {
            return;
        };
        if id != 0 {
            let data = i32::from(id) | i32::from(meta) << 12;
            self.effect_to_others(session, EFFECT_BLOCK_BREAK, x, y, z, data);
            self.set_block(x, y, z, 0, 0);
        }
    }

    /// C→S Player Block Placement, as vanilla's `processPlayerBlockPlacement`.
    fn place(&mut self, session: SessionId, placement: Placement) {
        let Placement {
            x, y, z, direction, ..
        } = placement;
        if direction == 255 {
            return; // using the item in the air: no usable items yet
        }
        if !interact::in_world(x, z) {
            return; // no block there; nothing to tell back either
        }
        let Some(player) = self.players.get(&session) else {
            return;
        };
        let Some(mover) = &player.mover else {
            return;
        };
        // Vanilla refuses building above the limit with a chat message.
        let too_high = y >= 255 && (direction == 1 || y >= 256);
        let (dx, dy, dz) = (
            mover.x - (f64::from(x) + 0.5),
            mover.y - (f64::from(y) + 0.5),
            mover.z - (f64::from(z) + 0.5),
        );
        let in_reach = dx * dx + dy * dy + dz * dz < PLACE_REACH_SQ;
        if !too_high && in_reach && !mover.awaiting_confirmation() {
            self.use_on_block(session, x, y, z, direction);
        }
        // The client predicted the result: both blocks go back to it.
        self.tell(session, x, y, z);
        if let Some((ax, ay, az)) = interact::offset(x, y, z, direction) {
            self.tell(session, ax, ay, az);
        }
    }

    /// `activateBlockOrUseItem` with `ItemBlock.onItemUse`.
    fn use_on_block(&mut self, session: SessionId, x: i32, y: i32, z: i32, mut face: u8) {
        let Some((clicked, clicked_meta)) = self.block_at(x, y, z) else {
            return;
        };
        let Some((player, _)) = self.actor(session, x, z) else {
            return;
        };
        let held = player.hotbar[player.held_slot].clone();
        if (!player.sneaking || held.is_none()) && interact::activates(clicked, clicked_meta) {
            return; // vanilla opens or toggles it; there are no windows yet
        }
        let Some(held) = held else {
            return;
        };
        let (tx, ty, tz) = if interact::places_into(clicked, clicked_meta) {
            if clicked == 78 {
                face = 1;
            }
            (x, y, z)
        } else {
            let Some(target) = interact::offset(x, y, z, face) else {
                return;
            };
            target
        };
        let Some((id, meta)) = interact::placed_block(held.id, held.damage, face) else {
            return; // items the server cannot place yet
        };
        if held.count == 0 || !(0..256).contains(&ty) {
            return;
        }
        if ty == 255 && blocks::info(id).is_some_and(|info| info.solid) {
            return;
        }
        if self.actor(session, tx, tz).is_none() {
            return;
        }
        let Some((target, _)) = self.block_at(tx, ty, tz) else {
            return;
        };
        if !interact::replaceable(target) {
            return;
        }
        // Another player in the way (the placer is not checked).
        let blocked = self.players.iter().any(|(other, player)| {
            *other != session
                && player.mover.as_ref().is_some_and(|mover| {
                    let (x0, z0) = (mover.x - 0.3, mover.z - 0.3);
                    x0 < f64::from(tx + 1)
                        && x0 + 0.6 > f64::from(tx)
                        && mover.y < f64::from(ty + 1)
                        && mover.y + 1.8 > f64::from(ty)
                        && z0 < f64::from(tz + 1)
                        && z0 + 0.6 > f64::from(tz)
                })
        });
        if !blocked {
            self.set_block(tx, ty, tz, id, meta);
        }
    }

    /// Block ID and metadata where the chunk is loaded.
    fn block_at(&self, x: i32, y: i32, z: i32) -> Option<(u16, u8)> {
        if !(0..256).contains(&y) {
            return None;
        }
        match self
            .loader
            .state(overworld(x.div_euclid(16), z.div_euclid(16)))
        {
            Some(ChunkState::Ready(chunk)) => chunk
                .block(x.rem_euclid(16), y, z.rem_euclid(16))
                .map(|block| (block.id, block.meta)),
            _ => None,
        }
    }

    /// Changes a loaded block as vanilla's `World.setBlock`: the block, the
    /// height map and light ([`Light::set_block`]), the chunk marked for
    /// saving and the change queued to every client that has the column.
    fn set_block(&mut self, x: i32, y: i32, z: i32, id: u16, meta: u8) -> bool {
        let (cx, cz) = (x.div_euclid(16), z.div_euclid(16));
        let changed = self
            .light
            .set_block(&mut Loaded(&mut self.loader), (x, y, z), id, meta);
        self.dirty.extend(self.light.modified.drain(..));
        if !changed {
            return false;
        }
        for player in self.players.values_mut() {
            if player.client.may_have((cx, cz)) && !player.changed.contains(&(x, y, z)) {
                player.changed.push((x, y, z));
            }
        }
        self.notify_neighbors(x, y, z);
        true
    }

    /// Sends this player the block as the server has it.
    fn tell(&mut self, session: SessionId, x: i32, y: i32, z: i32) {
        if let Some(player) = self.players.get_mut(&session)
            && (0..256).contains(&y)
            && !player.changed.contains(&(x, y, z))
        {
            player.changed.push((x, y, z));
        }
    }

    /// Vanilla's `playAuxSFXAtEntity`: an effect for the other players
    /// within 64 blocks. A full queue skips it (sound and particles only).
    fn effect_to_others(&self, session: SessionId, effect: i32, x: i32, y: i32, z: i32, data: i32) {
        let column = (x.div_euclid(16), z.div_euclid(16));
        let frame = packets::encode_effect(effect, x, y, z, data);
        for (other, player) in &self.players {
            let Some(mover) = &player.mover else {
                continue;
            };
            let (dx, dy, dz) = (
                f64::from(x) - mover.x,
                f64::from(y) - mover.y,
                f64::from(z) - mover.z,
            );
            if *other != session
                && player.client.may_have(column)
                && dx * dx + dy * dy + dz * dz < 64.0 * 64.0
            {
                let _ = player.outbox.try_send(Outgoing::Frames(frame.clone()));
            }
        }
    }

    /// Sends the blocks queued for this client, as they are now: one Block
    /// Change for a single block of a column, else one Multi Block Change
    /// (vanilla's `PlayerInstance` at the end of a tick). A full queue
    /// keeps them for the next tick.
    fn flush_changes(&mut self, session: SessionId) {
        let Some(player) = self.players.get(&session) else {
            return;
        };
        if player.changed.is_empty() {
            return;
        }
        let mut columns: Vec<ColumnChanges> = Vec::new();
        for &(x, y, z) in &player.changed {
            let column = (x.div_euclid(16), z.div_euclid(16));
            if !player.client.may_have(column) {
                continue; // unloaded on the client meanwhile
            }
            match columns.iter_mut().find(|(c, _)| *c == column) {
                Some((_, blocks)) => blocks.push((x, y, z)),
                None => columns.push((column, vec![(x, y, z)])),
            }
        }
        let mut frames = Vec::new();
        for ((cx, cz), positions) in columns {
            let records: Vec<BlockRecord> = positions
                .iter()
                .filter_map(|&(x, y, z)| {
                    let (id, meta) = self.block_at(x, y, z)?;
                    Some(BlockRecord {
                        x: x.rem_euclid(16) as u8,
                        y: y as u8,
                        z: z.rem_euclid(16) as u8,
                        id,
                        meta,
                    })
                })
                .collect();
            match records.as_slice() {
                [] => {}
                [one] => frames.extend(packets::encode_block_change(
                    cx * 16 + i32::from(one.x),
                    i32::from(one.y),
                    cz * 16 + i32::from(one.z),
                    one.id,
                    one.meta,
                )),
                many => frames.extend(packets::encode_multi_block_change(cx, cz, many)),
            }
        }
        let player = self.players.get_mut(&session).expect("checked above");
        if frames.is_empty() {
            player.changed.clear();
            return;
        }
        match player.outbox.try_send(Outgoing::Frames(frames)) {
            Ok(()) => player.changed.clear(),
            Err(TrySendError::Full(_)) => {}
            Err(TrySendError::Closed(_)) => player.changed.clear(),
        }
    }

    /// Console commands besides `stop`. `tp <player> <x> <y> <z>` follows
    /// vanilla: `~` is relative, a number without a decimal point is the
    /// block centre (+0.5, on every axis).
    fn console(&mut self, line: &str) {
        let words: Vec<&str> = line.split_whitespace().collect();
        match words.as_slice() {
            [] => {}
            ["tp", name, x, y, z] => {
                let found = self
                    .players
                    .iter()
                    .find(|(_, player)| player.name == *name && player.mover.is_some())
                    .map(|(session, _)| *session);
                let Some(session) = found else {
                    println!("That player cannot be found");
                    return;
                };
                let player = self.players.get_mut(&session).expect("found above");
                let mover = player.mover.as_mut().expect("placed");
                let (Some(x), Some(y), Some(z)) = (
                    coordinate(mover.x, x),
                    coordinate(mover.y, y),
                    coordinate(mover.z, z),
                ) else {
                    println!("Usage: /tp [target player] <x> <y> <z>");
                    return;
                };
                mover.teleport(x, y, z);
                println!("Teleported {name} to {x:?},{y:?},{z:?}");
                self.send_position(session);
                self.recentre(session, false);
            }
            ["tp", ..] => println!("Usage: /tp [target player] <x> <y> <z>"),
            ["setblock", x, y, z, block, rest @ ..] if rest.len() <= 1 => {
                // Vanilla: `setblock <x> <y> <z> <block> [data]`, the block
                // by name (or ID), absolute or `~` from the world origin.
                let parse = |text: &str| coordinate(0.0, text).map(|v| v.floor() as i32);
                let id = blocks::id_by_name(block).or_else(|| block.parse().ok());
                let meta = rest
                    .first()
                    .map_or(Some(0), |m| m.parse::<u8>().ok().filter(|m| *m < 16));
                let (Some(x), Some(y), Some(z), Some(id), Some(meta)) =
                    (parse(x), parse(y), parse(z), id, meta)
                else {
                    println!("Usage: /setblock <x> <y> <z> <TileName> [dataValue]");
                    return;
                };
                if self.block_at(x, y, z).is_none() {
                    println!("Cannot place block outside of the world");
                } else if self.set_block(x, y, z, id, meta) {
                    println!("Block placed");
                } else {
                    println!("The block couldn't be placed");
                }
            }
            ["save-all"] => {
                println!("Saving...");
                if self.save(true) {
                    println!("Saved the world");
                } else {
                    println!("Saving failed: the changes are kept and saved again later");
                }
            }
            _ => println!("Unknown command. Try /help for a list of commands"),
        }
    }
}

/// A vanilla command coordinate: `~` relative to `base`, integers centred.
fn coordinate(base: f64, text: &str) -> Option<f64> {
    let (relative, number) = match text.strip_prefix('~') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let mut value = if relative { base } else { 0.0 };
    if !number.is_empty() {
        value += number.parse::<f64>().ok().filter(|v| v.is_finite())?;
        if !relative && !number.contains('.') {
            value += 0.5;
        }
    }
    (value.abs() <= 3.0e7).then_some(value)
}

fn overworld(x: i32, z: i32) -> ChunkKey {
    ChunkKey {
        dimension: Dimension::Overworld,
        x,
        z,
    }
}

/// The chunk of a player coordinate as vanilla's `PlayerManager` takes it:
/// `(int) pos >> 4`, which truncates toward zero, so from -1 to 0 (and from
/// -16k - 1 to -16k) it is one chunk east or south of `floor`.
fn vanilla_chunk(position: f64) -> i32 {
    (position as i32) >> 4
}

/// Vanilla's `updatePlayerPertinentChunks`: the view moves once the player
/// is 8 blocks from where it last moved *and* in another chunk. Only then
/// is that position kept: 8 blocks within one chunk change nothing, so the
/// next chunk border moves the view at once (D11).
fn moves_view(managed: (f64, f64), now: (f64, f64)) -> bool {
    let (dx, dz) = (now.0 - managed.0, now.1 - managed.1);
    dx * dx + dz * dz >= RECENTRE_DISTANCE_SQ
        && (vanilla_chunk(now.0), vanilla_chunk(now.1))
            != (vanilla_chunk(managed.0), vanilla_chunk(managed.1))
}

/// The (2r+1)² chunks around the player's chunk, nearest first; ties keep
/// row order so the result is deterministic.
fn view_square(cx: i32, cz: i32, radius: i32) -> Vec<(i32, i32)> {
    let mut chunks: Vec<(i32, i32)> = (cx - radius..=cx + radius)
        .flat_map(|x| (cz - radius..=cz + radius).map(move |z| (x, z)))
        .collect();
    chunks.sort_by_key(|&(x, z)| (x - cx).pow(2) + (z - cz).pow(2));
    chunks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn view_moves_at_the_chunk_border_after_eight_blocks() {
        // Walking east from 462.5 (chunk 28): at 470.5 the player is 8
        // blocks away and in chunk 29, so the view moves and 470.5 is kept.
        assert!(!moves_view((462.5, 0.5), (470.4, 0.5)));
        assert!(moves_view((462.5, 0.5), (470.5, 0.5)));
        // 8 blocks on, still in chunk 29: nothing, and 470.5 stays.
        assert!(!moves_view((470.5, 0.5), (479.9, 0.5)));
        // The next border moves it at once.
        assert!(moves_view((470.5, 0.5), (480.0, 0.5)));
        // Vanilla truncates: -0.5 is chunk 0, -16.5 is chunk -1.
        assert_eq!(vanilla_chunk(-0.5), 0);
        assert_eq!(vanilla_chunk(-16.5), -1);
        assert_eq!(vanilla_chunk(-17.0), -2);
        assert_eq!(vanilla_chunk(-540.5), -34);
        assert!(
            !moves_view((0.5, 8.0), (0.5, -0.5)),
            "both in chunk 0 for vanilla"
        );
    }

    #[test]
    fn view_square_is_nearest_first() {
        let square = view_square(2, -3, 1);
        assert_eq!(square.len(), 9);
        assert_eq!(square[0], (2, -3));
        assert!(
            square[1..5]
                .iter()
                .all(|&(x, z)| (x - 2).abs() + (z + 3).abs() == 1)
        );
        assert_eq!(view_square(0, 0, 10).len(), 441);
    }

    #[test]
    fn columns_count_only_once_written() {
        let mut client = ClientChunks::default();
        let first = client.queue(&[(0, 0), (1, 0)]);
        // Queued but still in the connection's queue: not available.
        assert!(client.is_queued((0, 0)) && !client.has((0, 0)));
        client.written(first, &[(0, 0), (1, 0)]);
        assert!(client.has((0, 0)) && client.has((1, 0)));

        // (1, 0) leaves the view, comes back before its unload is queued.
        assert!(client.leave((1, 0)));
        assert!(!client.has((1, 0)));
        assert!(client.come_back((1, 0)));
        assert!(client.has((1, 0)));

        // (0, 0) is unloaded and queued again; the old batch's report must
        // not mark the new copy as written.
        assert!(client.leave((0, 0)));
        client.unloaded([(0, 0)]);
        assert!(!client.come_back((0, 0)));
        let second = client.queue(&[(0, 0)]);
        client.written(first, &[(0, 0)]);
        assert!(!client.has((0, 0)));
        client.written(second, &[(0, 0)]);
        assert!(client.has((0, 0)));
        assert!(!client.leave((5, 5)));
    }

    #[test]
    fn write_report_while_out_of_view_is_kept() {
        // Review case: queued, out of view, written, back in view.
        let mut client = ClientChunks::default();
        let batch = client.queue(&[(2, 0)]);
        assert!(client.leave((2, 0)));
        client.written(batch, &[(2, 0)]);
        assert!(client.come_back((2, 0)));
        assert!(client.has((2, 0)));
        // Not written when it came back: the report afterwards counts.
        let batch = client.queue(&[(3, 0)]);
        assert!(client.leave((3, 0)));
        assert!(client.come_back((3, 0)));
        assert!(!client.has((3, 0)));
        client.written(batch, &[(3, 0)]);
        assert!(client.has((3, 0)));
    }

    /// A flat Anvil world, chunks -2..=2, for tests that need a real loader.
    fn write_flat_world(dir: &std::path::Path, initial_light: bool) {
        use fastnbt::{ByteArray, Value};
        use flate2::Compression;
        use flate2::write::ZlibEncoder;
        use std::io::Write;
        std::fs::create_dir_all(dir.join("region")).unwrap();
        let mut file = vec![0u8; 8192];
        for x in -2..=2 {
            for z in -2..=2 {
                let mut blocks = vec![0i8; 4096];
                blocks[..1024].fill(1);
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
                        Value::ByteArray(ByteArray::new(vec![-1; 2048])),
                    ),
                ]));
                let nbt = fastnbt::to_bytes(&HashMap::from([(
                    "Level",
                    Value::Compound(HashMap::from([
                        ("xPos".into(), Value::Int(x)),
                        ("zPos".into(), Value::Int(z)),
                        ("TerrainPopulated".into(), Value::Byte(1)),
                        (
                            "LightPopulated".into(),
                            Value::Byte(i8::from(initial_light)),
                        ),
                        ("Sections".into(), Value::List(vec![section])),
                    ])),
                )]))
                .unwrap();
                let mut zlib = ZlibEncoder::new(Vec::new(), Compression::default());
                zlib.write_all(&nbt).unwrap();
                let body = zlib.finish().unwrap();
                let start = file.len() / 4096;
                file.extend(((body.len() + 1) as u32).to_be_bytes());
                file.push(2);
                file.extend(&body);
                file.resize(file.len().div_ceil(4096) * 4096, 0);
                let sectors = file.len() / 4096 - start;
                let slot = (x.rem_euclid(32) + z.rem_euclid(32) * 32) as usize * 4;
                file[slot..slot + 4]
                    .copy_from_slice(&((start << 8 | sectors) as u32).to_be_bytes());
            }
        }
        // The chunks span four regions. Slots are local to a region and do
        // not collide here, so one file serves all four.
        for (rx, rz) in [(-1, -1), (-1, 0), (0, -1), (0, 0)] {
            std::fs::write(dir.join("region").join(format!("r.{rx}.{rz}.mca")), &file).unwrap();
        }
    }

    #[test]
    fn resend_waits_for_the_unload_of_the_column() {
        use crate::players::Players;
        use ferrite_server::world::WorldReader;

        let dir = std::env::temp_dir().join(format!("ferrite game test {}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        write_flat_world(&dir, true);
        let loader = ChunkLoader::new(WorldReader::open(&dir).unwrap(), 32, 1).unwrap();
        let level = LevelInfo {
            spawn: (8, 4, 8),
            game_type: 2, // no random offset
            generator_name: "flat".into(),
            map_features: false,
            hardcore: false,
            time: 0,
            day_time: 0,
            daylight_cycle: true,
            seed: 0,
        };
        let options = GameOptions {
            view_distance: 1,
            spawn_protection: 0,
            creative: false,
            adventure: false,
            allow_flight: false,
            world_dir: dir.clone(),
            io_threads: 1,
            metrics: false,
        };
        let (requests, receiver) = std::sync::mpsc::channel();
        let mut game = Game::new(loader, level, options, receiver);
        let players = Players::new(1);
        let mut joined = players.join("Alex").unwrap();
        let session = joined.session;
        requests
            .send(WorldRequest::Join {
                session,
                name: "Alex".into(),
                uuid: joined.uuid.clone(),
                outbox: joined.sender.clone(),
                position: joined.position_sender.clone(),
                kick: Arc::clone(&joined.kick),
            })
            .unwrap();

        // The network side: take everything queued, report chunks written.
        let mut log = Vec::new();
        let drain = |joined: &mut crate::players::Joined, log: &mut Vec<String>| {
            while let Ok(message) = joined.outbox.try_recv() {
                match message {
                    Outgoing::Chunks { batch, columns } => {
                        let coords: Vec<_> = columns.iter().map(|c| (c.x, c.z)).collect();
                        log.extend(coords.iter().map(|c| format!("chunk {c:?}")));
                        requests
                            .send(WorldRequest::Written {
                                session,
                                batch,
                                columns: coords,
                            })
                            .unwrap();
                    }
                    Outgoing::Unload(columns) => {
                        log.extend(columns.iter().map(|u| format!("unload {:?}", (u.x, u.z))));
                    }
                    Outgoing::Frames(_) => {}
                }
            }
        };
        for _ in 0..200 {
            game.tick(32);
            drain(&mut joined, &mut log);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert!(log.contains(&"chunk (-1, 0)".to_owned()), "{log:?}");

        // Alex moves east: column x = -1 leaves the view and, viewed by no
        // one, leaves memory. The connection is behind (queue full), so its
        // unload stays with the world thread.
        let fill = |joined: &crate::players::Joined| {
            while joined.sender.try_send(Outgoing::Unload(Vec::new())).is_ok() {}
        };
        fill(&joined);
        let move_to = |game: &mut Game, x: f64| {
            let player = game.players.get_mut(&session).unwrap();
            player.mover.as_mut().unwrap().x = x;
            game.recentre(session, false);
        };
        move_to(&mut game, 24.5);
        game.flush_unloads(session);
        assert!(game.loader.state(overworld(-1, 0)).is_none());
        // Back before the unload went out: the column must be read and
        // sent again, but only after its unload.
        move_to(&mut game, 8.5);
        game.flush_unloads(session);
        // The network frees the queue between the unload attempt and
        // streaming: streaming alone must not send the column yet.
        log.clear();
        while joined.outbox.try_recv().is_ok() {}
        for _ in 0..200 {
            game.loader.publish_ready(32);
            game.stream(session);
            drain(&mut joined, &mut log);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert!(!log.contains(&"chunk (-1, 0)".to_owned()), "{log:?}");
        // Normal ticks: the unload goes first, then the new copy.
        for _ in 0..200 {
            game.tick(32);
            drain(&mut joined, &mut log);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let unload = log.iter().position(|l| l == "unload (-1, 0)");
        let resend = log.iter().position(|l| l == "chunk (-1, 0)");
        assert!(
            matches!((unload, resend), (Some(u), Some(r)) if u < r),
            "{log:?}"
        );
        assert!(game.players[&session].client.has((-1, 0)));
        assert!(
            game.metrics().is_none(),
            "nothing collected without --metrics"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn lighting_flag_is_saved_without_unloading() {
        use ferrite_server::world::WorldReader;

        let dir = std::env::temp_dir().join(format!("ferrite game light {}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // Chunks start with LightPopulated = 0: they need initial lighting.
        write_flat_world(&dir, false);
        let loader = ChunkLoader::new(WorldReader::open(&dir).unwrap(), 32, 1).unwrap();
        let level = LevelInfo {
            spawn: (8, 4, 8),
            game_type: 2,
            generator_name: "flat".into(),
            map_features: false,
            hardcore: false,
            time: 0,
            day_time: 0,
            daylight_cycle: true,
            seed: 0,
        };
        let options = GameOptions {
            view_distance: 1,
            spawn_protection: 0,
            creative: false,
            adventure: false,
            allow_flight: false,
            world_dir: dir.clone(),
            io_threads: 1,
            metrics: false,
        };
        let (_, receiver) = std::sync::mpsc::channel();
        let mut game = Game::new(loader, level, options, receiver);

        // Load the centre column and its 5x5 neighbourhood, as initial
        // lighting needs, then publish the finished reads.
        for x in -2..=2 {
            for z in -2..=2 {
                game.loader.request(overworld(x, z)).unwrap();
            }
        }
        for _ in 0..200 {
            game.loader.publish_ready(32);
            if (-2..=2).all(|x| {
                (-2..=2).all(|z| {
                    matches!(
                        game.loader.state(overworld(x, z)),
                        Some(ChunkState::Ready(_))
                    )
                })
            }) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }

        // Save before lighting: the centre chunk is written with
        // LightPopulated = 0.
        game.dirty.insert((0, 0));
        assert!(game.save(true));
        let reader = WorldReader::open(&dir).unwrap();
        let before = reader
            .read_chunk(Dimension::Overworld, 0, 0)
            .unwrap()
            .unwrap();
        assert!(before.needs_initial_light());

        // Light the centre chunk, then clear the light engine's `modified`
        // so only the `lit` flag change remains to be saved.
        game.light.populate(&mut Loaded(&mut game.loader), 0, 0);
        game.light.modified.clear();
        // A world tick drains `light.lit` into `dirty`.
        game.tick_world();
        assert!(game.dirty.contains(&(0, 0)));

        // Save again: the flag must reach the region file even though the
        // chunk was never unloaded.
        assert!(game.save(true));
        let after = reader
            .read_chunk(Dimension::Overworld, 0, 0)
            .unwrap()
            .unwrap();
        assert!(after.ready_for_client());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tp_coordinates_follow_vanilla() {
        assert_eq!(coordinate(10.0, "7"), Some(7.5));
        assert_eq!(coordinate(10.0, "4.0"), Some(4.0));
        assert_eq!(coordinate(10.0, "-550.5"), Some(-550.5));
        assert_eq!(coordinate(10.0, "~"), Some(10.0));
        assert_eq!(coordinate(10.0, "~-2"), Some(8.0));
        assert_eq!(coordinate(10.0, "x"), None);
        assert_eq!(coordinate(0.0, "40000000"), None);
    }
}
