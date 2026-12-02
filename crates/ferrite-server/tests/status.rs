//! D04: Handshaking, Status/Pong and the Login version check over real TCP,
//! against the vectors and outcomes recorded in S04/S07.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::process::{self, Child, Command, Stdio};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ferrite_protocol::packets::{
    self, Handshake, NextState, OUTDATED_CLIENT, OUTDATED_SERVER, PING_ID, STATUS_RESPONSE_ID,
};
use ferrite_protocol::{Frame, FrameDecoder, PayloadReader, PayloadWriter, encode_frame};

const S04_TOKEN: i64 = 0x0102_0304_0506_0708;
const VANILLA_STATUS: &str = r#"{"description":"A Minecraft Server","players":{"max":20,"online":0},"version":{"name":"1.7.10","protocol":5}}"#;

struct Server {
    child: Child,
    address: SocketAddr,
    world_dir: std::path::PathBuf,
}

impl Server {
    fn start(extra: &[&str]) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let world_dir =
            std::env::temp_dir().join(format!("ferrite status test {} {nanos}", process::id()));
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
        thread::spawn(move || lines.for_each(drop));
        Self {
            child,
            address,
            world_dir,
        }
    }

    fn connect(&self) -> TcpStream {
        let stream = TcpStream::connect(self.address).expect("connect");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        stream.set_nodelay(true).unwrap();
        stream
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

fn handshake(protocol_version: i32, next_state: NextState) -> Vec<u8> {
    Handshake {
        protocol_version,
        server_address: "127.0.0.1".into(),
        server_port: 25565,
        next_state,
    }
    .encode()
}

fn ping(token: i64) -> Vec<u8> {
    encode_frame(PING_ID, &PayloadWriter::new().long(token).into_bytes())
}

const STATUS_REQUEST: [u8; 2] = [0x01, 0x00];

struct Reply {
    frames: Vec<Frame>,
    closed: bool,
}

/// Reads frames until the server closes the connection or `want` frames arrived.
fn read_frames(stream: &mut TcpStream, want: usize) -> Reply {
    let mut decoder = FrameDecoder::new(1 << 20);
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

fn string_payload(frame: &Frame) -> String {
    let mut reader = PayloadReader::new(&frame.payload);
    let text = reader.string(32767).unwrap().to_owned();
    reader.finish().unwrap();
    text
}

fn assert_status(frame: &Frame, json: &str) {
    assert_eq!(frame.id, STATUS_RESPONSE_ID);
    assert_eq!(string_payload(frame), json);
}

fn assert_pong(frame: &Frame, token: i64) {
    assert_eq!(frame.id, 0x01);
    assert_eq!(frame.payload, token.to_be_bytes());
}

#[test]
fn status_and_pong_return_the_same_token() {
    let server = Server::start(&[]);
    let mut stream = server.connect();
    stream.write_all(&handshake(5, NextState::Status)).unwrap();
    stream.write_all(&STATUS_REQUEST).unwrap();
    let reply = read_frames(&mut stream, 1);
    assert_status(&reply.frames[0], VANILLA_STATUS);
    // Body length recorded on the vanilla stand: 111 bytes.
    assert_eq!(reply.frames[0].payload.len() + 1, 111);

    stream.write_all(&ping(S04_TOKEN)).unwrap();
    let reply = read_frames(&mut stream, 1);
    assert_pong(&reply.frames[0], S04_TOKEN);
    assert!(reply.closed, "server closes the connection after Pong");
}

#[test]
fn whole_exchange_in_one_segment_and_byte_by_byte() {
    let server = Server::start(&[]);
    let token = -2;
    let stream_bytes = [
        handshake(5, NextState::Status),
        STATUS_REQUEST.to_vec(),
        ping(token),
    ]
    .concat();

    let mut stream = server.connect();
    stream.write_all(&stream_bytes).unwrap();
    let reply = read_frames(&mut stream, 2);
    assert_status(&reply.frames[0], VANILLA_STATUS);
    assert_pong(&reply.frames[1], token);

    let mut stream = server.connect();
    for byte in &stream_bytes {
        stream.write_all(std::slice::from_ref(byte)).unwrap();
        thread::sleep(Duration::from_millis(1));
    }
    let reply = read_frames(&mut stream, 2);
    assert_status(&reply.frames[0], VANILLA_STATUS);
    assert_pong(&reply.frames[1], token);
    assert!(reply.closed);
}

#[test]
fn status_reports_protocol_5_to_any_client_version() {
    let server = Server::start(&[]);
    for version in [4, 47] {
        let mut stream = server.connect();
        stream
            .write_all(&handshake(version, NextState::Status))
            .unwrap();
        stream.write_all(&STATUS_REQUEST).unwrap();
        assert_status(&read_frames(&mut stream, 1).frames[0], VANILLA_STATUS);
    }
}

#[test]
fn ping_is_answered_without_a_status_request() {
    let server = Server::start(&[]);
    let mut stream = server.connect();
    stream
        .write_all(&[handshake(5, NextState::Status), ping(42)].concat())
        .unwrap();
    assert_pong(&read_frames(&mut stream, 1).frames[0], 42);
}

#[test]
fn login_with_other_protocol_is_refused_like_vanilla() {
    let server = Server::start(&[]);
    for (version, reason) in [
        (4, OUTDATED_CLIENT),
        (6, OUTDATED_SERVER),
        (47, OUTDATED_SERVER),
    ] {
        let mut stream = server.connect();
        // Refused right after the Handshake, before Login Start.
        stream
            .write_all(&handshake(version, NextState::Login))
            .unwrap();
        let reply = read_frames(&mut stream, 1);
        assert_eq!(reply.frames[0].id, packets::LOGIN_DISCONNECT_ID);
        let mut expected = String::new();
        ferrite_protocol::write_json_string(&mut expected, reason);
        assert_eq!(string_payload(&reply.frames[0]), expected);
        assert!(reply.closed, "protocol {version}: connection closed");
    }
    // Body lengths recorded on the vanilla stand.
    let mut stream = server.connect();
    stream.write_all(&handshake(4, NextState::Login)).unwrap();
    assert_eq!(read_frames(&mut stream, 1).frames[0].payload.len() + 1, 38);
    let mut stream = server.connect();
    stream.write_all(&handshake(6, NextState::Login)).unwrap();
    assert_eq!(read_frames(&mut stream, 1).frames[0].payload.len() + 1, 45);
}

#[test]
fn login_with_protocol_5_is_declined_until_d05() {
    let server = Server::start(&[]);
    let mut stream = server.connect();
    stream.write_all(&handshake(5, NextState::Login)).unwrap();
    stream
        .write_all(&encode_frame(
            0x00,
            &PayloadWriter::new().string("S04Probe").into_bytes(),
        ))
        .unwrap();
    let reply = read_frames(&mut stream, 1);
    assert_eq!(reply.frames[0].id, packets::LOGIN_DISCONNECT_ID);
    assert!(string_payload(&reply.frames[0]).contains("does not accept players yet"));
    assert!(reply.closed);
}

#[test]
fn legacy_ping_gets_the_vanilla_reply() {
    let server = Server::start(&[]);
    let mut stream = server.connect();
    stream.write_all(&[0xfe, 0x01]).unwrap();
    let mut reply = Vec::new();
    stream.read_to_end(&mut reply).unwrap();
    let expected =
        ferrite_protocol::legacy::encode_legacy_status("A Minecraft Server", 0, 20, true);
    assert_eq!(reply, expected);
    // Prefix captured from the vanilla stand: kick byte, 37 UTF-16 units, "§1".
    assert_eq!(&reply[..7], &[0xff, 0x00, 0x25, 0x00, 0xa7, 0x00, 0x31]);
}

/// Sends `parts` with pauses between them and reads the reply to the end.
fn legacy_reply(server: &Server, parts: &[&[u8]]) -> Vec<u8> {
    let mut stream = server.connect();
    for (index, part) in parts.iter().enumerate() {
        if index > 0 {
            thread::sleep(Duration::from_millis(100));
        }
        stream.write_all(part).unwrap();
    }
    let mut reply = Vec::new();
    stream
        .read_to_end(&mut reply)
        .expect("orderly close, not RST");
    reply
}

#[test]
fn legacy_ping_does_not_depend_on_tcp_splits() {
    use ferrite_protocol::legacy::encode_legacy_status;
    let server = Server::start(&[]);
    let extended = encode_legacy_status("A Minecraft Server", 0, 20, true);
    let bare = encode_legacy_status("A Minecraft Server", 0, 20, false);

    // FE and 01 in separate segments: still the 1.4+ reply (vanilla answers
    // the bare form here and then resets the connection).
    assert_eq!(legacy_reply(&server, &[&[0xfe], &[0x01]]), extended);
    // FE alone: the bare reply after the client goes quiet.
    assert_eq!(legacy_reply(&server, &[&[0xfe]]), bare);

    // A 1.6 request split mid-way; the reply comes after FA and the rest of
    // the request is drained, so the client gets FIN, not RST.
    let mut request = vec![0xfe, 0x01, 0xfa, 0x00, 0x0b];
    request.extend("MC|PingHost".encode_utf16().flat_map(u16::to_be_bytes));
    request.extend_from_slice(&[0x00, 0x19, 78, 0x00, 0x09]);
    request.extend("127.0.0.1".encode_utf16().flat_map(u16::to_be_bytes));
    request.extend_from_slice(&25565i32.to_be_bytes());
    let (head, tail) = request.split_at(4);
    assert_eq!(legacy_reply(&server, &[head, tail]), extended);
}

#[test]
fn handshake_whose_length_starts_with_fe_is_a_frame() {
    let server = Server::start(&[]);
    // A 254-byte Handshake: its VarInt length is FE 01, like a legacy ping.
    let bytes = Handshake {
        protocol_version: 5,
        server_address: "x".repeat(247),
        server_port: 25565,
        next_state: NextState::Status,
    }
    .encode();
    assert_eq!(&bytes[..3], &[0xfe, 0x01, 0x00]);
    for parts in [
        vec![bytes.clone()],
        vec![bytes[..1].to_vec(), bytes[1..].to_vec()],
    ] {
        let mut stream = server.connect();
        for part in parts {
            stream.write_all(&part).unwrap();
            thread::sleep(Duration::from_millis(50));
        }
        stream.write_all(&STATUS_REQUEST).unwrap();
        assert_status(&read_frames(&mut stream, 1).frames[0], VANILLA_STATUS);
    }
}

#[test]
fn malformed_input_closes_only_that_connection() {
    let server = Server::start(&[]);
    let bad_inputs: [&[u8]; 4] = [
        &[0x80, 0x80, 0x80, 0x80, 0x80, 0x01], // VarInt too long
        &[0x02, 0x05, 0x00],                   // unknown packet in Handshaking
        &[0x03, 0x00, 0x05, 0x09],             // truncated Handshake
        &encode_frame(
            0x00,
            &PayloadWriter::new()
                .varint(5)
                .string("h")
                .unsigned_short(1)
                .varint(3)
                .into_bytes(),
        ), // nextState=3
    ];
    for bytes in bad_inputs {
        let mut stream = server.connect();
        stream.write_all(bytes).unwrap();
        let reply = read_frames(&mut stream, usize::MAX);
        assert!(
            reply.frames.is_empty() && reply.closed,
            "input {bytes:02x?}"
        );
    }

    // The server still answers a normal status request.
    let mut stream = server.connect();
    stream
        .write_all(&[handshake(5, NextState::Status), STATUS_REQUEST.to_vec()].concat())
        .unwrap();
    assert_status(&read_frames(&mut stream, 1).frames[0], VANILLA_STATUS);
}

#[test]
fn motd_and_max_players_are_configurable() {
    let server = Server::start(&["--motd", "Ferrite <dev> server", "--max-players", "8"]);
    let mut stream = server.connect();
    stream
        .write_all(&[handshake(5, NextState::Status), STATUS_REQUEST.to_vec()].concat())
        .unwrap();
    assert_status(
        &read_frames(&mut stream, 1).frames[0],
        // Gson-style HTML-safe escaping: '<' and '>' become < and >.
        &format!(
            r#"{{"description":"Ferrite {b}u003cdev{b}u003e server","players":{{"max":8,"online":0}},"version":{{"name":"1.7.10","protocol":5}}}}"#,
            b = '\\'
        ),
    );
}
