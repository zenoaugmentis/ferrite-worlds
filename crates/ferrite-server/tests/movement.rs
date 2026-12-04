//! D09: movement at the edge of loaded chunks, against a synthetic flat
//! world: walls, falls, a delayed spawn chunk, a delayed neighbour chunk,
//! two players side by side, and chunks unloaded behind a walking player.

mod common;

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::Path;
use std::time::{Duration, Instant};

use common::{PlayReader, Server, handshake, login_start, temp_world_dir};
use fastnbt::{ByteArray, Value};
use ferrite_protocol::encode_frame;
use ferrite_protocol::packets::{LOGIN_SUCCESS_ID, NextState};
use ferrite_protocol::play::{
    CHUNK_DATA_ID, DISCONNECT_ID, MAP_CHUNK_BULK_ID, PLAYER_POSITION_AND_LOOK_ID,
    PLAYER_POSITION_ID,
};
use flate2::Compression;
use flate2::write::{GzEncoder, ZlibEncoder};

/// Chunks -RADIUS..=RADIUS exist; the floor's top is y = 4.
const RADIUS: i32 = 4;
/// A stone block standing on the floor.
const WALL: (i32, i32, i32) = (3, 4, 0);
/// How long the tests wait to be sure no correction comes.
const QUIET: Duration = Duration::from_millis(400);

fn chunk_nbt(x: i32, z: i32) -> Vec<u8> {
    let mut blocks = vec![0i8; 4096];
    blocks[..256].fill(7); // bedrock
    blocks[256..1024].fill(1); // stone up to y = 3
    if (x, z) == (WALL.0 >> 4, WALL.2 >> 4) {
        let (bx, by, bz) = (WALL.0 & 15, WALL.1, WALL.2 & 15);
        blocks[(by * 256 + bz * 16 + bx) as usize] = 1;
    }
    let mut sky = vec![0i8; 2048];
    sky[512..].fill(-1);
    let section = Value::Compound(HashMap::from([
        ("Y".into(), Value::Byte(0)),
        ("Blocks".into(), Value::ByteArray(ByteArray::new(blocks))),
        (
            "Data".into(),
            Value::ByteArray(ByteArray::new(vec![0; 2048])),
        ),
        (
            "BlockLight".into(),
            Value::ByteArray(ByteArray::new(vec![0; 2048])),
        ),
        ("SkyLight".into(), Value::ByteArray(ByteArray::new(sky))),
    ]));
    fastnbt::to_bytes(&HashMap::from([(
        "Level",
        Value::Compound(HashMap::from([
            ("xPos".into(), Value::Int(x)),
            ("zPos".into(), Value::Int(z)),
            ("TerrainPopulated".into(), Value::Byte(1)),
            ("LightPopulated".into(), Value::Byte(1)),
            ("Sections".into(), Value::List(vec![section])),
            (
                "Biomes".into(),
                Value::ByteArray(ByteArray::new(vec![1; 256])),
            ),
        ])),
    )]))
    .unwrap()
}

