//! D13: the world's clock and its scheduled block updates survive a
//! restart. The clock goes to players (Time Update) and to level.dat; the
//! updates go to chunk files as vanilla writes them (relative time, two
//! blocks into the neighbours at lower x and z).

mod common;

use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::path::Path;
use std::time::Duration;

use common::{PlayReader, Server, handshake, login_start, temp_world_dir};
use fastnbt::{ByteArray, IntArray, Value};
use ferrite_protocol::packets::{LOGIN_SUCCESS_ID, NextState};
use ferrite_protocol::play::{MAP_CHUNK_BULK_ID, PLAYER_POSITION_AND_LOOK_ID};
use flate2::Compression;
use flate2::read::{GzDecoder, ZlibDecoder};
use flate2::write::{GzEncoder, ZlibEncoder};

const RADIUS: i32 = 3;
const TIME: i64 = 1000;
const DAY_TIME: i64 = 5000;
const STONE: i32 = 1;
/// Updates in chunk (0, 0): (block, x, y, z, t, p). The first lies at x 15,
/// in the window of chunk (1, 0); the air one is due at once and goes.
const QUEUED: [(i32, i32, i32, i32, i32, i32); 4] = [
    (STONE, 15, 10, 3, 100_000, 0),
    (STONE, 5, 10, 5, 100_000, -1),
    (0, 6, 10, 6, 50, 0),
    // An unsupported Forge block must not be scheduled as air on either run.
    (3000, 8, 10, 8, 50, 3),
];

fn tile_ticks() -> Value {
    Value::List(
        QUEUED
            .iter()
            .map(|&(i, x, y, z, t, p)| {
                Value::Compound(HashMap::from([
                    ("i".into(), Value::Int(i)),
                    ("x".into(), Value::Int(x)),
                    ("y".into(), Value::Int(y)),
                    ("z".into(), Value::Int(z)),
                    ("t".into(), Value::Int(t)),
                    ("p".into(), Value::Int(p)),
                ]))
            })
            .collect(),
    )
}

fn chunk_nbt(x: i32, z: i32) -> Vec<u8> {
    let mut blocks = vec![0i8; 4096];
    blocks[..1024].fill(1); // stone up to y = 3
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
    let mut level = HashMap::from([
        ("xPos".into(), Value::Int(x)),
        ("zPos".into(), Value::Int(z)),
        ("TerrainPopulated".into(), Value::Byte(1)),
        ("LightPopulated".into(), Value::Byte(1)),
        (
            "HeightMap".into(),
            Value::IntArray(IntArray::new(vec![4; 256])),
        ),
        ("Sections".into(), Value::List(vec![section])),
        (
            "Biomes".into(),
            Value::ByteArray(ByteArray::new(vec![1; 256])),
        ),
    ]);
    if (x, z) == (0, 0) {
        level.insert("TileTicks".into(), tile_ticks());
    }
    fastnbt::to_bytes(&HashMap::from([("Level", Value::Compound(level))])).unwrap()
}

fn write_world(dir: &Path) {
    let level = fastnbt::to_bytes(&HashMap::from([(
        "Data",
        Value::Compound(HashMap::from([
            ("version".into(), Value::Int(19133)),
            ("SpawnX".into(), Value::Int(0)),
            ("SpawnY".into(), Value::Int(4)),
            ("SpawnZ".into(), Value::Int(0)),
            ("GameType".into(), Value::Int(2)), // no random spawn offset
            ("generatorName".into(), Value::String("flat".into())),
            ("Time".into(), Value::Long(TIME)),
            ("DayTime".into(), Value::Long(DAY_TIME)),
            ("RandomSeed".into(), Value::Long(42)),
            (
                "GameRules".into(),
                Value::Compound(HashMap::from([(
                    "doDaylightCycle".into(),
                    Value::String("true".into()),
                )])),
            ),
        ])),
    )]))
    .unwrap();
    fs::create_dir_all(dir.join("region")).unwrap();
    let mut gzip = GzEncoder::new(Vec::new(), Compression::default());
    gzip.write_all(&level).unwrap();
    fs::write(dir.join("level.dat"), gzip.finish().unwrap()).unwrap();
    // Every chunk lies in region (-1|0, -1|0); one file per region.
    let mut regions: HashMap<(i32, i32), Vec<u8>> = HashMap::new();
    for x in -RADIUS..=RADIUS {
        for z in -RADIUS..=RADIUS {
            let mut zlib = ZlibEncoder::new(Vec::new(), Compression::default());
            zlib.write_all(&chunk_nbt(x, z)).unwrap();
            let body = zlib.finish().unwrap();
            let file = regions
                .entry((x.div_euclid(32), z.div_euclid(32)))
                .or_insert_with(|| vec![0u8; 8192]);
            let start = file.len() / 4096;
            file.extend(((body.len() + 1) as u32).to_be_bytes());
            file.push(2);
            file.extend(&body);
            file.resize(file.len().div_ceil(4096) * 4096, 0);
            let sectors = file.len() / 4096 - start;
            let slot = (x.rem_euclid(32) + z.rem_euclid(32) * 32) as usize * 4;
            file[slot..slot + 4].copy_from_slice(&((start << 8 | sectors) as u32).to_be_bytes());
        }
    }
    for ((rx, rz), file) in regions {
        fs::write(dir.join("region").join(format!("r.{rx}.{rz}.mca")), file).unwrap();
    }
}

