//! D05: offline login to Play over real TCP, compared with the vanilla 1.7.10
//! stand (S04/S07 and the D05 capture in docs/D05.md).

mod common;

use std::io::Write;
use std::thread;
use std::time::Duration;

use common::{PlayReader, Server, handshake, login_start, read_frames, string_payload};
use ferrite_protocol::PayloadReader;
use ferrite_protocol::packets::{
    LOGIN_DISCONNECT_ID, LOGIN_SUCCESS_ID, NextState, SERVER_FULL, STATUS_RESPONSE_ID,
};
use ferrite_protocol::play::{
    DISCONNECT_ID, JOIN_GAME_ID, PLAYER_POSITION_AND_LOOK_ID, SPAWN_POSITION_ID,
};

/// Logs `name` in and returns the session after Login Success.
fn login(server: &Server, name: &str) -> (PlayReader, String) {
    let mut stream = server.connect();
    stream
        .write_all(&[handshake(5, NextState::Login), login_start(name)].concat())
        .unwrap();
    let mut session = PlayReader::new(stream);
    let success = session.next().expect("Login Success");
    assert_eq!(success.id, LOGIN_SUCCESS_ID);
    let mut reader = PayloadReader::new(&success.payload);
    let uuid = reader.string(36).unwrap().to_owned();
    assert_eq!(reader.string(16).unwrap(), name);
    reader.finish().unwrap();
    (session, uuid)
}

fn online_players(server: &Server) -> String {
    let mut stream = server.connect();
    stream
        .write_all(&[handshake(5, NextState::Status), vec![0x01, 0x00]].concat())
        .unwrap();
    let reply = read_frames(&mut stream, 1);
    assert_eq!(reply.frames[0].id, STATUS_RESPONSE_ID);
    let json = string_payload(&reply.frames[0]);
    let start = json.find("\"players\":").unwrap();
    json[start..json[start..].find('}').unwrap() + start + 1].to_owned()
}

#[test]
fn offline_login_reaches_play_like_vanilla() {
    let server = Server::start(&[]);
    let (mut session, uuid) = login(&server, "S07Probe");
    // Offline UUID v3 of "OfflinePlayer:S07Probe", hyphenated as in vanilla.
    assert_eq!(uuid.len(), 36);
    assert_eq!(&uuid[14..15], "3");

    // Same order as vanilla: Join Game first, then spawn, the clock (a
    // new world's: age and time of day 0) and position.
    let join = session.next().unwrap();
    assert_eq!(join.id, JOIN_GAME_ID);
    assert_eq!(join.payload[..4], 0i32.to_be_bytes(), "first entity id");
    assert_eq!(session.next().unwrap().id, SPAWN_POSITION_ID);
    let time = session.next().unwrap();
    assert_eq!(time.id, 0x03, "Time Update");
    assert_eq!(time.payload.len(), 16);
    let position = session.next().unwrap();
    assert_eq!(position.id, PLAYER_POSITION_AND_LOOK_ID);
    assert_eq!(position.payload.len() + 1, 34);
    server.expect_log("S07Probe joined the game");
    assert_eq!(
        online_players(&server),
        r#""players":{"max":20,"online":1}"#
    );

    // Vanilla sends Keep Alive about every 2 s; answer it and stay connected.
    let keep_alive = session.until(0x00);
    assert_eq!(keep_alive.payload.len(), 4);
    session
        .stream
        .write_all(&ferrite_protocol::encode_frame(0x00, &keep_alive.payload))
        .unwrap();

    drop(session);
    server.expect_log("S07Probe left the game");
    assert_eq!(
        online_players(&server),
        r#""players":{"max":20,"online":0}"#
    );
}

