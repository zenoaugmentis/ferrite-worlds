//! A player's Play session: the initial packets (D05), the position and the
//! chunks the world thread sends (D08), movement packets to the world thread
//! and chunk unloads (D09), keep-alive, and leaving by close, kick, timeout
//! or server stop.

use std::io;
use std::net::SocketAddr;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ferrite_protocol::FrameDecoder;
use ferrite_protocol::interact;
use ferrite_protocol::play::{
    self, BulkColumn, Dimension, JoinGame, KEEP_ALIVE_ID, MAX_PLAY_FRAME,
};
use flate2::Compression;
use flate2::write::ZlibEncoder;
use std::io::Write as _;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::watch;
use tokio::time::{Instant, interval_at, sleep_until, timeout};

use super::{READ_TIMEOUT, Shared, close, invalid};
use crate::game::{Action, WorldRequest};
use crate::players::{ChunkColumn, Joined, Outgoing, UnloadColumn};

/// Vanilla 1.7.10 sends Keep Alive about every 2 s (D05 capture: 2.05 s).
const KEEP_ALIVE_INTERVAL: Duration = Duration::from_secs(2);
/// Reason sent when the client stays silent for [`READ_TIMEOUT`].
const TIMED_OUT: &str = "Timed out";
/// How long a kicked client gets to take Disconnect before the socket closes.
const KICK_SEND_TIMEOUT: Duration = Duration::from_secs(5);

pub struct Session {
    pub name: String,
    pub peer: SocketAddr,
    pub joined: Joined,
    pub stream: TcpStream,
    pub decoder: FrameDecoder,
    /// A write to the client is in progress. If a kick interrupts it, the
    /// stream ends mid-frame and cannot carry Disconnect.
    pub(super) writing: bool,
}

/// Why the session ended.
enum End {
    /// The client closed the connection.
    Closed,
    /// The server sends Disconnect with this reason, then closes.
    Kick(String),
}

impl Session {
    pub async fn run(mut self, shared: &Shared) -> io::Result<()> {
        // A kick (duplicate login, server stop) wins over everything the
        // session waits on, including a write to a client that stopped
        // reading, and does not depend on room in the chunk queue.
        let mut kicked = self.joined.kicked.clone();
        let result = tokio::select! {
            biased;
            reason = kick_reason(&mut kicked) => Ok(End::Kick(reason)),
            result = self.play(shared) => result,
        };
        let _ = shared.world.send(WorldRequest::Leave {
            session: self.joined.session,
        });
        shared.players.leave(&self.joined.uuid, self.joined.session);
        println!("{} left the game", self.name);
        match result {
            Ok(End::Closed) => Ok(()),
            Ok(End::Kick(reason)) => self.kick(&reason).await,
            Err(error) => Err(error),
        }
    }

    /// Sends Disconnect and closes, without waiting long on a client that
    /// does not read. After an interrupted write the socket is only closed.
    async fn kick(self, reason: &str) -> io::Result<()> {
        if self.writing {
            return Ok(());
        }
        let mut stream = self.stream;
        let send = async {
            stream.write_all(&play::encode_disconnect(reason)).await?;
            close(stream).await
        };
        timeout(KICK_SEND_TIMEOUT, send).await.unwrap_or(Ok(()))
    }