fn saved_level(dir: &Path) -> HashMap<String, Value> {
    let mut nbt = Vec::new();
    GzDecoder::new(&fs::read(dir.join("level.dat")).unwrap()[..])
        .read_to_end(&mut nbt)
        .unwrap();
    let mut root: HashMap<String, Value> = fastnbt::from_bytes(&nbt).unwrap();
    match root.remove("Data") {
        Some(Value::Compound(data)) => data,
        other => panic!("level.dat Data: {other:?}"),
    }
}

fn long(data: &HashMap<String, Value>, name: &str) -> i64 {
    match data.get(name) {
        Some(Value::Long(value)) => *value,
        other => panic!("{name}: {other:?}"),
    }
}

/// The `TileTicks` of a chunk file as (i, x, y, z, t, p); `None` without
/// the tag.
fn saved_ticks(dir: &Path, x: i32, z: i32) -> Option<Vec<[i32; 6]>> {
    let path = dir
        .join("region")
        .join(format!("r.{}.{}.mca", x.div_euclid(32), z.div_euclid(32)));
    let file = fs::read(path).unwrap();
    let slot = (x.rem_euclid(32) + z.rem_euclid(32) * 32) as usize * 4;
    let location = u32::from_be_bytes(file[slot..slot + 4].try_into().unwrap()) as usize;
    let start = (location >> 8) * 4096;
    let length = u32::from_be_bytes(file[start..start + 4].try_into().unwrap()) as usize;
    let mut nbt = Vec::new();
    ZlibDecoder::new(&file[start + 5..start + 4 + length])
        .read_to_end(&mut nbt)
        .unwrap();
    let root: HashMap<String, Value> = fastnbt::from_bytes(&nbt).unwrap();
    let Some(Value::Compound(level)) = root.get("Level") else {
        panic!("no Level");
    };
    let Value::List(list) = level.get("TileTicks")? else {
        panic!("TileTicks is not a list");
    };
    Some(
        list.iter()
            .map(|entry| {
                let Value::Compound(tag) = entry else {
                    panic!("entry is not a compound");
                };
                ["i", "x", "y", "z", "t", "p"].map(|name| match tag.get(name) {
                    Some(Value::Int(value)) => *value,
                    other => panic!("{name}: {other:?}"),
                })
            })
            .collect(),
    )
}

/// Joins, returns the first Time Update (world age, time of day) and the
/// session once the player is placed.
fn join(server: &Server) -> ((i64, i64), PlayReader) {
    let mut stream = server.connect();
    stream
        .write_all(&[handshake(5, NextState::Login), login_start("Clock")].concat())
        .unwrap();
    let mut session = PlayReader::new(stream);
    assert_eq!(session.next().unwrap().id, LOGIN_SUCCESS_ID);
    let mut time = None;
    loop {
        let frame = session.next().expect("frames until the position");
        match frame.id {
            0x03 if time.is_none() => {
                let age = i64::from_be_bytes(frame.payload[..8].try_into().unwrap());
                let day = i64::from_be_bytes(frame.payload[8..16].try_into().unwrap());
                time = Some((age, day));
            }
            PLAYER_POSITION_AND_LOOK_ID => break,
            _ => {}
        }
    }
    (time.expect("Time Update before the position"), session)
}

