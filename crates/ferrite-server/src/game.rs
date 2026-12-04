//! The world side of a player's arrival (D08), run on the tick thread:
//! place the player like vanilla 1.7.10, then send the chunks of the view
//! square around them, nearest first, at most one Map Chunk Bulk of 5
//! columns per player per tick. Movement is not handled yet (D09).

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, Sender};

use ferrite_protocol::play::{MAX_BULK_COLUMNS, PlayerPosition};
use ferrite_server::world::loading::{ChunkKey, ChunkLoader, ChunkState, RequestStatus};
use ferrite_server::world::spawn::{SpawnRandom, fuzz_radius, spawn_y};
use ferrite_server::world::{Dimension, LevelInfo};
use tokio::sync::mpsc::Sender as Outbox;
use tokio::sync::mpsc::error::TrySendError;

use crate::players::{ChunkColumn, Outgoing, SessionId};

/// Requests from network tasks to the world thread.
pub enum WorldRequest {
    Join {
        session: SessionId,
        name: String,
        outbox: Outbox<Outgoing>,
    },
    Leave {
        session: SessionId,
    },
}

/// Handle for network tasks.
pub type WorldSender = Sender<WorldRequest>;

pub struct GameOptions {
    pub view_distance: i32,
    pub spawn_protection: i32,
}

/// What happened to the chunks of one player's view square.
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
    /// Sending the view square; `pending` is ordered nearest first.
    Streaming {
        pending: Vec<(i32, i32)>,
    },
    Done,
}

struct Player {
    name: String,
    outbox: Outbox<Outgoing>,
    phase: Phase,
    /// Chunks this player found in the loader when it first needed them.
    seen: HashSet<(i32, i32)>,
    stats: Stats,
}

pub struct Game {
    loader: ChunkLoader,
    level: LevelInfo,
    options: GameOptions,
    random: SpawnRandom,
    requests: Receiver<WorldRequest>,
    players: HashMap<SessionId, Player>,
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
        }
    }

    /// One server tick.
    pub fn tick(&mut self, publish_budget: usize) {
        while let Ok(request) = self.requests.try_recv() {
            match request {
                WorldRequest::Join {
                    session,
                    name,
                    outbox,
                } => self.join(session, name, outbox),
                WorldRequest::Leave { session } => {
                    self.players.remove(&session);
                }
            }
        }
        self.loader.publish_ready(publish_budget);
        let sessions: Vec<SessionId> = self.players.keys().copied().collect();
        for session in sessions {
            self.advance(session);
        }
    }

    fn join(&mut self, session: SessionId, name: String, outbox: Outbox<Outgoing>) {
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
                phase: Phase::Placing { x, z },
                seen: HashSet::new(),
                stats: Stats::default(),
            },
        );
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
                let position = PlayerPosition {
                    x: f64::from(x) + 0.5,
                    y: f64::from(y),
                    z: f64::from(z) + 0.5,
                    yaw: 0.0,
                    pitch: 0.0,
                    on_ground: false,
                };
                match player.outbox.try_send(Outgoing::Position(position)) {
                    Ok(()) => {}
                    Err(TrySendError::Full(_)) => return,
                    Err(TrySendError::Closed(_)) => {
                        self.players.remove(&session);
                        return;
                    }
                }
                let pending = view_square(
                    x.div_euclid(16),
                    z.div_euclid(16),
                    self.options.view_distance,
                );
                player.phase = Phase::Streaming { pending };
            }
            Phase::Streaming { .. } => self.stream(session),
            Phase::Done => {}
        }
    }

    /// Requests what the player still needs and sends up to one bulk of
    /// finished columns, keeping nearest-first order among them.
    fn stream(&mut self, session: SessionId) {
        let Some(player) = self.players.get_mut(&session) else {
            return;
        };
        let Phase::Streaming { pending } = &mut player.phase else {
            return;
        };
        let mut batch = Vec::new();
        let mut queue_full = false;
        let mut index = 0;
        while index < pending.len() {
            let (cx, cz) = pending[index];
            let key = overworld(cx, cz);
            if !player.seen.contains(&(cx, cz)) {
                match self.loader.state(key) {
                    Some(_) => {
                        player.seen.insert((cx, cz));
                        player.stats.from_cache += 1;
                    }
                    None if queue_full => {
                        index += 1;
                        continue;
                    }
                    None => match self.loader.request(key) {
                        Ok(RequestStatus::Queued) => {
                            player.seen.insert((cx, cz));
                            player.stats.from_disk += 1;
                        }
                        Ok(RequestStatus::AlreadyRequested) => {
                            player.seen.insert((cx, cz));
                            player.stats.from_cache += 1;
                        }
                        Ok(RequestStatus::QueueFull) | Err(_) => {
                            queue_full = true;
                            index += 1;
                            continue;
                        }
                    },
                }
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
            match player.outbox.try_send(Outgoing::Chunks(batch)) {
                Ok(()) => player.stats.sent += count,
                Err(TrySendError::Full(Outgoing::Chunks(batch))) => {
                    // The connection is behind: keep the columns for next tick.
                    for (offset, column) in batch.into_iter().enumerate() {
                        pending.insert(offset, (column.x, column.z));
                    }
                    return;
                }
                Err(_) => {
                    self.players.remove(&session);
                    return;
                }
            }
        }

        if pending.is_empty() {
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
            player.phase = Phase::Done;
        }
    }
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
}