    async fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.writing = true;
        self.stream.write_all(bytes).await?;
        self.writing = false;
        Ok(())
    }

    async fn play(&mut self, shared: &Shared) -> io::Result<End> {
        self.decoder.set_max_frame_len(MAX_PLAY_FRAME);
        let settings = &shared.world_settings;
        let join = JoinGame {
            entity_id: self.joined.entity_id,
            game_mode: settings.game_mode,
            hardcore: settings.level.hardcore,
            dimension: Dimension::Overworld,
            difficulty: settings.difficulty,
            max_players: u8::try_from(shared.players.max_players()).unwrap_or(u8::MAX),
            level_type: settings.level.generator_name.clone(),
        };
        // Spawn Position is the world spawn (the compass target), not the
        // player's randomised position, which the world thread sends next.
        let (spawn_x, spawn_y, spawn_z) = settings.level.spawn;
        let mut opening = join.encode();
        opening.extend(play::encode_spawn_position(spawn_x, spawn_y, spawn_z));
        // updateTimeAndWeatherForPlayer: the clock comes before the position.
        opening.extend(shared.clock.frame());
        self.write(&opening).await?;
        let _ = shared.world.send(WorldRequest::Join {
            session: self.joined.session,
            name: self.name.clone(),
            uuid: self.joined.uuid.clone(),
            outbox: self.joined.sender.clone(),
            position: self.joined.position_sender.clone(),
            kick: std::sync::Arc::clone(&self.joined.kick),
        });
        let mut position = self.joined.position.clone();
        let mut logged_in = false;

        let mut shutdown = shared.shutdown.clone();
        let mut keep_alive = interval_at(Instant::now() + KEEP_ALIVE_INTERVAL, KEEP_ALIVE_INTERVAL);
        let mut deadline = Instant::now() + READ_TIMEOUT;
        let mut chunk = [0u8; 8192];
        loop {
            tokio::select! {
                read = self.stream.read(&mut chunk) => {
                    let read = read?;
                    if read == 0 {
                        return Ok(End::Closed);
                    }
                    deadline = Instant::now() + READ_TIMEOUT;
                    self.decoder.feed(&chunk[..read]);
                    while let Some(frame) = self.decoder.next_frame().map_err(invalid)? {
                        // Keep Alive is checked for its layout; vanilla ignores
                        // a wrong ID. Movement goes to the world thread. Other
                        // C→S packets (settings, brand) are skipped until the
                        // game uses them.
                        if frame.id == KEEP_ALIVE_ID {
                            play::decode_keep_alive(&frame.payload).map_err(invalid)?;
                        } else if let Some(movement) =
                            play::decode_player_movement(frame.id, &frame.payload)
                        {
                            let movement = movement.map_err(invalid)?;
                            let _ = shared.world.send(WorldRequest::Move {
                                session: self.joined.session,
                                movement,
                            });
                        } else if let Some(action) = decode_action(frame.id, &frame.payload) {
                            let action = action.map_err(invalid)?;
                            let _ = shared.world.send(WorldRequest::Act {
                                session: self.joined.session,
                                action,
                            });
                        }
                    }
                }
                // Keep Alive must not reach the client before its initial
                // position: a slow spawn would otherwise let the first tick
                // fire while the client has not yet logged in. Only tick once
                // logged_in, and reset the interval on login so the first
                // tick is a full interval after the position write.
                _ = keep_alive.tick(), if logged_in => {
                    self.write(&play::encode_keep_alive(keep_alive_id())).await?;
                }
                changed = position.changed() => {
                    if changed.is_err() {
                        return Ok(End::Kick(play::SERVER_CLOSED.into()));
                    }
                    let Some(target) = *position.borrow_and_update() else {
                        continue;
                    };
                    self.write(&target.encode()).await?;
                    if !logged_in {
                        logged_in = true;
                        // The interval started before login; reset it so no
                        // stale tick fires immediately after the first
                        // position write.
                        keep_alive.reset();
                        println!(
                            "{}[/{}] logged in with entity id {} at ({:?}, {:?}, {:?})",
                            self.name, self.peer, self.joined.entity_id,
                            target.x, target.y, target.z
                        );
                        println!("{} joined the game", self.name);
                    }
                }
                message = self.joined.outbox.recv() => match message {
                    Some(Outgoing::Frames(frames)) => self.write(&frames).await?,
                    Some(Outgoing::Unload(columns)) => {
                        let frames = tokio::task::spawn_blocking(move || encode_unloads(&columns))
                            .await
                            .map_err(io::Error::other)??;
                        self.write(&frames).await?;
                    }
                    Some(Outgoing::Chunks { batch, columns }) => {
                        let coords = columns.iter().map(|c| (c.x, c.z)).collect();
                        // zlib is CPU work: keep it off the network threads.
                        let frame = tokio::task::spawn_blocking(move || encode_bulk(&columns))
                            .await
                            .map_err(io::Error::other)??;
                        self.write(&frame).await?;
                        // Only now the client can have these columns: the
                        // world checks movement against written ones (D09).
                        let _ = shared.world.send(WorldRequest::Written {
                            session: self.joined.session,
                            batch,
                            columns: coords,
                        });
                    }
                    None => return Ok(End::Kick(play::SERVER_CLOSED.into())),
                },
                _ = shutdown.changed() => return Ok(End::Kick(play::SERVER_CLOSED.into())),
                _ = sleep_until(deadline) => return Ok(End::Kick(TIMED_OUT.into())),
            }
        }
    }
}