/// Waits until the server has loaded and sent `wanted` in Map Chunk Bulk.
fn wait_for_chunk(session: &mut PlayReader, wanted: (i32, i32)) {
    loop {
        let frame = session.until(MAP_CHUNK_BULK_ID);
        let payload = &frame.payload;
        let count = i16::from_be_bytes([payload[0], payload[1]]) as usize;
        let length = i32::from_be_bytes(payload[2..6].try_into().unwrap()) as usize;
        let found = payload[7 + length..].chunks(12).take(count).any(|meta| {
            let x = i32::from_be_bytes(meta[0..4].try_into().unwrap());
            let z = i32::from_be_bytes(meta[4..8].try_into().unwrap());
            (x, z) == wanted
        });
        if found {
            return;
        }
    }
}

#[test]
fn clock_and_scheduled_updates_survive_restarts() {
    let dir = temp_world_dir();
    write_world(&dir);

    // Run 1: the clock goes on from level.dat.
    let server = Server::start_in(dir.clone(), &["--view-distance", "2"]);
    let ((age, day), session) = join(&server);
    assert!(age >= TIME, "world age {age}");
    assert_eq!(day - age, DAY_TIME - TIME, "time of day keeps its offset");
    // A Time Update every 20 ticks after that, 20 ticks apart.
    let mut session = session;
    let mut ages = Vec::new();
    while ages.len() < 2 {
        let frame = session.until(0x03);
        ages.push(i64::from_be_bytes(frame.payload[..8].try_into().unwrap()));
    }
    assert_eq!(ages[1] - ages[0], 20);
    // The player leaves: its chunks go, written with their updates.
    drop(session);
    server.expect_log("Clock left the game");
    std::thread::sleep(Duration::from_millis(500));
    let (_, dir) = server.stop_keeping_world();

    let level = saved_level(&dir);
    let (time1, day1) = (long(&level, "Time"), long(&level, "DayTime"));
    assert!(
        time1 > ages[1],
        "level.dat Time {time1} after age {}",
        ages[1]
    );
    assert_eq!(day1 - time1, DAY_TIME - TIME);
    assert!(
        dir.join("level.dat_old").exists(),
        "the previous level.dat is kept"
    );

    // Queue order (time, then priority), t relative to the save, the air
    // update gone; the one at x 15 also in the file of chunk (1, 0).
    let home = saved_ticks(&dir, 0, 0).expect("TileTicks in chunk (0, 0)");
    assert_eq!(home.len(), 3, "{home:?}");
    let t = home[0][4];
    assert!(
        t < 100_000 && t > 100_000 - (time1 - TIME) as i32 - 1,
        "t {t}"
    );
    assert_eq!(
        home,
        [
            [STONE, 5, 10, 5, t, -1],
            [STONE, 15, 10, 3, t, 0],
            [3000, 8, 10, 8, 50, 3]
        ]
    );
    assert_eq!(
        saved_ticks(&dir, 1, 0),
        Some(vec![[STONE, 15, 10, 3, t, 0]])
    );
    assert_eq!(saved_ticks(&dir, -1, 0), None);

    // Run 2: the clock goes on from where it stopped; the updates wait on.
    let server = Server::start_in(dir, &["--view-distance", "2"]);
    let ((age, day), mut session) = join(&server);
    assert!(age >= time1, "world age {age} after a restart at {time1}");
    assert_eq!(day - age, DAY_TIME - TIME);
    // A returning player gets the position before the chunks. Wait until
    // (0, 0) has loaded its TileTicks before leaving and saving them again.
    wait_for_chunk(&mut session, (0, 0));
    drop(session);
    server.expect_log("Clock left the game");
    std::thread::sleep(Duration::from_millis(500));
    let (_, dir) = server.stop_keeping_world();
    let home = saved_ticks(&dir, 0, 0).expect("TileTicks in chunk (0, 0)");
    let later = home[0][4];
    assert!(later < t, "t {later} after {t}");
    assert_eq!(
        home,
        [
            [STONE, 5, 10, 5, later, -1],
            [STONE, 15, 10, 3, later, 0],
            [3000, 8, 10, 8, 50, 3]
        ]
    );
    let _ = fs::remove_dir_all(dir);
}