fn write_world(dir: &Path) {
    let level = fastnbt::to_bytes(&HashMap::from([(
        "Data",
        Value::Compound(HashMap::from([
            ("version".into(), Value::Int(19133)),
            ("SpawnX".into(), Value::Int(0)),
            ("SpawnY".into(), Value::Int(4)),
            ("SpawnZ".into(), Value::Int(0)),
            // Adventure: no random spawn offset, and movement is checked
            // as in survival.
            ("GameType".into(), Value::Int(2)),
            ("generatorName".into(), Value::String("flat".into())),
            ("hardcore".into(), Value::Byte(0)),
        ])),
    )]))
    .unwrap();
    fs::create_dir_all(dir.join("region")).unwrap();
    let mut gzip = GzEncoder::new(Vec::new(), Compression::default());
    gzip.write_all(&level).unwrap();
    fs::write(dir.join("level.dat"), gzip.finish().unwrap()).unwrap();

    // Region coordinates → (chunk x, chunk z, zlib-compressed NBT).
    type Regions = HashMap<(i32, i32), Vec<(i32, i32, Vec<u8>)>>;
    let mut regions = Regions::new();
    for x in -RADIUS..=RADIUS {
        for z in -RADIUS..=RADIUS {
            let mut zlib = ZlibEncoder::new(Vec::new(), Compression::default());
            zlib.write_all(&chunk_nbt(x, z)).unwrap();
            regions
                .entry((x.div_euclid(32), z.div_euclid(32)))
                .or_default()
                .push((x, z, zlib.finish().unwrap()));
        }
    }
    for ((rx, rz), chunks) in regions {
        let mut file = vec![0u8; 8192];
        for (x, z, body) in chunks {
            let start = file.len() / 4096;
            file.extend(((body.len() + 1) as u32).to_be_bytes());
            file.push(2);
            file.extend(&body);
            file.resize(file.len().div_ceil(4096) * 4096, 0);
            let sectors = file.len() / 4096 - start;
            let slot = (x.rem_euclid(32) + z.rem_euclid(32) * 32) as usize * 4;
            file[slot..slot + 4].copy_from_slice(&((start << 8 | sectors) as u32).to_be_bytes());
        }
        fs::write(dir.join("region").join(format!("r.{rx}.{rz}.mca")), file).unwrap();
    }
}

fn start(extra: &[&str]) -> Server {
    let dir = temp_world_dir();
    write_world(&dir);
    let mut args = vec!["--view-distance", "3"];
    args.extend(extra);
    Server::start_in(dir, &args)
}

/// A scripted client: sends positions like the vanilla client and watches
/// what the server sends back.
struct Bot {
    session: PlayReader,
    /// Columns the client has, as bulks and unloads left them.
    columns: HashSet<(i32, i32)>,
    unloaded: Vec<(i32, i32)>,
}

/// Feet position from a S→C Player Position And Look (Y is the eyes).
fn teleport_target(payload: &[u8]) -> (f64, f64, f64) {
    let f = |at: usize| f64::from_be_bytes(payload[at..at + 8].try_into().unwrap());
    (f(0), f(8) - f64::from(1.62_f32), f(16))
}

impl Bot {
    /// Logs in without waiting for the position.
    fn connect(server: &Server, name: &str) -> Self {
        let mut stream = server.connect();
        stream
            .write_all(&[handshake(5, NextState::Login), login_start(name)].concat())
            .unwrap();
        let mut session = PlayReader::new(stream);
        assert_eq!(session.next().unwrap().id, LOGIN_SUCCESS_ID);
        Self {
            session,
            columns: HashSet::new(),
            unloaded: Vec::new(),
        }
    }

    /// Logs in, takes the first position and confirms it.
    fn join(server: &Server, name: &str) -> (Self, (f64, f64, f64)) {
        let mut bot = Self::connect(server, name);
        let at = bot
            .teleport(Duration::from_secs(5))
            .expect("spawn position");
        bot.send(at, true);
        (bot, at)
    }

    fn send(&mut self, (x, y, z): (f64, f64, f64), on_ground: bool) {
        let mut payload = Vec::new();
        for value in [x, y, y + 1.62, z] {
            payload.extend(value.to_be_bytes());
        }
        payload.push(u8::from(on_ground));
        self.session
            .stream
            .write_all(&encode_frame(PLAYER_POSITION_ID, &payload))
            .unwrap();
    }