/// The block packets the world thread handles (D10); `None` for others.
fn decode_action(id: i32, payload: &[u8]) -> Option<Result<Action, ferrite_protocol::DecodeError>> {
    Some(match id {
        interact::PLAYER_DIGGING_ID => interact::decode_digging(payload).map(Action::Dig),
        interact::BLOCK_PLACEMENT_ID => interact::decode_placement(payload).map(Action::Place),
        interact::HELD_ITEM_CHANGE_ID => interact::decode_held_item(payload).map(Action::HeldItem),
        interact::ENTITY_ACTION_ID => interact::decode_entity_action(payload).map(Action::Entity),
        interact::CREATIVE_INVENTORY_ACTION_ID => interact::decode_creative_action(payload)
            .map(|(slot, stack)| Action::Creative { slot, stack }),
        _ => return None,
    })
}

/// Waits until the session is kicked and returns the reason.
async fn kick_reason(kicked: &mut watch::Receiver<Option<String>>) -> String {
    loop {
        // A value sent just before the registry dropped the sender is still
        // reported; with no value and no sender, no kick can come.
        let closed = kicked.changed().await.is_err();
        if let Some(reason) = kicked.borrow_and_update().clone() {
            return reason;
        }
        if closed {
            return std::future::pending().await;
        }
    }
}

/// One Map Chunk Bulk: every column in the protocol-5 layout, concatenated
/// in order and compressed as one zlib stream, as vanilla 1.7.10 does.
fn encode_bulk(columns: &[ChunkColumn]) -> io::Result<Vec<u8>> {
    let mut zlib = ZlibEncoder::new(Vec::new(), Compression::default());
    let mut placement = Vec::with_capacity(columns.len());
    for column in columns {
        let network = column.chunk.network_column();
        zlib.write_all(&network.data)?;
        placement.push(BulkColumn {
            x: column.x,
            z: column.z,
            primary_bitmap: network.primary_bitmap,
            add_bitmap: network.add_bitmap,
        });
    }
    // The bulk carries sky light whenever its columns are in the Overworld.
    Ok(play::encode_map_chunk_bulk(
        true,
        &zlib.finish()?,
        &placement,
    ))
}

/// Chunk Data packets that unload columns on the client: ground-up with no
/// sections, carrying the zlib-compressed biomes as vanilla does (D09 capture).
fn encode_unloads(columns: &[UnloadColumn]) -> io::Result<Vec<u8>> {
    let mut frames = Vec::new();
    for column in columns {
        let mut zlib = ZlibEncoder::new(Vec::new(), Compression::default());
        zlib.write_all(&column.biomes[..])?;
        frames.extend(play::encode_chunk_data(
            column.x,
            column.z,
            true,
            0,
            0,
            &zlib.finish()?,
        ));
    }
    Ok(frames)
}

/// Vanilla uses a random Int; the low bits of the clock serve the same purpose.
fn keep_alive_id() -> i32 {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.subsec_nanos())
        .unwrap_or(0);
    (nanos & 0x7fff_ffff) as i32
}
