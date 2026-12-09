//! D10: blocks changed by a client reach the other client, are saved with
//! the chunk (unknown tags kept) and survive restarts; players come back
//! where they left.

mod common;

use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::path::Path;
use std::time::{Duration, Instant};

use common::{PlayReader, Server, handshake, login_start, temp_world_dir};
use fastnbt::{ByteArray, Value};
use ferrite_protocol::encode_frame;
use ferrite_protocol::interact::{
    BLOCK_CHANGE_ID, BLOCK_PLACEMENT_ID, CREATIVE_INVENTORY_ACTION_ID, MULTI_BLOCK_CHANGE_ID,
    PLAYER_DIGGING_ID,
};
use ferrite_protocol::packets::{LOGIN_SUCCESS_ID, NextState};
use ferrite_protocol::play::{
    DISCONNECT_ID, MAP_CHUNK_BULK_ID, PLAYER_POSITION_AND_LOOK_ID, PLAYER_POSITION_ID,
};
use flate2::Compression;
use flate2::read::{GzDecoder, ZlibDecoder};
use flate2::write::{GzEncoder, ZlibEncoder};

const RADIUS: i32 = 3;
const PLANKS: u16 = 5;
/// Planks on the floor: one in chunk (0, 0), one across the border in (-1, 0).
const NEAR: (i32, i32, i32) = (2, 4, 0);
const ACROSS: (i32, i32, i32) = (-1, 4, 0);
const CHEST: u16 = 54;
/// Two chests side by side in chunk (0, 0), each with its tile entity.
const BROKEN_CHEST: (i32, i32, i32) = (3, 4, 3);
const KEPT_CHEST: (i32, i32, i32) = (4, 4, 3);

fn chest_tile((x, y, z): (i32, i32, i32)) -> Value {
    Value::Compound(HashMap::from([
        ("id".into(), Value::String("Chest".into())),
        ("x".into(), Value::Int(x)),
        ("y".into(), Value::Int(y)),
        ("z".into(), Value::Int(z)),
        ("Items".into(), Value::List(vec![])),
        ("ModTile".into(), Value::Int(x)),
    ]))
}

fn chunk_nbt(x: i32, z: i32) -> Vec<u8> {
    let mut blocks = vec![0i8; 4096];
    blocks[..1024].fill(1); // stone up to y = 3
    for (bx, by, bz) in [NEAR, ACROSS] {
        if (bx.div_euclid(16), bz.div_euclid(16)) == (x, z) {
            blocks[(by * 256 + bz.rem_euclid(16) * 16 + bx.rem_euclid(16)) as usize] = PLANKS as i8;
        }
    }
    let mut tiles = Vec::new();
    if (x, z) == (0, 0) {
        for at @ (bx, by, bz) in [BROKEN_CHEST, KEPT_CHEST] {
            blocks[(by * 256 + bz * 16 + bx) as usize] = CHEST as i8;
            tiles.push(chest_tile(at));
        }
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
        // A tag only a mod knows.
        ("ModSection".into(), Value::Int(x * 100 + z)),
    ]));
    let entity = Value::Compound(HashMap::from([
        ("id".into(), Value::String("Item".into())),
        (
            "Pos".into(),
            Value::List(vec![
                Value::Double(1.0),
                Value::Double(4.0),
                Value::Double(1.0),
            ]),
        ),
    ]));
    fastnbt::to_bytes(&HashMap::from([
        (
            "Level",
            Value::Compound(HashMap::from([
                ("xPos".into(), Value::Int(x)),
                ("zPos".into(), Value::Int(z)),
                ("TerrainPopulated".into(), Value::Byte(1)),
                ("LightPopulated".into(), Value::Byte(1)),
                ("LastUpdate".into(), Value::Long(1381)),
                (
                    "HeightMap".into(),
                    Value::IntArray(fastnbt::IntArray::new(vec![4; 256])),
                ),
                ("Sections".into(), Value::List(vec![section])),
                ("Entities".into(), Value::List(vec![entity])),
                ("TileEntities".into(), Value::List(tiles)),
                (
                    "ModLevel".into(),
                    Value::Compound(HashMap::from([("energy".into(), Value::Long(-7))])),
                ),
                (
                    "Biomes".into(),
                    Value::ByteArray(ByteArray::new(vec![1; 256])),
                ),
            ])),
        ),
        ("ForgeData", Value::String("kept".into())),
    ]))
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
            // Adventure in level.dat: no random spawn offset.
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