#[test]
fn slow_debug_chunk_generation_still_reaches_play_and_keepalive() {
    // Every chunk is delayed 2500 ms, past the 2 s heartbeat, so the login
    // must survive slow world generation and still deliver the play sequence
    // and a Keep Alive. The socket read timeout is widened to 25 s so the
    // slow debug generation does not trip the default 5 s timeout.
    let server = Server::start(&["--debug-chunk-delay", "2500"]);
    let mut stream = server.connect();
    stream
        .set_read_timeout(Some(Duration::from_secs(25)))
        .unwrap();
    stream
        .write_all(&[handshake(5, NextState::Login), login_start("SlowProbe")].concat())
        .unwrap();
    let mut session = PlayReader::new(stream);
    let success = session.next().expect("Login Success");
    assert_eq!(success.id, LOGIN_SUCCESS_ID);
    let join = session.next().unwrap();
    assert_eq!(join.id, JOIN_GAME_ID);
    assert_eq!(session.next().unwrap().id, SPAWN_POSITION_ID);
    let time = session.next().unwrap();
    assert_eq!(time.id, 0x03, "Time Update");
    assert_eq!(time.payload.len(), 16);
    let position = session.next().unwrap();
    assert_eq!(position.id, PLAYER_POSITION_AND_LOOK_ID);
    assert_eq!(position.payload.len() + 1, 34);
    // Keep Alive still arrives and is answered, keeping the session alive.
    let keep_alive = session.until(0x00);
    assert_eq!(keep_alive.payload.len(), 4);
    session
        .stream
        .write_all(&ferrite_protocol::encode_frame(0x00, &keep_alive.payload))
        .unwrap();
    drop(session);
    server.expect_log("SlowProbe left the game");
}
#[test]
fn reconnect_after_leaving_and_duplicate_login() {
    let server = Server::start(&[]);
    let (mut first, uuid) = login(&server, "ReProbe");
    first.until(PLAYER_POSITION_AND_LOOK_ID);
    drop(first);
    server.expect_log("ReProbe left the game");

    // Same player again after a clean leave: same UUID, next entity id.
    let (mut second, again) = login(&server, "ReProbe");
    assert_eq!(again, uuid);
    let join = second.next().unwrap();
    assert_eq!(join.payload[..4], 1i32.to_be_bytes());
    second.until(PLAYER_POSITION_AND_LOOK_ID);

    // And once more while still online: the older session is kicked.
    let (mut third, _) = login(&server, "ReProbe");
    let kick = second.until(DISCONNECT_ID);
    assert_eq!(
        string_payload(&kick),
        "\"You logged in from another location\""
    );
    assert!(second.next().is_none(), "kicked session is closed");
    third.until(PLAYER_POSITION_AND_LOOK_ID);
    thread::sleep(Duration::from_millis(200));
    assert_eq!(
        online_players(&server),
        r#""players":{"max":20,"online":1}"#
    );
}

#[test]
fn full_server_and_empty_name_are_refused() {
    let server = Server::start(&["--max-players", "1"]);
    let (mut alex, _) = login(&server, "Alex");
    alex.until(PLAYER_POSITION_AND_LOOK_ID);

    let mut stream = server.connect();
    stream
        .write_all(&[handshake(5, NextState::Login), login_start("Steve")].concat())
        .unwrap();
    let reply = read_frames(&mut stream, 1);
    assert_eq!(reply.frames[0].id, LOGIN_DISCONNECT_ID);
    assert_eq!(
        string_payload(&reply.frames[0]),
        format!("\"{SERVER_FULL}\"")
    );
    assert!(reply.closed);

    // Vanilla closes the connection without a reason on an empty name.
    let mut stream = server.connect();
    stream
        .write_all(&[handshake(5, NextState::Login), login_start("")].concat())
        .unwrap();
    let reply = read_frames(&mut stream, usize::MAX);
    assert!(reply.frames.is_empty() && reply.closed);
}

#[test]
fn stop_disconnects_players_with_server_closed() {
    let server = Server::start(&[]);
    let (mut session, _) = login(&server, "Alex");
    session.until(PLAYER_POSITION_AND_LOOK_ID);
    let reader = thread::spawn(move || {
        let kick = session.until(DISCONNECT_ID);
        (string_payload(&kick), session.next().is_none())
    });
    let log = server.stop();
    let (reason, closed) = reader.join().unwrap();
    assert_eq!(reason, "\"Server closed\"");
    assert!(closed);
    assert!(
        log.iter().any(|line| line == "Alex left the game"),
        "{log:?}"
    );
    assert!(log.iter().any(|line| line == "Server stopped."), "{log:?}");
}
