//! TCP listener and the pre-play connection states: Handshaking, Status and
//! the version check at the start of Login (D04, scenarios S04/S07).

use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::Duration;

use ferrite_protocol::legacy::{self, Opening, encode_legacy_status};
use ferrite_protocol::packets::{
    self, HANDSHAKE_ID, Handshake, LOGIN_START_ID, NextState, PING_ID, STATUS_REQUEST_ID,
    ServerStatus,
};
use ferrite_protocol::{DecodeError, Frame, FrameDecoder};

/// Vanilla drops a silent connection after 30 s.
const READ_TIMEOUT: Duration = Duration::from_secs(30);
const WRITE_TIMEOUT: Duration = Duration::from_secs(30);
/// How long an undecided legacy-ping prefix (`FE` or `FE 01`) waits for more
/// bytes before it is answered as a legacy ping. Only pre-1.6 clients that
/// really send just these bytes see this delay.
const LEGACY_WAIT: Duration = Duration::from_millis(500);
/// After the last reply, how long to wait for the client to close and how
/// many trailing bytes to discard meanwhile.
const CLOSE_DRAIN_WAIT: Duration = Duration::from_secs(2);
const CLOSE_DRAIN_LIMIT: usize = 64 * 1024;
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
                let Some(slot) = ConnectionSlot::acquire(&active) else {
                    continue; // dropping the stream closes it
                };
                let info = Arc::clone(&info);
                // The slot moves into the closure. If the thread cannot be
                // started, the closure and the slot are dropped and released.
                let spawned = thread::Builder::new()
                    .name("connection".into())
                    .spawn(move || {
                        let _slot = slot;
                        let peer = stream.peer_addr().ok();
                        if let Err(error) = Connection::new(stream, &info).and_then(Connection::run)
                        {
                            report(peer, &error);
                        }
                    });
                if let Err(error) = spawned {
                    eprintln!("ferrite-server: cannot start connection thread: {error}");
                }
            }
        })?;
    Ok(())
}

/// One of [`MAX_CONNECTIONS`] places, released when dropped on any path.
struct ConnectionSlot(Arc<AtomicUsize>);

impl ConnectionSlot {
    fn acquire(active: &Arc<AtomicUsize>) -> Option<Self> {
        active
            .try_update(Ordering::AcqRel, Ordering::Acquire, |count| {
                (count < MAX_CONNECTIONS).then_some(count + 1)
            })
            .ok()
            .map(|_| Self(Arc::clone(active)))
    }
}

impl Drop for ConnectionSlot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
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
        let opening = self.read_opening()?;
        if opening.is_empty() {
            return Ok(());
        }
        match legacy::classify(&opening, false) {
            Opening::Legacy { extended } => return self.legacy_ping(extended),
            Opening::Framed | Opening::NeedMore => self.decoder.feed(&opening),
        }
        let mut chunk = [0u8; 4096];
        loop {
            while let Some(frame) = self.decoder.next_frame().map_err(invalid)? {
                if let Next::Close = self.handle(frame)? {
                    return self.close();
                }
            }
            let read = self.stream.read(&mut chunk)?;
            if read == 0 {
                return Ok(());
            }
            self.decoder.feed(&chunk[..read]);
        }
    }

    /// Reads until the first bytes tell a legacy ping from a framed packet,
    /// however TCP split them. While the prefix is undecided, waits at most
    /// [`LEGACY_WAIT`] for each further read. Returns the bytes read so far;
    /// empty when the client closed without sending anything.
    fn read_opening(&mut self) -> io::Result<Vec<u8>> {
        let mut opening = Vec::new();
        let mut chunk = [0u8; 4096];
        while legacy::classify(&opening, true) == Opening::NeedMore {
            if !opening.is_empty() {
                self.stream.set_read_timeout(Some(LEGACY_WAIT))?;
            }
            match self.stream.read(&mut chunk) {
                Ok(0) => break,
                Ok(read) => opening.extend_from_slice(&chunk[..read]),
                Err(error)
                    if !opening.is_empty()
                        && matches!(
                            error.kind(),
                            io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                        ) =>
                {
                    break;
                }
                Err(error) => return Err(error),
            }
        }
        self.stream.set_read_timeout(Some(READ_TIMEOUT))?;
        Ok(opening)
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

    /// Sends FIN, then reads and discards what the client still sends until it
    /// closes. Closing a socket with unread input makes the OS send RST, and
    /// the client may then lose the reply (vanilla does this to a split `FE|01`).
    fn close(mut self) -> io::Result<()> {
        match self.stream.shutdown(std::net::Shutdown::Write) {
            Err(error) if error.kind() == io::ErrorKind::NotConnected => return Ok(()),
            result => result?,
        }
        self.stream.set_read_timeout(Some(CLOSE_DRAIN_WAIT))?;
        let mut chunk = [0u8; 4096];
        let mut drained = 0;
        while drained < CLOSE_DRAIN_LIMIT {
            match self.stream.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(read) => drained += read,
            }
        }
        Ok(())
    }
}

fn invalid(error: DecodeError) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slots_are_limited_and_released_on_drop() {
        let active = Arc::new(AtomicUsize::new(0));
        let slots: Vec<_> = (0..MAX_CONNECTIONS)
            .map(|_| ConnectionSlot::acquire(&active).expect("free slot"))
            .collect();
        assert!(ConnectionSlot::acquire(&active).is_none());
        assert_eq!(active.load(Ordering::Acquire), MAX_CONNECTIONS);
        drop(slots);
        assert_eq!(active.load(Ordering::Acquire), 0);
    }

    #[test]
    fn slot_is_released_when_a_closure_holding_it_never_runs() {
        // What happens when thread::Builder::spawn fails: the closure that
        // owns the slot is dropped without being called.
        let active = Arc::new(AtomicUsize::new(0));
        let slot = ConnectionSlot::acquire(&active).unwrap();
        let task = move || drop(slot);
        assert_eq!(active.load(Ordering::Acquire), 1);
        drop(task);
        assert_eq!(active.load(Ordering::Acquire), 0);
    }
}