    /// Reads for up to `wait`; returns the first teleport, keeping track of
    /// chunks on the way.
    fn teleport(&mut self, wait: Duration) -> Option<(f64, f64, f64)> {
        let deadline = Instant::now() + wait;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let frame = self.session.next_within(left)?;
            match frame.id {
                PLAYER_POSITION_AND_LOOK_ID => return Some(teleport_target(&frame.payload)),
                MAP_CHUNK_BULK_ID => {
                    let p = &frame.payload;
                    let count = i16::from_be_bytes([p[0], p[1]]) as usize;
                    let length = i32::from_be_bytes(p[2..6].try_into().unwrap()) as usize;
                    for meta in p[7 + length..].chunks(12).take(count) {
                        let x = i32::from_be_bytes(meta[0..4].try_into().unwrap());
                        let z = i32::from_be_bytes(meta[4..8].try_into().unwrap());
                        self.columns.insert((x, z));
                    }
                }
                CHUNK_DATA_ID => {
                    let p = &frame.payload;
                    let x = i32::from_be_bytes(p[0..4].try_into().unwrap());
                    let z = i32::from_be_bytes(p[4..8].try_into().unwrap());
                    if p[8] == 1 && p[9..11] == [0, 0] {
                        self.columns.remove(&(x, z));
                        self.unloaded.push((x, z));
                    }
                }
                DISCONNECT_ID => panic!("kicked: {:?}", String::from_utf8_lossy(&frame.payload)),
                0x00 => {
                    self.session
                        .stream
                        .write_all(&encode_frame(0x00, &frame.payload))
                        .unwrap();
                }
                _ => {}
            }
        }
    }

    /// Moves and expects no correction.
    fn walk(&mut self, at: (f64, f64, f64), on_ground: bool) {
        self.send(at, on_ground);
        if let Some(back) = self.teleport(Duration::from_millis(60)) {
            panic!("moved to {at:?}, corrected to {back:?}");
        }
    }

    fn quiet(&mut self) {
        if let Some(back) = self.teleport(QUIET) {
            panic!("unexpected correction to {back:?}");
        }
    }

    fn wait_for_column(&mut self, column: (i32, i32), wait: Duration) {
        let deadline = Instant::now() + wait;
        while !self.columns.contains(&column) {
            assert!(Instant::now() < deadline, "column {column:?} not sent");
            let _ = self.teleport(Duration::from_millis(50));
        }
    }
}

#[test]
fn wall_stops_and_corrects_like_vanilla() {
    let server = start(&[]);
    let (mut alex, spawn) = Bot::join(&server, "Alex");
    assert_eq!(spawn, (0.5, 4.0, 0.5));
    alex.wait_for_column((0, 0), Duration::from_secs(5));
    // Walking up to the wall: the client stops half its float width short
    // of x = 3 (S09: 466.69999998807907 before a wall at 467).
    let stop = 3.0 - f64::from(0.6_f32 / 2.0);
    let mut x: f64 = 0.5;
    while x < stop {
        x = (x + 0.25).min(stop);
        alex.walk((x, 4.0, 0.5), true);
    }
    alex.quiet();
    // Through the wall: moved wrongly, back to the last checked position.
    alex.send((3.6, 4.0, 0.5), true);
    let back = alex.teleport(Duration::from_secs(2)).expect("a correction");
    assert_eq!(back, (stop, 4.0, 0.5));
    server.expect_log("Alex moved wrongly!");
    // A jump: up 1.25 and down onto the floor is accepted.
    alex.send(back, true);
    for y in [4.42, 4.76, 5.0, 5.17, 5.25, 5.17, 5.0, 4.76, 4.42, 4.0] {
        alex.walk((2.0, y, 0.5), y == 4.0);
    }
    alex.quiet();
}

#[test]
fn falls_deal_vanilla_damage_and_flying_kicks() {
    let mut server = start(&[]);
    let (mut alex, _) = Bot::join(&server, "Alex");
    alex.wait_for_column((0, 0), Duration::from_secs(5));
    // S09: 3, 4 and 8 blocks deal 0, 1 and 5. As in vanilla, the move that
    // lands is not added to the fall distance: 0.5 less is logged.
    for (height, damage) in [(3.0, 0), (4.0, 1), (8.0, 5)] {
        server.command(&format!("tp Alex 0.5 {:.1} 5.5", 4.0 + height));
        let at = alex.teleport(Duration::from_secs(2)).expect("tp");
        assert_eq!(at, (0.5, 4.0 + height, 5.5));
        alex.send(at, false);
        let mut y = at.1;
        while y > 4.0 {
            y = (y - 0.5_f64).max(4.0);
            alex.walk((0.5, y, 5.5), y == 4.0);
        }
        let line = server.expect_log("Alex fell");
        assert!(
            line.contains(&format!("fell {:.3} blocks: {damage} damage", height - 0.5)),
            "{line}"
        );
    }
    // Hovering 1 block above the floor's reach for 81 packets kicks.
    server.command("tp Alex 0.5 7.0 5.5");
    let at = alex.teleport(Duration::from_secs(2)).expect("tp");
    alex.send(at, false);
    for _ in 0..81 {
        alex.send(at, false);
    }
    let frame = alex.session.until(DISCONNECT_ID);
    let reason = String::from_utf8_lossy(&frame.payload).into_owned();
    assert!(
        reason.contains("Flying is not enabled on this server"),
        "{reason}"
    );
}

