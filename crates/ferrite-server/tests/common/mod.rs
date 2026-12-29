//! Test harness shared by the integration tests: runs `ferrite-server` on a
//! free port and talks protocol 5 to it over real TCP.
#![allow(dead_code)] // each test file uses a different subset

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::process::{self, Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ferrite_protocol::packets::{Handshake, NextState};
use ferrite_protocol::{Frame, FrameDecoder, PayloadReader, PayloadWriter, encode_frame};

pub struct Server {
    child: Child,
    pub address: SocketAddr,
    world_dir: std::path::PathBuf,
    /// Server stdout lines after "Listening on".
    pub log: mpsc::Receiver<String>,
}

/// A fresh, not yet created directory under the system temp directory.
pub fn temp_world_dir() -> std::path::PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir().join(format!("ferrite server test {} {nanos}", process::id()))
}

impl Server {
    pub fn start(extra: &[&str]) -> Self {
        Self::start_in(temp_world_dir(), extra)
    }

    /// Starts the server on `world_dir`, which the server removes from disk
    /// when the test ends.
    pub fn start_in(world_dir: std::path::PathBuf, extra: &[&str]) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_ferrite-server"))
            .arg("--world-dir")
            .arg(&world_dir)
            .args(["--port", "0"])
            .args(extra)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("start ferrite-server");
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        let address = lines
            .by_ref()
            .map(|line| line.expect("server stdout"))
            .find_map(|line| line.strip_prefix("Listening on ").map(str::to_owned))
            .expect("server printed its address")
            .parse()
            .expect("valid socket address");
        // Keep draining stdout so the server never blocks on a full pipe.
        let (sender, log) = mpsc::channel();
        thread::spawn(move || {
            for line in lines.map_while(Result::ok) {
                let _ = sender.send(line);
            }
        });
        Self {
            child,
            address,
            world_dir,
            log,
        }
    }

    pub fn connect(&self) -> TcpStream {
        let stream = TcpStream::connect(self.address).expect("connect");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        stream.set_nodelay(true).unwrap();
        stream
    }

    /// Waits for a server log line containing `needle`.
    pub fn expect_log(&self, needle: &str) -> String {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            match self.log.recv_timeout(left) {
                Ok(line) if line.contains(needle) => return line,
                Ok(_) => {}
                Err(_) => panic!("server did not log {needle:?}"),
            }
        }
    }

    /// Types a console command.
    pub fn command(&mut self, line: &str) {
        let stdin = self.child.stdin.as_mut().unwrap();
        stdin
            .write_all(
                format!(
                    "{line}
"
                )
                .as_bytes(),
            )
            .unwrap();
        stdin.flush().unwrap();
    }

    /// Like [`Server::stop`], but keeps the world directory for a restart.
    pub fn stop_keeping_world(mut self) -> (Vec<String>, std::path::PathBuf) {
        let world = std::mem::take(&mut self.world_dir);
        let log = self.stop();
        (log, world)
    }

    /// Like [`Server::stop_with_status`], but keeps the world directory.
    pub fn stop_with_status_keeping_world(
        mut self,
    ) -> (std::process::ExitStatus, Vec<String>, std::path::PathBuf) {
        let world = std::mem::take(&mut self.world_dir);
        let (status, log) = self.stop_with_status();
        (status, log, world)
    }

    /// Sends `stop` and returns the remaining log once the server exited.
    pub fn stop(self) -> Vec<String> {
        let (status, log) = self.stop_with_status();
        assert!(status.success(), "server exit status {status}");
        log
    }

    /// Sends `stop`; the exit status and the remaining log.
    pub fn stop_with_status(mut self) -> (std::process::ExitStatus, Vec<String>) {
        self.child
            .stdin
            .as_mut()
            .unwrap()
            .write_all(b"stop\n")
            .unwrap();
        let status = self.child.wait().unwrap();
        // The reader ends at the end of the output: every line is in.
        (status, self.log.iter().collect())
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        if let Some(stdin) = self.child.stdin.as_mut() {
            let _ = stdin.write_all(b"stop\n");
        }
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.world_dir);
    }
}

pub fn handshake(protocol_version: i32, next_state: NextState) -> Vec<u8> {
    Handshake {
        protocol_version,
        server_address: "127.0.0.1".into(),
        server_port: 25565,
        next_state,
    }
    .encode()
}