/// The chunk's NBT as the server left it on disk.
fn saved_chunk(dir: &Path, x: i32, z: i32) -> HashMap<String, Value> {
    let path = dir
        .join("region")
        .join(format!("r.{}.{}.mca", x.div_euclid(32), z.div_euclid(32)));
    let file = fs::read(path).unwrap();
    let slot = (x.rem_euclid(32) + z.rem_euclid(32) * 32) as usize * 4;
    let location = u32::from_be_bytes(file[slot..slot + 4].try_into().unwrap()) as usize;
    let start = (location >> 8) * 4096;
    let length = u32::from_be_bytes(file[start..start + 4].try_into().unwrap()) as usize;
    assert_eq!(file[start + 4], 2, "zlib");
    let mut nbt = Vec::new();
    ZlibDecoder::new(&file[start + 5..start + 4 + length])
        .read_to_end(&mut nbt)
        .unwrap();
    fastnbt::from_bytes(&nbt).unwrap()
}

/// A scripted client that records block changes and the blocks of the
/// columns it receives.
struct Bot {
    session: PlayReader,
    /// Every block the server sent, last value wins.
    blocks: HashMap<(i32, i32, i32), (u16, u8)>,
    /// Block changes in order of arrival.
    changes: Vec<((i32, i32, i32), u16, u8)>,
}

impl Bot {
    fn join(server: &Server, name: &str) -> (Self, (f64, f64, f64)) {
        let mut stream = server.connect();
        stream
            .write_all(&[handshake(5, NextState::Login), login_start(name)].concat())
            .unwrap();
        let mut session = PlayReader::new(stream);
        assert_eq!(session.next().unwrap().id, LOGIN_SUCCESS_ID);
        let mut bot = Self {
            session,
            blocks: HashMap::new(),
            changes: Vec::new(),
        };
        let at = bot.read(Duration::from_secs(5)).expect("spawn position");
        bot.send(PLAYER_POSITION_ID, &position(at));
        (bot, at)
    }

    fn send(&mut self, id: i32, payload: &[u8]) {
        self.session
            .stream
            .write_all(&encode_frame(id, payload))
            .unwrap();
    }