#[test]
fn delayed_neighbour_chunk_holds_the_player_until_it_arrives() {
    let server = start(&["--debug-chunk-delay", "2500@1,0"]);
    let (mut alex, _) = Bot::join(&server, "Alex");
    alex.wait_for_column((0, 0), Duration::from_secs(5));
    assert!(!alex.columns.contains(&(1, 0)));
    // Up to the chunk border, then close enough to need chunk (1, 0).
    // Along z first: the wall stands at x = 3 on the spawn row.
    alex.walk((0.5, 4.0, 5.5), true);
    for x in 1..=15 {
        alex.walk((f64::from(x) + 0.5, 4.0, 5.5), true);
    }
    alex.send((15.8, 4.0, 5.5), true);
    let back = alex.teleport(Duration::from_secs(2)).expect("held");
    assert_eq!(back, (15.5, 4.0, 5.5));
    server.expect_log("Alex held at (15.5, 4.0, 5.5): chunk (1, 0) is not ready");
    // The client keeps moving without confirming: ignored, and the
    // teleport is repeated about every second.
    alex.send((16.5, 4.0, 5.5), true);
    let again = alex.teleport(Duration::from_secs(3)).expect("resent");
    assert_eq!(again, back);
    alex.wait_for_column((1, 0), Duration::from_secs(5));
    alex.send(back, true);
    alex.walk((16.5, 4.0, 5.5), true);
    alex.walk((18.5, 4.0, 5.5), true);
    alex.quiet();
}

#[test]
fn delayed_spawn_chunk_places_the_player_after_it_loads() {
    let server = start(&["--debug-chunk-delay", "2000@0,0"]);
    let started = Instant::now();
    let mut alex = Bot::connect(&server, "Alex");
    // A client that moves before it is placed changes nothing.
    alex.send((40.0, 90.0, 40.0), false);
    let spawn = alex.teleport(Duration::from_secs(6)).expect("placed");
    assert!(started.elapsed() >= Duration::from_millis(1900));
    assert_eq!(spawn, (0.5, 4.0, 0.5));
    alex.send(spawn, true);
    alex.wait_for_column((0, 0), Duration::from_secs(5));
    alex.walk((2.0, 4.0, 0.5), true);
    alex.quiet();
}

#[test]
fn two_players_side_by_side_and_unloads_behind_a_walker() {
    let server = start(&[]);
    let (mut alex, _) = Bot::join(&server, "Alex");
    let (mut steve, _) = Bot::join(&server, "Steve");
    for bot in [&mut alex, &mut steve] {
        bot.wait_for_column((0, 0), Duration::from_secs(5));
    }
    alex.walk((0.5, 4.0, 2.5), true);
    steve.walk((1.5, 4.0, 2.5), true);
    // Alex walks east into chunk 2; the view square follows after 8 blocks.
    let mut x: f64 = 0.5;
    while x < 40.5 {
        x += 1.0;
        alex.walk((x, 4.0, 2.5), true);
        steve.walk((1.5, 4.0, 2.5 + (x / 40.0)), true);
    }
    alex.quiet();
    steve.quiet();
    // Centre chunk 2: columns x = -3 and -2 left the view.
    let expected: HashSet<(i32, i32)> = (-3..=-2)
        .flat_map(|cx| (-3..=3).map(move |cz| (cx, cz)))
        .collect();
    assert_eq!(
        alex.unloaded.iter().copied().collect::<HashSet<_>>(),
        expected
    );
    assert!(steve.unloaded.is_empty());
}
