//! Handshaking, Status and Login (S04): from the first byte to Login Success.

use std::io;
use std::net::SocketAddr;
use std::time::Duration;

use ferrite_protocol::legacy::{self, Opening, encode_legacy_status};
use ferrite_protocol::packets::{
    self, HANDSHAKE_ID, Handshake, LOGIN_START_ID, NextState, PING_ID, STATUS_REQUEST_ID,
    ServerStatus,
};
use ferrite_protocol::{Frame, FrameDecoder};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::timeout;

use super::{READ_TIMEOUT, Shared, close, invalid, play};
use crate::players::JoinError;

/// Largest valid pre-play C→S frame is a Handshake with a 255-character
/// address: well under 2 KiB.
const MAX_PRE_PLAY_FRAME: usize = 2048;
/// How long an undecided legacy-ping prefix (`FE` or `FE 01`) waits for more
/// bytes before it is answered as a legacy ping. Only pre-1.6 clients that
/// really send just these bytes see this delay.
const LEGACY_WAIT: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Handshaking,
    Status,
    Login,
}

enum Next {
    Continue,
    Close,
    /// Login Start accepted: the connection moves to Play with this name.
    Play(String),
}

struct Connection<'a> {
    stream: TcpStream,
    decoder: FrameDecoder,
    state: State,
    shared: &'a Shared,
}

pub async fn run(stream: TcpStream, peer: SocketAddr, shared: &Shared) -> io::Result<()> {
    stream.set_nodelay(true)?;
    let mut connection = Connection {
        stream,
        decoder: FrameDecoder::new(MAX_PRE_PLAY_FRAME),
        state: State::Handshaking,
        shared,
    };

    let opening = connection.read_opening().await?;
    if opening.is_empty() {
        return Ok(());
    }
    if let Opening::Legacy { extended } = legacy::classify(&opening, false) {
        return connection.legacy_ping(extended).await;
    }
    connection.decoder.feed(&opening);

    let mut chunk = [0u8; 4096];
    loop {
        while let Some(frame) = connection.decoder.next_frame().map_err(invalid)? {
            match connection.handle(frame).await? {
                Next::Continue => {}
                Next::Close => return close(connection.stream).await,
                Next::Play(name) => return connection.login(name, peer).await,
            }
        }
        let read = timeout(READ_TIMEOUT, connection.stream.read(&mut chunk)).await??;
        if read == 0 {
            return Ok(());
        }
        connection.decoder.feed(&chunk[..read]);
    }
}

impl Connection<'_> {
    /// Reads until the first bytes tell a legacy ping from a framed packet,
    /// however TCP split them. While the prefix is undecided, waits at most
    /// [`LEGACY_WAIT`] for each further read. Returns the bytes read so far;
    /// empty when the client closed without sending anything.
    async fn read_opening(&mut self) -> io::Result<Vec<u8>> {
        let mut opening = Vec::new();
        let mut chunk = [0u8; 4096];
        while legacy::classify(&opening, true) == Opening::NeedMore {
            let wait = if opening.is_empty() {
                READ_TIMEOUT
            } else {
                LEGACY_WAIT
            };
            match timeout(wait, self.stream.read(&mut chunk)).await {
                Ok(Ok(0)) => break,
                Ok(Ok(read)) => opening.extend_from_slice(&chunk[..read]),
                Ok(Err(error)) => return Err(error),
                Err(_) if !opening.is_empty() => break,
                Err(elapsed) => return Err(elapsed.into()),
            }
        }
        Ok(opening)
    }

    async fn handle(&mut self, frame: Frame) -> io::Result<Next> {
        match (self.state, frame.id) {
            (State::Handshaking, HANDSHAKE_ID) => {
                let handshake = Handshake::decode(&frame.payload).map_err(invalid)?;
                match handshake.next_state {
                    // Status is answered for any client version; the response
                    // always reports protocol 5, as vanilla does.
                    NextState::Status => self.state = State::Status,
                    NextState::Login => {
                        // Vanilla refuses another version right after the
                        // Handshake, without waiting for Login Start.
                        if let Some(reason) = packets::version_rejection(handshake.protocol_version)
                        {
                            self.send(&packets::encode_login_disconnect(reason)).await?;
                            return Ok(Next::Close);
                        }
                        self.state = State::Login;
                    }
                    NextState::Other(_) => return Ok(Next::Close),
                }
            }
            (State::Status, STATUS_REQUEST_ID) => {
                packets::decode_status_request(&frame.payload).map_err(invalid)?;
                let status = ServerStatus {
                    motd: self.shared.info.motd.clone(),
                    players_online: self.shared.players.online(),
                    players_max: self.shared.players.max_players(),
                };
                self.send(&status.encode_response()).await?;
            }
            (State::Status, PING_ID) => {
                let token = packets::decode_ping(&frame.payload).map_err(invalid)?;
                self.send(&packets::encode_pong(token)).await?;
                return Ok(Next::Close);
            }
            (State::Login, LOGIN_START_ID) => {
                let name = packets::decode_login_start(&frame.payload).map_err(invalid)?;
                // Vanilla closes the connection without a reason on an empty name.
                if name.is_empty() {
                    return Ok(Next::Close);
                }
                return Ok(Next::Play(name));
            }
            (state, id) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("unexpected packet 0x{id:02x} in state {state:?}"),
                ));
            }
        }
        Ok(Next::Continue)
    }

    /// Offline login: admit the player, send Login Success and enter Play.
    async fn login(mut self, name: String, peer: SocketAddr) -> io::Result<()> {
        let joined = match self.shared.players.join(&name) {
            Ok(joined) => joined,
            Err(JoinError::Full) => {
                self.send(&packets::encode_login_disconnect(packets::SERVER_FULL))
                    .await?;
                return close(self.stream).await;
            }
        };
        self.send(&packets::encode_login_success(&joined.uuid, &name))
            .await?;
        let session = play::Session {
            name,
            peer,
            joined,
            stream: self.stream,
            decoder: self.decoder,
            writing: false,
        };
        session.run(self.shared).await
    }

    async fn legacy_ping(mut self, extended: bool) -> io::Result<()> {
        let players = &self.shared.players;
        let reply = encode_legacy_status(
            &self.shared.info.motd,
            players.online(),
            players.max_players(),
            extended,
        );
        self.send(&reply).await?;
        close(self.stream).await
    }

    async fn send(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.stream.write_all(bytes).await
    }
}
