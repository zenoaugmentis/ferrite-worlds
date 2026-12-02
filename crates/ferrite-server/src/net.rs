//! TCP listener and the pre-play connection states: Handshaking, Status and
//! the version check at the start of Login (D04, scenarios S04/S07).

use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::Duration;

use ferrite_protocol::legacy::{LEGACY_PING_BYTE, encode_legacy_status};
use ferrite_protocol::packets::{
    self, HANDSHAKE_ID, Handshake, LOGIN_START_ID, NextState, PING_ID, STATUS_REQUEST_ID,
    ServerStatus,
};
use ferrite_protocol::{DecodeError, Frame, FrameDecoder};

/// Vanilla drops a silent connection after 30 s.
const READ_TIMEOUT: Duration = Duration::from_secs(30);
const WRITE_TIMEOUT: Duration = Duration::from_secs(30);
/// Largest valid pre-play C→S frame is a Handshake with a 255-character
/// address: well under 2 KiB.
const MAX_PRE_PLAY_FRAME: usize = 2048;
/// Connections handled at once; extra ones are closed immediately.
const MAX_CONNECTIONS: usize = 256;

/// Shown to a protocol-5 client until login is implemented (D05).
pub const LOGIN_NOT_AVAILABLE: &str = "This Ferrite Worlds server does not accept players yet.";

#[derive(Debug, Clone)]
pub struct ServerInfo {
    pub motd: String,
    pub max_players: u32,
}

impl ServerInfo {
    fn status(&self) -> ServerStatus {
        ServerStatus {
            motd: self.motd.clone(),
            players_online: 0,
            players_max: self.max_players,
        }
    }
}

/// Accepts connections on a background thread, one thread per connection.
pub fn spawn_listener(listener: TcpListener, info: ServerInfo) -> io::Result<()> {
    let info = Arc::new(info);
    let active = Arc::new(AtomicUsize::new(0));
    thread::Builder::new()
        .name("listener".into())
        .spawn(move || {
            for stream in listener.incoming() {
                let stream = match stream {
                    Ok(stream) => stream,
                    Err(error) => {
                        eprintln!("ferrite-server: accept failed: {error}");
                        continue;
                    }
                };
                if active.fetch_add(1, Ordering::AcqRel) >= MAX_CONNECTIONS {
                    active.fetch_sub(1, Ordering::AcqRel);
                    continue; // dropping the stream closes it
                }
                let info = Arc::clone(&info);
                let active = Arc::clone(&active);
                let spawned = thread::Builder::new()
                    .name("connection".into())
                    .spawn(move || {
                        let peer = stream.peer_addr().ok();
                        if let Err(error) = Connection::new(stream, &info).and_then(Connection::run)
                        {
                            report(peer, &error);
                        }
                        active.fetch_sub(1, Ordering::AcqRel);
                    });
                if let Err(error) = spawned {
                    eprintln!("ferrite-server: cannot start connection thread: {error}");
                }
            }
        })?;
    Ok(())
}

fn report(peer: Option<SocketAddr>, error: &io::Error) {
    // A client that just closes or times out is not worth reporting.
    if matches!(
        error.kind(),
        io::ErrorKind::UnexpectedEof
            | io::ErrorKind::ConnectionReset
            | io::ErrorKind::ConnectionAborted
            | io::ErrorKind::TimedOut
            | io::ErrorKind::WouldBlock
    ) {
        return;
    }
    match peer {
        Some(peer) => eprintln!("ferrite-server: {peer}: {error}"),
        None => eprintln!("ferrite-server: {error}"),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Handshaking,
    Status,
    Login,
}

/// What to do with the connection after a packet.
enum Next {
    Continue,
    Close,
}

struct Connection<'a> {
    stream: TcpStream,
    decoder: FrameDecoder,
    state: State,
    info: &'a ServerInfo,
}

impl<'a> Connection<'a> {
    fn new(stream: TcpStream, info: &'a ServerInfo) -> io::Result<Self> {
        stream.set_read_timeout(Some(READ_TIMEOUT))?;
        stream.set_write_timeout(Some(WRITE_TIMEOUT))?;
        stream.set_nodelay(true)?;
        Ok(Self {
            stream,
            decoder: FrameDecoder::new(MAX_PRE_PLAY_FRAME),
            state: State::Handshaking,
            info,
        })
    }

    fn run(mut self) -> io::Result<()> {
        let mut chunk = [0u8; 4096];
        let mut first_read = true;
        loop {
            let read = self.stream.read(&mut chunk)?;
            if read == 0 {
                return Ok(());
            }
            if first_read && chunk[0] == LEGACY_PING_BYTE {
                return self.legacy_ping(read > 1);
            }
            first_read = false;
            self.decoder.feed(&chunk[..read]);
            while let Some(frame) = self.decoder.next_frame().map_err(invalid)? {
                if let Next::Close = self.handle(frame)? {
                    return self.close();
                }
            }
        }
    }

    fn handle(&mut self, frame: Frame) -> io::Result<Next> {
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
                            self.send(&packets::encode_login_disconnect(reason))?;
                            return Ok(Next::Close);
                        }
                        self.state = State::Login;
                    }
                    NextState::Other(_) => return Ok(Next::Close),
                }
            }
            (State::Status, STATUS_REQUEST_ID) => {
                packets::decode_status_request(&frame.payload).map_err(invalid)?;
                self.send(&self.info.status().encode_response())?;
            }
            (State::Status, PING_ID) => {
                let token = packets::decode_ping(&frame.payload).map_err(invalid)?;
                self.send(&packets::encode_pong(token))?;
                return Ok(Next::Close);
            }
            (State::Login, LOGIN_START_ID) => {
                packets::decode_login_start(&frame.payload).map_err(invalid)?;
                self.send(&packets::encode_login_disconnect(LOGIN_NOT_AVAILABLE))?;
                return Ok(Next::Close);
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

    fn legacy_ping(mut self, extended: bool) -> io::Result<()> {
        let info = self.info;
        self.send(&encode_legacy_status(
            &info.motd,
            0,
            info.max_players,
            extended,
        ))?;
        self.close()
    }

    fn send(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.stream.write_all(bytes)
    }

    fn close(self) -> io::Result<()> {
        self.stream
            .shutdown(std::net::Shutdown::Write)
            .or_else(|error| match error.kind() {
                io::ErrorKind::NotConnected => Ok(()),
                _ => Err(error),
            })
    }
}

fn invalid(error: DecodeError) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error)
}
