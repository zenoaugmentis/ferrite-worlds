//! Network layer on tokio: the listener, the pre-play states (D04) and the
//! Play session (D05). Packet encoding lives in `ferrite-protocol`, which does
//! no I/O; the game simulation will run on its own thread, not on tokio.

mod connection;
mod play;

use std::io;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Semaphore, watch};

use crate::players::Players;

/// Vanilla drops a connection that sends nothing for 30 s.
const READ_TIMEOUT: Duration = Duration::from_secs(30);
/// Connections handled at once; extra ones are closed immediately.
const MAX_CONNECTIONS: usize = 256;
/// After the last reply, how long to wait for the client to close and how
/// many trailing bytes to discard meanwhile.
const CLOSE_DRAIN_WAIT: Duration = Duration::from_secs(2);
const CLOSE_DRAIN_LIMIT: usize = 64 * 1024;

#[derive(Debug, Clone)]
pub struct ServerInfo {
    pub motd: String,
}

/// What Join Game and Spawn Position tell a player about the world.
#[derive(Debug, Clone)]
pub struct WorldSettings {
    /// Server-wide game mode (vanilla dedicated: `gamemode` in server.properties).
    pub game_mode: ferrite_protocol::play::GameMode,
    /// 0 peaceful … 3 hard (vanilla dedicated: `difficulty` in server.properties).
    pub difficulty: u8,
    pub level: ferrite_server::world::LevelInfo,
}

/// State shared by all connection tasks.
pub struct Shared {
    pub info: ServerInfo,
    pub players: Players,
    pub world_settings: WorldSettings,
    /// Requests to the world thread (placement and chunks).
    pub world: crate::game::WorldSender,
    /// The world's clock, for joining players (D13).
    pub clock: Arc<crate::game::Clock>,
    /// Becomes `true` when the server stops.
    pub shutdown: watch::Receiver<bool>,
}

/// Accepts connections until the server stops. Each connection runs as its
/// own task and holds one of [`MAX_CONNECTIONS`] permits until it ends.
/// `tokio::spawn` cannot fail, so a permit is never lost on the way.
pub async fn serve(listener: TcpListener, shared: Arc<Shared>) {
    let permits = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    let mut shutdown = shared.shutdown.clone();
    loop {
        let accepted = tokio::select! {
            accepted = listener.accept() => accepted,
            _ = shutdown.changed() => return,
        };
        let (stream, peer) = match accepted {
            Ok(accepted) => accepted,
            Err(error) => {
                eprintln!("ferrite-server: accept failed: {error}");
                continue;
            }
        };
        // Over the limit: dropping the stream closes it.
        let Ok(permit) = Arc::clone(&permits).try_acquire_owned() else {
            continue;
        };
        let shared = Arc::clone(&shared);
        tokio::spawn(async move {
            let _permit = permit;
            if let Err(error) = connection::run(stream, peer, &shared).await {
                report(peer, &error);
            }
        });
    }
}

fn report(peer: SocketAddr, error: &io::Error) {
    // A client that just closes or times out is not worth reporting.
    if matches!(
        error.kind(),
        io::ErrorKind::UnexpectedEof
            | io::ErrorKind::ConnectionReset
            | io::ErrorKind::ConnectionAborted
            | io::ErrorKind::TimedOut
    ) {
        return;
    }
    eprintln!("ferrite-server: {peer}: {error}");
}

/// Sends FIN, then reads and discards what the client still sends until it
/// closes. Closing a socket with unread input makes the OS send RST, and the
/// client may then lose the last reply.
async fn close(mut stream: TcpStream) -> io::Result<()> {
    match stream.shutdown().await {
        Err(error) if error.kind() == io::ErrorKind::NotConnected => return Ok(()),
        result => result?,
    }
    let mut chunk = [0u8; 4096];
    let mut drained = 0;
    let deadline = tokio::time::Instant::now() + CLOSE_DRAIN_WAIT;
    while drained < CLOSE_DRAIN_LIMIT {
        match tokio::time::timeout_at(deadline, stream.read(&mut chunk)).await {
            Ok(Ok(read)) if read > 0 => drained += read,
            _ => break,
        }
    }
    Ok(())
}

fn invalid(error: ferrite_protocol::DecodeError) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error)
}