    /// Reads for up to `wait`; returns the first teleport.
    fn read(&mut self, wait: Duration) -> Option<(f64, f64, f64)> {
        let deadline = Instant::now() + wait;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let frame = self.session.next_within(left)?;
            let p = &frame.payload;
            match frame.id {
                PLAYER_POSITION_AND_LOOK_ID => {
                    let f = |at: usize| f64::from_be_bytes(p[at..at + 8].try_into().unwrap());
                    return Some((f(0), f(8) - f64::from(1.62_f32), f(16)));
                }
                MAP_CHUNK_BULK_ID => self.bulk(p),
                BLOCK_CHANGE_ID => {
                    let x = i32::from_be_bytes(p[0..4].try_into().unwrap());
                    let z = i32::from_be_bytes(p[5..9].try_into().unwrap());
                    // Block IDs here stay below 128: a one-byte VarInt.
                    let change = ((x, i32::from(p[4]), z), u16::from(p[9]), p[10]);
                    self.blocks.insert(change.0, (change.1, change.2));
                    self.changes.push(change);
                }
                MULTI_BLOCK_CHANGE_ID => {
                    let cx = i32::from_be_bytes(p[0..4].try_into().unwrap());
                    let cz = i32::from_be_bytes(p[4..8].try_into().unwrap());
                    let count = i16::from_be_bytes([p[8], p[9]]) as usize;
                    for record in p[14..].chunks(4).take(count) {
                        let at = u16::from_be_bytes([record[0], record[1]]);
                        let block = u16::from_be_bytes([record[2], record[3]]);
                        let pos = (
                            cx * 16 + i32::from(at >> 12),
                            i32::from(at & 0xff),
                            cz * 16 + i32::from(at >> 8 & 15),
                        );
                        let change = (pos, block >> 4, (block & 15) as u8);
                        self.blocks.insert(pos, (change.1, change.2));
                        self.changes.push(change);
                    }
                }
                DISCONNECT_ID => panic!("kicked: {:?}", String::from_utf8_lossy(p)),
                0x00 => {
                    let payload = p.to_vec();
                    self.send(0x00, &payload);
                }
                _ => {}
            }
        }
    }

    /// Takes the blocks of section 0 of every column in a Map Chunk Bulk.
    fn bulk(&mut self, p: &[u8]) {
        let count = i16::from_be_bytes([p[0], p[1]]) as usize;
        let length = i32::from_be_bytes(p[2..6].try_into().unwrap()) as usize;
        let mut data = Vec::new();
        ZlibDecoder::new(&p[7..7 + length])
            .read_to_end(&mut data)
            .unwrap();
        let mut offset = 0;
        for meta in p[7 + length..].chunks(12).take(count) {
            let x = i32::from_be_bytes(meta[0..4].try_into().unwrap());
            let z = i32::from_be_bytes(meta[4..8].try_into().unwrap());
            let primary = u16::from_be_bytes([meta[8], meta[9]]);
            assert_eq!(meta[10..12], [0, 0], "no Add arrays here");
            let sections = primary.count_ones() as usize;
            let column = &data[offset..offset + sections * 10240 + 256];
            if primary & 1 != 0 {
                for i in 0..4096 {
                    let at = (
                        x * 16 + (i % 16) as i32,
                        (i / 256) as i32,
                        z * 16 + (i / 16 % 16) as i32,
                    );
                    let nibble = (column[sections * 4096 + i / 2] >> (4 * (i % 2))) & 15;
                    self.blocks.insert(at, (u16::from(column[i]), nibble));
                }
            }
            offset += column.len();
        }
    }

    #[track_caller]
    fn wait_for(&mut self, at: (i32, i32, i32), block: (u16, u8), wait: Duration) {
        let deadline = Instant::now() + wait;
        while self.blocks.get(&at) != Some(&block) {
            assert!(
                Instant::now() < deadline,
                "{at:?} is {:?}, not {block:?}",
                self.blocks.get(&at)
            );
            let _ = self.read(Duration::from_millis(50));
        }
    }

    fn dig(&mut self, status: u8, (x, y, z): (i32, i32, i32), face: u8) {
        let mut payload = vec![status];
        payload.extend(x.to_be_bytes());
        payload.push(y as u8);
        payload.extend(z.to_be_bytes());
        payload.push(face);
        self.send(PLAYER_DIGGING_ID, &payload);
    }
}

fn position((x, y, z): (f64, f64, f64)) -> Vec<u8> {
    let mut payload = Vec::new();
    for value in [x, y, y + 1.62, z] {
        payload.extend(value.to_be_bytes());
    }
    payload.push(1);
    payload
}

fn start(dir: &Path, mode: &str) -> Server {
    Server::start_in(
        dir.to_owned(),
        &["--view-distance", "2", "--gamemode", mode],
    )
}