pub fn login_start(name: &str) -> Vec<u8> {
    encode_frame(0x00, &PayloadWriter::new().string(name).into_bytes())
}

pub struct Reply {
    pub frames: Vec<Frame>,
    pub closed: bool,
}

/// Reads frames until the server closes the connection or `want` frames arrived.
pub fn read_frames(stream: &mut TcpStream, want: usize) -> Reply {
    let mut decoder = FrameDecoder::new(1 << 21);
    let mut frames = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        while let Some(frame) = decoder.next_frame().expect("server sent a valid frame") {
            frames.push(frame);
        }
        if frames.len() >= want {
            // Check for an orderly close right after the expected frames. The
            // server closes at once when it does, so a short wait is enough.
            stream
                .set_read_timeout(Some(Duration::from_millis(500)))
                .unwrap();
            let closed = matches!(stream.read(&mut chunk), Ok(0));
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            return Reply { frames, closed };
        }
        match stream.read(&mut chunk).expect("read from server") {
            0 => {
                return Reply {
                    frames,
                    closed: true,
                };
            }
            n => decoder.feed(&chunk[..n]),
        }
    }
}

/// A stream reader that keeps unread bytes between calls (Play sessions).
pub struct PlayReader {
    pub stream: TcpStream,
    decoder: FrameDecoder,
}

impl PlayReader {
    pub fn new(stream: TcpStream) -> Self {
        Self {
            stream,
            decoder: FrameDecoder::new(1 << 21),
        }
    }

    /// The next frame, or `None` when the server closed the connection.
    pub fn next(&mut self) -> Option<Frame> {
        let mut chunk = [0u8; 4096];
        loop {
            if let Some(frame) = self.decoder.next_frame().expect("valid frame") {
                return Some(frame);
            }
            match self.stream.read(&mut chunk) {
                Ok(0) => return None,
                Ok(n) => self.decoder.feed(&chunk[..n]),
                Err(error) => panic!("read from server: {error}"),
            }
        }
    }

    /// The next frame if one arrives within `wait`; `None` on timeout.
    /// Panics if the server closes the connection.
    pub fn next_within(&mut self, wait: Duration) -> Option<Frame> {
        let deadline = std::time::Instant::now() + wait;
        let mut chunk = [0u8; 4096];
        loop {
            if let Some(frame) = self.decoder.next_frame().expect("valid frame") {
                return Some(frame);
            }
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            if left.is_zero() {
                return None;
            }
            let previous = self.stream.read_timeout().unwrap();
            self.stream.set_read_timeout(Some(left)).unwrap();
            let read = self.stream.read(&mut chunk);
            self.stream.set_read_timeout(previous).unwrap();
            match read {
                Ok(0) => panic!("server closed the connection"),
                Ok(n) => self.decoder.feed(&chunk[..n]),
                Err(error)
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) =>
                {
                    return None;
                }
                Err(error) => panic!("read from server: {error}"),
            }
        }
    }

    /// Reads until a frame with `id`, answering Keep Alive on the way.
    pub fn until(&mut self, id: i32) -> Frame {
        let timeout = self
            .stream
            .read_timeout()
            .unwrap()
            .unwrap_or_default()
            .max(Duration::from_secs(60));
        self.until_deadline(id, Instant::now() + timeout)
            .unwrap_or_else(|| panic!("timed out waiting for packet 0x{id:02x} after {timeout:?}"))
    }

    /// Keep Alive or Time Update traffic must not extend a chunk wait forever.
    pub fn until_deadline(&mut self, id: i32, deadline: Instant) -> Option<Frame> {
        loop {
            let left = deadline.checked_duration_since(Instant::now())?;
            let frame = self.next_within(left)?;
            if frame.id == id {
                return Some(frame);
            }
            if frame.id == 0x00 && frame.payload.len() == 4 {
                self.stream
                    .write_all(&encode_frame(0x00, &frame.payload))
                    .unwrap();
            }
        }
    }
}

pub fn string_payload(frame: &Frame) -> String {
    let mut reader = PayloadReader::new(&frame.payload);
    let text = reader.string(32767).unwrap().to_owned();
    reader.finish().unwrap();
    text
}
