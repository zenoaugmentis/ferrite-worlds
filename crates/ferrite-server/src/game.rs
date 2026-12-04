//! The world side of players, run on the tick thread.
//!
//! D08: place a joining player like vanilla 1.7.10 and send the chunks of
//! the view square around them, nearest first, at most one Map Chunk Bulk of
//! 5 columns per player per tick.
//!
//! D09: check every movement packet like vanilla (`world::movement`), keep
//! the view square centred on the player (recentred after 8 blocks, as
//! vanilla's `PlayerManager` does), unload columns that leave it on the
//! client, and drop a chunk from memory once no player's view holds it.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender};

use ferrite_protocol::play::{MAX_BULK_COLUMNS, PlayerMovement, PlayerPosition};
use ferrite_server::world::collision::BlockView;
use ferrite_server::world::loading::{ChunkKey, ChunkLoader, ChunkState, RequestStatus};
use ferrite_server::world::movement::{Correction, MovePacket, Mover, Outcome, Rules};
use ferrite_server::world::spawn::{SpawnRandom, fuzz_radius, spawn_y};
use ferrite_server::world::{Dimension, LevelInfo};
use tokio::sync::mpsc::Sender as Outbox;
use tokio::sync::mpsc::error::TrySendError;
use tokio::sync::watch;

use crate::players::{ChunkColumn, Outgoing, SessionId, UnloadColumn};

/// Requests from network tasks and the console to the world thread.
pub enum WorldRequest {
    Join {
        session: SessionId,
        name: String,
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
    /// A console line other than `stop`.
    Console(String),
}

/// Handle for network tasks.
pub type WorldSender = Sender<WorldRequest>;

pub struct GameOptions {
    pub view_distance: i32,
    pub spawn_protection: i32,
    pub creative: bool,
    pub allow_flight: bool,
}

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

struct Player {
    name: String,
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
}

pub struct Game {
    loader: ChunkLoader,
    level: LevelInfo,
    options: GameOptions,
    random: SpawnRandom,
    requests: Receiver<WorldRequest>,
    players: HashMap<SessionId, Player>,
    /// How many players' views hold each chunk.
    viewers: HashMap<(i32, i32), u32>,
    tick: u64,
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
            level,
            options,
            random: SpawnRandom::from_clock(),
            requests,
            players: HashMap::new(),
            viewers: HashMap::new(),
            tick: 0,
        }
    }

    /// One server tick.
    pub fn tick(&mut self, publish_budget: usize) {
        self.tick += 1;
        while let Ok(request) = self.requests.try_recv() {
            match request {
                WorldRequest::Join {
                    session,
                    name,
                    outbox,
                    position,
                    kick,
                } => self.join(session, name, outbox, position, kick),
                WorldRequest::Leave { session } => self.leave(session),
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
        self.loader.publish_ready(publish_budget);
        let sessions: Vec<SessionId> = self.players.keys().copied().collect();
        for session in sessions {
            self.advance(session);
        }
    }

    fn join(
        &mut self,
        session: SessionId,
        name: String,
        outbox: Outbox<Outgoing>,
        position: watch::Sender<Option<PlayerPosition>>,
        kick: Arc<watch::Sender<Option<String>>>,
    ) {
        let (mut x, _, mut z) = self.level.spawn;
        // Vanilla 1.7.10: a random offset in the Overworld, except in Adventure.
        if self.level.game_type != 2 {
            let radius = fuzz_radius(self.options.spawn_protection);
            // level.dat may hold any spawn; stay in range instead of wrapping.
            x = x.saturating_add(self.random.offset(radius));
            z = z.saturating_add(self.random.offset(radius));
        }
        self.players.insert(
            session,
            Player {
                name,
                outbox,
                position,
                kick,
                phase: Phase::Placing { x, z },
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
            },
        );
    }

    fn leave(&mut self, session: SessionId) {
        if let Some(player) = self.players.remove(&session) {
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
                    // Vanilla would generate the chunk; without a generator
                    // (D12) the stored spawn height is the best guess.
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
                self.flush_unloads(session);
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
    /// after 8 blocks, new chunks are queued nearest first and chunks that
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
        let (dx, dz) = (x - player.managed.0, z - player.managed.1);
        if !force && dx * dx + dz * dz < RECENTRE_DISTANCE_SQ {
            return;
        }
        player.managed = (x, z);
        let (cx, cz) = ((x.floor() as i32) >> 4, (z.floor() as i32) >> 4);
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
    fn write_flat_world(dir: &std::path::Path) {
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
                        ("LightPopulated".into(), Value::Byte(1)),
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
        write_flat_world(&dir);
        let loader = ChunkLoader::new(WorldReader::open(&dir).unwrap(), 32).unwrap();
        let level = LevelInfo {
            spawn: (8, 4, 8),
            game_type: 2, // no random offset
            generator_name: "flat".into(),
            hardcore: false,
        };
        let options = GameOptions {
            view_distance: 1,
            spawn_protection: 0,
            creative: false,
            allow_flight: false,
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