#[test]
fn changes_reach_both_clients_and_survive_restarts() {
    let dir = temp_world_dir();
    write_world(&dir);

    // Run 1, survival: Alex breaks both planks by hand; Bob watches.
    let mut server = start(&dir, "0");
    let (mut alex, spawn) = Bot::join(&server, "Alex");
    assert_eq!(spawn, (0.5, 4.0, 0.5));
    let (mut bob, _) = Bot::join(&server, "Bob");
    alex.wait_for(NEAR, (PLANKS, 0), Duration::from_secs(5));
    alex.wait_for(ACROSS, (PLANKS, 0), Duration::from_secs(5));
    bob.wait_for(ACROSS, (PLANKS, 0), Duration::from_secs(5));

    // Finished at once: far too early for planks by hand (60 ticks). The
    // block comes back to Alex, then breaks when its time is up.
    let started = Instant::now();
    alex.dig(0, NEAR, 4);
    alex.dig(2, NEAR, 4);
    alex.wait_for(NEAR, (0, 0), Duration::from_secs(5));
    let took = started.elapsed();
    assert!(took >= Duration::from_millis(2700), "broken after {took:?}");
    assert_eq!(
        alex.changes.first().map(|c| (c.0, c.1)),
        Some((NEAR, PLANKS))
    );
    bob.wait_for(NEAR, (0, 0), Duration::from_secs(2));

    // Finished after 2.2 s (≥ 42 ticks): broken at once, across the
    // chunk border.
    alex.dig(0, ACROSS, 5);
    let _ = alex.read(Duration::from_millis(2200));
    alex.dig(2, ACROSS, 5);
    alex.wait_for(ACROSS, (0, 0), Duration::from_millis(500));
    bob.wait_for(ACROSS, (0, 0), Duration::from_secs(2));

    // Alex steps aside; two saves in a row, then a stop that saves again.
    let aside = (0.5, 4.0, 2.5);
    alex.send(PLAYER_POSITION_ID, &position((0.5, 4.0, 1.5)));
    alex.send(PLAYER_POSITION_ID, &position(aside));
    let _ = alex.read(Duration::from_millis(300));
    server.command("save-all");
    server.expect_log("Saved the world");
    server.command("save-all");
    server.expect_log("Saved the world");
    drop((alex, bob));
    let (_, dir) = server.stop_keeping_world();

    // Run 2, creative: Alex is back where he stood; he places birch planks
    // where the first planks were; Bob sees it.
    let server = start(&dir, "1");
    let (mut alex, back) = Bot::join(&server, "Alex");
    assert_eq!(back, aside);
    let (mut bob, bob_back) = Bot::join(&server, "Bob");
    assert_eq!(bob_back, spawn);
    for bot in [&mut alex, &mut bob] {
        bot.wait_for(NEAR, (0, 0), Duration::from_secs(5));
        bot.wait_for(ACROSS, (0, 0), Duration::from_secs(5));
    }
    // Window slot 36 (hotbar 0): planks, damage 2.
    let mut creative = 36_i16.to_be_bytes().to_vec();
    creative.extend([0, 5, 64, 0, 2, 0xff, 0xff]);
    alex.send(CREATIVE_INVENTORY_ACTION_ID, &creative);
    // Clicked the floor's top under NEAR.
    let mut place = 2_i32.to_be_bytes().to_vec();
    place.push(3);
    place.extend(0_i32.to_be_bytes());
    place.push(1);
    place.extend([0, 5, 64, 0, 2, 0xff, 0xff, 8, 16, 8]);
    alex.send(BLOCK_PLACEMENT_ID, &place);
    alex.wait_for(NEAR, (PLANKS, 2), Duration::from_secs(2));
    bob.wait_for(NEAR, (PLANKS, 2), Duration::from_secs(2));
    // A chest breaks at once in creative; its tile entity goes with it.
    alex.dig(0, BROKEN_CHEST, 1);
    bob.wait_for(BROKEN_CHEST, (0, 0), Duration::from_secs(2));
    drop((alex, bob));
    let (_, dir) = server.stop_keeping_world();

    // Run 3: both clients get the changed chunks from disk.
    let server = start(&dir, "0");
    let (mut alex, _) = Bot::join(&server, "Alex");
    let (mut bob, _) = Bot::join(&server, "Bob");
    for bot in [&mut alex, &mut bob] {
        bot.wait_for(NEAR, (PLANKS, 2), Duration::from_secs(5));
        bot.wait_for(ACROSS, (0, 0), Duration::from_secs(5));
        assert!(
            bot.changes.is_empty(),
            "came with the chunks, not as changes"
        );
    }
    drop((alex, bob));
    let (_, dir) = server.stop_keeping_world();

    // On disk: the changes, the recomputed height map and every tag the
    // server does not know.
    let root = saved_chunk(&dir, 0, 0);
    assert_eq!(root.get("ForgeData"), Some(&Value::String("kept".into())));
    let Some(Value::Compound(level)) = root.get("Level") else {
        panic!("no Level")
    };
    assert_eq!(
        level.get("ModLevel"),
        Some(&Value::Compound(HashMap::from([(
            "energy".into(),
            Value::Long(-7)
        )])))
    );
    assert_eq!(level.get("LastUpdate"), Some(&Value::Long(1381)));
    assert!(matches!(level.get("Entities"), Some(Value::List(e)) if e.len() == 1));
    // Only the broken chest's tile entity is gone; the other keeps all tags.
    assert_eq!(
        level.get("TileEntities"),
        Some(&Value::List(vec![chest_tile(KEPT_CHEST)]))
    );
    let Some(Value::IntArray(heights)) = level.get("HeightMap") else {
        panic!("no HeightMap")
    };
    assert_eq!(heights[2], 5); // NEAR's column: planks on top again
    assert_eq!(heights[1], 4);
    let Some(Value::List(sections)) = level.get("Sections") else {
        panic!("no Sections")
    };
    let Value::Compound(section) = &sections[0] else {
        panic!()
    };
    assert_eq!(section.get("ModSection"), Some(&Value::Int(0)));
    let Some(Value::ByteArray(blocks)) = section.get("Blocks") else {
        panic!()
    };
    assert_eq!(blocks[4 * 256 + 2] as u16, PLANKS);
    let across = saved_chunk(&dir, -1, 0);
    let Some(Value::Compound(level)) = across.get("Level") else {
        panic!()
    };
    let Some(Value::List(sections)) = level.get("Sections") else {
        panic!()
    };
    let Value::Compound(section) = &sections[0] else {
        panic!()
    };
    let Some(Value::ByteArray(blocks)) = section.get("Blocks") else {
        panic!()
    };
    assert_eq!(blocks[4 * 256 + 15], 0);
    assert_eq!(section.get("ModSection"), Some(&Value::Int(-100)));

    // Player files, read back as vanilla would.
    let uuid = ferrite_uuid("Alex");
    let file = fs::read(dir.join("playerdata").join(format!("{uuid}.dat"))).unwrap();
    let mut nbt = Vec::new();
    GzDecoder::new(file.as_slice())
        .read_to_end(&mut nbt)
        .unwrap();
    let player: HashMap<String, Value> = fastnbt::from_bytes(&nbt).unwrap();
    assert_eq!(
        player.get("Pos"),
        Some(&Value::List(vec![
            Value::Double(0.5),
            Value::Double(4.0),
            Value::Double(2.5)
        ]))
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn failed_save_is_reported_and_written_again() {
    let dir = temp_world_dir();
    write_world(&dir);
    let mut server = start(&dir, "1");
    let (mut alex, _) = Bot::join(&server, "Alex");
    alex.wait_for(NEAR, (PLANKS, 0), Duration::from_secs(5));
    // Every chunk of the view is read before the region file goes: a read
    // still under way would fail too (on a slow machine it did).
    let sent = server.expect_log("Sent ");
    assert!(sent.contains(" 0 failed"), "{sent}");
    server.command("setblock 2 4 0 stone");
    server.expect_log("Block placed");

    // The region file turns into a directory: writing it fails everywhere.
    let region = dir.join("region").join("r.0.0.mca");
    let original = fs::read(&region).unwrap();
    fs::remove_file(&region).unwrap();
    fs::create_dir(&region).unwrap();
    server.command("save-all");
    server.expect_log("Saving chunk (0, 0) failed");
    let line = server.expect_log("Saving");
    assert!(line.starts_with("Saving failed"), "{line}");

    // The disk is back; the next save writes the change, unchanged since.
    fs::remove_dir(&region).unwrap();
    fs::write(&region, original).unwrap();
    server.command("save-all");
    server.expect_log("Saved the world");
    drop(alex);
    let (log, dir) = server.stop_keeping_world();
    assert!(!log.iter().any(|line| line.contains("failed:")), "{log:?}");

    let root = saved_chunk(&dir, 0, 0);
    let Some(Value::Compound(level)) = root.get("Level") else {
        panic!("no Level")
    };
    let Some(Value::List(sections)) = level.get("Sections") else {
        panic!("no Sections")
    };
    let Value::Compound(section) = &sections[0] else {
        panic!()
    };
    let Some(Value::ByteArray(blocks)) = section.get("Blocks") else {
        panic!()
    };
    assert_eq!(blocks[4 * 256 + 2], 1); // stone
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn failed_last_save_fails_the_exit() {
    let dir = temp_world_dir();
    write_world(&dir);
    let mut server = start(&dir, "1");
    let (mut alex, _) = Bot::join(&server, "Alex");
    alex.wait_for(NEAR, (PLANKS, 0), Duration::from_secs(5));
    let sent = server.expect_log("Sent ");
    assert!(sent.contains(" 0 failed"), "{sent}");
    server.command("setblock 2 4 0 stone");
    server.expect_log("Block placed");

    // The region file turns into a directory: the save on `stop` fails.
    let region = dir.join("region").join("r.0.0.mca");
    fs::remove_file(&region).unwrap();
    fs::create_dir(&region).unwrap();
    let (status, log, dir) = server.stop_with_status_keeping_world();
    let said = |needle: &str| log.iter().any(|line| line.contains(needle));
    assert!(said("Saving chunk (0, 0) failed"), "{log:?}");
    assert!(said("Some changes could not be saved"), "{log:?}");
    // The players are still let go before the server exits.
    assert!(said("Server stopped."), "{log:?}");
    assert!(!status.success(), "exit status {status}");
    // The client was told the server closed, then the connection ended.
    let mut reason = None;
    while let Some(frame) = alex.session.next() {
        if frame.id == DISCONNECT_ID {
            reason = Some(String::from_utf8_lossy(&frame.payload).into_owned());
        }
    }
    assert!(
        reason
            .as_deref()
            .is_some_and(|r| r.contains("Server closed")),
        "{reason:?}"
    );
    let _ = fs::remove_dir_all(&dir);
}

/// The player file of `name`, as vanilla reads it.
fn player_file(dir: &Path, name: &str) -> HashMap<String, Value> {
    let path = dir
        .join("playerdata")
        .join(format!("{}.dat", ferrite_uuid(name)));
    let mut nbt = Vec::new();
    GzDecoder::new(fs::read(path).unwrap().as_slice())
        .read_to_end(&mut nbt)
        .unwrap();
    fastnbt::from_bytes(&nbt).unwrap()
}

fn pos((x, y, z): (f64, f64, f64)) -> Option<Value> {
    Some(Value::List(vec![
        Value::Double(x),
        Value::Double(y),
        Value::Double(z),
    ]))
}

#[test]
fn player_who_left_unsaved_is_written_later() {
    let dir = temp_world_dir();
    write_world(&dir);
    let mut server = start(&dir, "1");
    let (mut alex, spawn) = Bot::join(&server, "Alex");
    assert_eq!(spawn, (0.5, 4.0, 0.5));
    let aside = (0.5, 4.0, 2.5);
    // Moves count once the floor is on the client.
    alex.wait_for(NEAR, (PLANKS, 0), Duration::from_secs(5));
    alex.send(PLAYER_POSITION_ID, &position((0.5, 4.0, 1.5)));
    alex.send(PLAYER_POSITION_ID, &position(aside));
    let _ = alex.read(Duration::from_millis(300));

    // A file where the player directory should be: no player file can be
    // written.
    let players = dir.join("playerdata");
    let _ = fs::remove_dir_all(&players);
    fs::write(&players, b"in the way").unwrap();
    drop(alex);
    // The connection reports the leave; the world thread then saves.
    server.expect_log("Alex left the game");
    server.expect_log("Saving player Alex failed");
    server.command("save-all");
    server.expect_log("Saving player Alex failed");
    let line = server.expect_log("Saving");
    assert!(line.starts_with("Saving failed"), "{line}");

    // Back before it was written: from the unsaved data, not the spawn.
    let (alex, back) = Bot::join(&server, "Alex");
    assert_eq!(back, aside);
    drop(alex);
    server.expect_log("Alex left the game");
    server.expect_log("Saving player Alex failed");

    fs::remove_file(&players).unwrap();
    server.command("save-all");
    server.expect_log("Saved the world");
    let (log, dir) = server.stop_keeping_world();
    assert!(!log.iter().any(|line| line.contains("failed:")), "{log:?}");
    assert_eq!(player_file(&dir, "Alex").get("Pos").cloned(), pos(aside));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn unreadable_player_file_is_never_overwritten() {
    let dir = temp_world_dir();
    write_world(&dir);
    let players = dir.join("playerdata");
    fs::create_dir_all(&players).unwrap();
    let file = players.join(format!("{}.dat", ferrite_uuid("Alex")));
    fs::write(&file, b"not gzip at all").unwrap();

    let mut server = start(&dir, "1");
    let (mut alex, spawn) = Bot::join(&server, "Alex");
    server.expect_log("Failed to load player data for Alex");
    assert_eq!(spawn, (0.5, 4.0, 0.5), "started afresh, as vanilla");
    let aside = (0.5, 4.0, 2.5);
    // Moves count once the floor is on the client.
    alex.wait_for(NEAR, (PLANKS, 0), Duration::from_secs(5));
    alex.send(PLAYER_POSITION_ID, &position((0.5, 4.0, 1.5)));
    alex.send(PLAYER_POSITION_ID, &position(aside));
    let _ = alex.read(Duration::from_millis(300));
    server.command("save-all");
    server.expect_log("Saving player Alex failed: its file could not be read");
    let line = server.expect_log("Saving");
    assert!(line.starts_with("Saving failed"), "{line}");
    assert_eq!(fs::read(&file).unwrap(), b"not gzip at all");

    // The file reads again (the disk recovered): its tags stay, with the
    // position of the session.
    let mut nbt = HashMap::new();
    nbt.insert("Health".to_owned(), Value::Short(7));
    nbt.insert("ModTag".to_owned(), Value::Int(42));
    nbt.insert("Pos".to_owned(), pos((9.5, 4.0, 9.5)).unwrap());
    let mut gzip = GzEncoder::new(Vec::new(), Compression::default());
    gzip.write_all(&fastnbt::to_bytes(&nbt).unwrap()).unwrap();
    fs::write(&file, gzip.finish().unwrap()).unwrap();
    server.command("save-all");
    server.expect_log("Saved the world");
    drop(alex);
    let (_, dir) = server.stop_keeping_world();
    let player = player_file(&dir, "Alex");
    assert_eq!(player.get("Health"), Some(&Value::Short(7)));
    assert_eq!(player.get("ModTag"), Some(&Value::Int(42)));
    assert_eq!(player.get("Pos").cloned(), pos(aside));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn adventure_players_change_nothing() {
    let dir = temp_world_dir();
    write_world(&dir);
    let server = start(&dir, "2");
    let (mut alex, _) = Bot::join(&server, "Alex");
    alex.wait_for(NEAR, (PLANKS, 0), Duration::from_secs(5));
    alex.dig(0, NEAR, 4);
    let _ = alex.read(Duration::from_millis(3500));
    alex.dig(2, NEAR, 4);
    let _ = alex.read(Duration::from_millis(500));
    assert_eq!(alex.blocks.get(&NEAR), Some(&(PLANKS, 0)));
    drop(alex);
    let (_, dir) = server.stop_keeping_world();
    let root = saved_chunk(&dir, 0, 0);
    let Some(Value::Compound(level)) = root.get("Level") else {
        panic!()
    };
    // Never changed, so never rewritten: the stored height map is as written.
    assert!(matches!(level.get("HeightMap"), Some(Value::IntArray(h)) if h[2] == 4));
    let _ = fs::remove_dir_all(&dir);
}

/// The offline UUID the server names player files by.
fn ferrite_uuid(name: &str) -> String {
    use md5::{Digest, Md5};
    let mut bytes: [u8; 16] = Md5::digest(format!("OfflinePlayer:{name}").as_bytes()).into();
    bytes[6] = (bytes[6] & 0x0f) | 0x30;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    )
}
