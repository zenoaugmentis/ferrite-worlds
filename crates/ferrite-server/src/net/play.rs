//! A player's Play session (D05): the initial packets, keep-alive, reading
//! C→S packets, and leaving by close, kick, timeout or server stop.

use std::io;
use std::net::SocketAddr;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ferrite_protocol::FrameDecoder;
use ferrite_protocol::play::{
    self, Dimension, GameMode, JoinGame, KEEP_ALIVE_ID, MAX_PLAY_FRAME, PlayerPosition,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::{Instant, interval_at, sleep_until};

use super::{READ_TIMEOUT, Shared, close, invalid};
use crate::players::{Joined, Outgoing};

/// Vanilla 1.7.10 sends Keep Alive about every 2 s (D05 capture: 2.05 s).
const KEEP_ALIVE_INTERVAL: Duration = Duration::from_secs(2);
/// Reason sent when the client stays silent for [`READ_TIMEOUT`].
const TIMED_OUT: &str = "Timed out";

// ---------------------------------------------------------------------------
// D05 STUB — replaced in D08 (#139).
// There is no world yet. Every player spawns at this fixed point so that the
// client gets Position And Look and closes the "Downloading terrain" screen;
// it then stands in an empty world (no chunks), where the client does not
// move the player. D08 takes the spawn, game mode, difficulty and level type
// from the loaded world and sends the chunks around it.
const STUB_SPAWN: PlayerPosition = PlayerPosition {
    x: 0.5,
    y: 4.0,
    z: 0.5,
    yaw: 0.0,
    pitch: 0.0,
    on_ground: false,
};
const STUB_GAME_MODE: GameMode = GameMode::Survival;
const STUB_DIFFICULTY: u8 = 1;
const STUB_LEVEL_TYPE: &str = "default";
// ---------------------------------------------------------------------------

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
        let max_players = u8::try_from(shared.players.max_players()).unwrap_or(u8::MAX);
        let join = JoinGame {
            entity_id: self.joined.entity_id,
            game_mode: STUB_GAME_MODE,
            hardcore: false,
            dimension: Dimension::Overworld,
            difficulty: STUB_DIFFICULTY,
            max_players,
            level_type: STUB_LEVEL_TYPE.into(),
        };
        let spawn = STUB_SPAWN;
        let mut opening = join.encode();
        opening.extend(play::encode_spawn_position(
            spawn.x.floor() as i32,
            spawn.y.floor() as i32,
            spawn.z.floor() as i32,
        ));
        opening.extend(spawn.encode());
        self.stream.write_all(&opening).await?;
        println!(
            "{}[/{}] logged in with entity id {} at ({:?}, {:?}, {:?})",
            self.name, self.peer, self.joined.entity_id, spawn.x, spawn.y, spawn.z
        );
        println!("{} joined the game", self.name);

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
                    None => return Ok(End::Kick(play::SERVER_CLOSED.into())),
                },
                _ = shutdown.changed() => return Ok(End::Kick(play::SERVER_CLOSED.into())),
                _ = sleep_until(deadline) => return Ok(End::Kick(TIMED_OUT.into())),
            }
        }
    }
}

/// Vanilla uses a random Int; the low bits of the clock serve the same purpose.
fn keep_alive_id() -> i32 {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.subsec_nanos())
        .unwrap_or(0);
    (nanos & 0x7fff_ffff) as i32
}
