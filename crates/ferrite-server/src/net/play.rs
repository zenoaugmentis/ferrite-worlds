//! A player's Play session: the initial packets (D05), the position and the
//! chunks the world thread sends (D08), keep-alive, reading C→S packets, and
//! leaving by close, kick, timeout or server stop.

use std::io;
use std::net::SocketAddr;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ferrite_protocol::FrameDecoder;
use ferrite_protocol::play::{
    self, BulkColumn, Dimension, JoinGame, KEEP_ALIVE_ID, MAX_PLAY_FRAME,
};
use flate2::Compression;
use flate2::write::ZlibEncoder;
use std::io::Write as _;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::{Instant, interval_at, sleep_until};

use super::{READ_TIMEOUT, Shared, close, invalid};
use crate::game::WorldRequest;
use crate::players::{ChunkColumn, Joined, Outgoing};

/// Vanilla 1.7.10 sends Keep Alive about every 2 s (D05 capture: 2.05 s).
const KEEP_ALIVE_INTERVAL: Duration = Duration::from_secs(2);
/// Reason sent when the client stays silent for [`READ_TIMEOUT`].
const TIMED_OUT: &str = "Timed out";

pub struct Session {
    pub name: String,
    pub peer: SocketAddr,
    pub joined: Joined,
    pub stream: TcpStream,
    pub decoder: FrameDecoder,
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
        let result = self.play(shared).await;
        let _ = shared.world.send(WorldRequest::Leave {
            session: self.joined.session,
        });
        shared.players.leave(&self.joined.uuid, self.joined.session);
        println!("{} left the game", self.name);
        match result {
            Ok(End::Closed) => Ok(()),
            Ok(End::Kick(reason)) => {
                self.stream
                    .write_all(&play::encode_disconnect(&reason))
                    .await?;
                close(self.stream).await
            }
            Err(error) => Err(error),
        }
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
        self.stream.write_all(&opening).await?;
        let _ = shared.world.send(WorldRequest::Join {
            session: self.joined.session,
            name: self.name.clone(),
            outbox: self.joined.sender.clone(),
        });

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
                        // a wrong ID. Other C→S packets (settings, brand,
                        // movement) are skipped until the game uses them.
                        if frame.id == KEEP_ALIVE_ID {
                            play::decode_keep_alive(&frame.payload).map_err(invalid)?;
                        }
                    }
                }
                _ = keep_alive.tick() => {
                    self.stream.write_all(&play::encode_keep_alive(keep_alive_id())).await?;
                }
                message = self.joined.outbox.recv() => match message {
                    Some(Outgoing::Disconnect(reason)) => return Ok(End::Kick(reason)),
                    Some(Outgoing::Position(position)) => {
                        self.stream.write_all(&position.encode()).await?;
                        println!(
                            "{}[/{}] logged in with entity id {} at ({:?}, {:?}, {:?})",
                            self.name, self.peer, self.joined.entity_id,
                            position.x, position.y, position.z
                        );
                        println!("{} joined the game", self.name);
                    }
                    Some(Outgoing::Chunks(columns)) => {
                        // zlib is CPU work: keep it off the network threads.
                        let frame = tokio::task::spawn_blocking(move || encode_bulk(&columns))
                            .await
                            .map_err(io::Error::other)??;
                        self.stream.write_all(&frame).await?;
                    }
                    None => return Ok(End::Kick(play::SERVER_CLOSED.into())),
                },
                _ = shutdown.changed() => return Ok(End::Kick(play::SERVER_CLOSED.into())),
                _ = sleep_until(deadline) => return Ok(End::Kick(TIMED_OUT.into())),
            }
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

/// Vanilla uses a random Int; the low bits of the clock serve the same purpose.
fn keep_alive_id() -> i32 {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.subsec_nanos())
        .unwrap_or(0);
    (nanos & 0x7fff_ffff) as i32
}
