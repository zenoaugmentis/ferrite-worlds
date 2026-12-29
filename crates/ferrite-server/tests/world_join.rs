//! D08: a vanilla client's view of a stored world — Join Game and Spawn
//! Position from level.dat, the spawn position, and the chunks of the view
//! square in Map Chunk Bulk, on a synthetic Anvil world written by the test.

mod common;

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::Path;
use std::time::{Duration, Instant};

use common::{PlayReader, Server, handshake, login_start, temp_world_dir};
use fastnbt::{ByteArray, Value};
use ferrite_protocol::packets::{LOGIN_SUCCESS_ID, NextState};
use ferrite_protocol::play::{
    JOIN_GAME_ID, MAP_CHUNK_BULK_ID, PLAYER_POSITION_AND_LOOK_ID, SPAWN_POSITION_ID,
};
use ferrite_protocol::{PayloadReader, encode_frame};
use flate2::Compression;
use flate2::read::ZlibDecoder;
use flate2::write::{GzEncoder, ZlibEncoder};

const VIEW: i32 = 3;
/// Stored but TerrainPopulated = 0: only a supported generator can finish it.
const NOT_POPULATED: (i32, i32) = (2, 2);
/// Not stored at all.
const MISSING: (i32, i32) = (-3, -3);

/// Superflat column: bedrock, two dirt, grass; sky light 15 from y = 4 up.
fn flat_section() -> Value {
    let mut blocks = vec![0i8; 4096];
    blocks[..256].fill(7);
    blocks[256..768].fill(3);
    blocks[768..1024].fill(2);
    section(blocks)
}

/// Random opaque blocks and metadata: columns that zlib cannot shrink, to
/// fill socket buffers. The blocks neither emit nor pass light, so the
/// stored light (none in the section) is what the server computes and its
/// light checks find nothing to do (D13).
fn noisy_section(seed: u64) -> Value {
    // stone, dirt, cobblestone, planks, bedrock, ores, log, sponge, lapis,
    // sandstone, wool, gold block: 16 opaque blocks without light.
    const OPAQUE: [i8; 16] = [1, 3, 4, 5, 7, 14, 15, 16, 17, 19, 21, 22, 24, 35, 41, 42];
    let mut state = seed | 1;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 24) as u8
    };
    let blocks = (0..4096)
        .map(|_| OPAQUE[usize::from(next() & 15)])
        .collect();
    let data = (0..2048).map(|_| next() as i8).collect();
    section_with(blocks, data, vec![0; 2048])
}

fn section(blocks: Vec<i8>) -> Value {
    let mut sky = vec![0i8; 2048];
    sky[512..].fill(-1); // 0xff: two nibbles of 15
    section_with(blocks, vec![0; 2048], sky)
}

fn section_with(blocks: Vec<i8>, data: Vec<i8>, sky: Vec<i8>) -> Value {
    Value::Compound(HashMap::from([
        ("Y".into(), Value::Byte(0)),
        ("Blocks".into(), Value::ByteArray(ByteArray::new(blocks))),
        ("Data".into(), Value::ByteArray(ByteArray::new(data))),
        (
            "BlockLight".into(),
            Value::ByteArray(ByteArray::new(vec![0; 2048])),
        ),
        ("SkyLight".into(), Value::ByteArray(ByteArray::new(sky))),
    ]))
}

/// The same column in the protocol-5 network layout, built independently of
/// the server: blocks, metadata, block light, sky light, biomes.
fn expected_flat_column() -> Vec<u8> {
    let mut data = vec![0u8; 4096];
    data[..256].fill(7);
    data[256..768].fill(3);
    data[768..1024].fill(2);
    data.extend([0u8; 2048]); // metadata
    data.extend([0u8; 2048]); // block light
    let mut sky = [0u8; 2048];
    sky[512..].fill(0xff);
    data.extend(sky);
    data.extend([1u8; 256]); // plains
    data
}

fn chunk_nbt(x: i32, z: i32, populated: bool, noisy: bool) -> Vec<u8> {
    let section = if noisy {
        noisy_section(((x as u64) << 32) ^ z as u64 ^ 0x9e37_79b9)
    } else {
        flat_section()
    };
    let flag = |on: bool| Value::Byte(i8::from(on));
    fastnbt::to_bytes(&HashMap::from([(
        "Level",
        Value::Compound(HashMap::from([
            ("xPos".into(), Value::Int(x)),
            ("zPos".into(), Value::Int(z)),
            ("TerrainPopulated".into(), flag(populated)),
            ("LightPopulated".into(), flag(true)),
            ("Sections".into(), Value::List(vec![section])),
            (
                "Biomes".into(),
                Value::ByteArray(ByteArray::new(vec![1; 256])),
            ),
        ])),
    )]))
    .unwrap()
}

/// Writes level.dat and Anvil regions for chunks -4..=4 around (0, 0).
fn write_world(dir: &Path) {
    write_world_with(dir, 4, false);
}

/// Writes level.dat and Anvil regions for chunks -radius..=radius.
fn write_world_with(dir: &Path, radius: i32, noisy: bool) {
    write_fixture(dir, radius, noisy, "flat", MISSING);
}

fn write_fixture(dir: &Path, radius: i32, noisy: bool, generator: &str, missing: (i32, i32)) {
    let level = fastnbt::to_bytes(&HashMap::from([(
        "Data",
        Value::Compound(HashMap::from([
            ("version".into(), Value::Int(19133)),
            ("SpawnX".into(), Value::Int(0)),
            ("SpawnY".into(), Value::Int(4)),
            ("SpawnZ".into(), Value::Int(0)),
            // Adventure: vanilla adds no random offset, so the test is exact.
            ("GameType".into(), Value::Int(2)),
            ("generatorName".into(), Value::String(generator.into())),
            ("generatorVersion".into(), Value::Int(1)),
            ("RandomSeed".into(), Value::Long(0)),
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
    for x in -radius..=radius {
        for z in -radius..=radius {
            if (x, z) == missing {
                continue;
            }
            let mut zlib = ZlibEncoder::new(Vec::new(), Compression::default());
            zlib.write_all(&chunk_nbt(x, z, (x, z) != NOT_POPULATED, noisy))
                .unwrap();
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

struct Joined {
    join_game: Vec<u8>,
    spawn_position: Vec<u8>,
    position: Vec<u8>,
    /// Column coordinates per bulk, in arrival order.
    bulks: Vec<Vec<(i32, i32)>>,
    columns: HashMap<(i32, i32), Vec<u8>>,
    /// The open connection: dropping it makes the player leave.
    session: PlayReader,
}

fn join(server: &Server, name: &str, expected_columns: usize) -> Joined {
    read_view(server, name, expected_columns, None)
}

fn read_view(
    server: &Server,
    name: &str,
    expected_columns: usize,
    generated: Option<(i32, i32)>,
) -> Joined {
    let mut stream = server.connect();
    stream
        .write_all(&[handshake(5, NextState::Login), login_start(name)].concat())
        .unwrap();
    let mut session = PlayReader::new(stream);
    assert_eq!(session.next().unwrap().id, LOGIN_SUCCESS_ID);
    let join_game = session.until(JOIN_GAME_ID).payload;
    let spawn_position = session.until(SPAWN_POSITION_ID).payload;
    let position = session.until(PLAYER_POSITION_AND_LOOK_ID).payload;
    let mut bulks = Vec::new();
    let mut columns = HashMap::new();
    let deadline = Instant::now() + Duration::from_secs(90);
    while columns.len() < expected_columns {
        let bulk = session
            .until_deadline(MAP_CHUNK_BULK_ID, deadline)
            .unwrap_or_else(|| {
                let missing: Vec<_> = (-VIEW..=VIEW)
                    .flat_map(|x| (-VIEW..=VIEW).map(move |z| (x, z)))
                    .filter(|pos| !columns.contains_key(pos))
                    .collect();
                panic!(
                    "{name}: received {}/{expected_columns} columns; not received: {missing:?}",
                    columns.len()
                );
            });
        let mut reader = &bulk.payload[..];
        let count = i16::from_be_bytes([reader[0], reader[1]]) as usize;
        let length = i32::from_be_bytes(reader[2..6].try_into().unwrap()) as usize;
        assert_eq!(reader[6], 1, "Overworld bulk carries sky light");
        let mut inflated = Vec::new();
        std::io::Read::read_to_end(&mut ZlibDecoder::new(&reader[7..7 + length]), &mut inflated)
            .unwrap();
        reader = &reader[7 + length..];
        assert_eq!(reader.len(), count * 12);
        let mut offset = 0;
        let mut coords = Vec::new();
        for meta in reader.chunks(12) {
            let x = i32::from_be_bytes(meta[0..4].try_into().unwrap());
            let z = i32::from_be_bytes(meta[4..8].try_into().unwrap());
            let primary = u16::from_be_bytes([meta[8], meta[9]]);
            let add = u16::from_be_bytes([meta[10], meta[11]]);
            if Some((x, z)) == generated {
                assert!(primary.count_ones() > 1);
                assert_eq!(add, 0);
            } else {
                assert_eq!((primary, add), (1, 0), "one section, no Add");
            }
            let size = primary.count_ones() as usize * (4096 + 3 * 2048) + 256;
            columns.insert((x, z), inflated[offset..offset + size].to_vec());
            coords.push((x, z));
            offset += size;
        }
        assert_eq!(offset, inflated.len());
        bulks.push(coords);
    }
    Joined {
        join_game,
        spawn_position,
        position,
        bulks,
        columns,
        session,
    }
}

#[test]
fn client_gets_level_settings_spawn_and_view_square() {
    let dir = temp_world_dir();
    write_world(&dir);
    let server = Server::start_in(dir, &["--view-distance", "3"]);
    let expected: HashSet<(i32, i32)> = (-VIEW..=VIEW)
        .flat_map(|x| (-VIEW..=VIEW).map(move |z| (x, z)))
        .filter(|chunk| *chunk != NOT_POPULATED && *chunk != MISSING)
        .collect();
    let joined = join(&server, "Alex", expected.len());

    // Join Game: entity 0, survival (server default), Overworld, level type from level.dat.
    // Entity ID (Int) and game mode, then dimension, difficulty, max players.
    assert_eq!(&joined.join_game[..5], &[0, 0, 0, 0, 0]);
    assert_eq!(joined.join_game[5..8], [0, 1, 20]);
    let mut reader = PayloadReader::new(&joined.join_game[8..]);
    assert_eq!(reader.string(16).unwrap(), "flat");
    // Spawn Position is the world spawn from level.dat.
    assert_eq!(joined.spawn_position, [0, 0, 0, 0, 0, 0, 0, 4, 0, 0, 0, 0]);
    // Adventure world: no offset; feet on top of the grass at y = 4.
    let x = f64::from_be_bytes(joined.position[0..8].try_into().unwrap());
    let y = f64::from_be_bytes(joined.position[8..16].try_into().unwrap());
    let z = f64::from_be_bytes(joined.position[16..24].try_into().unwrap());
    assert_eq!((x, y, z), (0.5, 5.620000004768372, 0.5));

    // Exactly the view square minus the unpopulated and missing chunks.
    let received: HashSet<_> = joined.columns.keys().copied().collect();
    assert_eq!(received, expected);
    assert!(joined.bulks.iter().all(|bulk| bulk.len() <= 5));
    // Byte layout of every column equals the independently built one.
    let flat = expected_flat_column();
    assert!(joined.columns.values().all(|column| *column == flat));

    // Cold cache: everything but the spawn chunk read from disk.
    let line = server.expect_log("Sent 47 chunks to Alex");
    assert!(line.contains("1 from cache, 48 from disk"), "{line}");
    assert!(
        line.contains("skipped 1 not populated, 1 missing"),
        "{line}"
    );

    // Warm cache: a second player gets the same chunks from memory.
    let again = join(&server, "Steve", expected.len());
    assert_eq!(
        again.columns.keys().copied().collect::<HashSet<_>>(),
        expected
    );
    let line = server.expect_log("Sent 47 chunks to Steve");
    assert!(line.contains("49 from cache, 0 from disk"), "{line}");

    // D09: once nobody views them, chunks leave memory and are read again.
    // expect_log consumes unrelated lines. Await each disconnect before
    // closing the next socket so the two reader tasks cannot race.
    drop(joined.session);
    server.expect_log("Alex left the game");
    drop(again.session);
    server.expect_log("Steve left the game");
    let _ = join(&server, "Bob", expected.len());
    let line = server.expect_log("Sent 47 chunks to Bob");
    // The spawn column is requested while placing Bob, as for Alex.
    assert!(line.contains("1 from cache, 48 from disk"), "{line}");
}

#[test]
fn duplicate_login_kicks_a_session_that_stopped_reading() {
    const VIEW: i32 = 10;
    let dir = temp_world_dir();
    write_world_with(&dir, VIEW, true);
    let server = Server::start_in(dir, &["--view-distance", "10"]);

    // The first Alex logs in and stops reading. Incompressible columns fill
    // the socket buffers, the session blocks on a write and the world thread
    // fills its chunk queue.
    let mut stalled = server.connect();
    stalled
        .write_all(&[handshake(5, NextState::Login), login_start("Alex")].concat())
        .unwrap();
    server.expect_log("Alex[/");
    std::thread::sleep(Duration::from_secs(3));

    // The same name logs in again and gets the whole view square.
    let expected = (2 * VIEW + 1).pow(2) as usize - 2; // not populated, missing
    let again = join(&server, "Alex", expected);
    assert_eq!(again.columns.len(), expected);
    server.expect_log("Alex left the game");

    // The server closed the stalled connection: reading it reaches the end
    // instead of waiting for more data.
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut buffer = [0u8; 65536];
    loop {
        assert!(Instant::now() < deadline, "stalled session still open");
        match std::io::Read::read(&mut stalled, &mut buffer) {
            Ok(0) => break,
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::ConnectionReset => break,
            Err(error) if error.kind() == std::io::ErrorKind::ConnectionAborted => break,
            Err(error) => panic!("stalled session still open: {error}"),
        }
    }
}

#[test]
fn new_world_records_seed_but_missing_metadata_never_reseeds_regions() {
    use ferrite_server::world::WorldReader;
    let dir = temp_world_dir();
    fs::create_dir_all(&dir).unwrap();
    let open = || {
        WorldReader::open_server(dir.clone())
            .unwrap()
            .default_generator_seed()
    };
    assert_eq!(open(), Some(0));
    assert_eq!(open(), Some(0));
    fs::remove_file(dir.join("level.dat")).unwrap();
    fs::create_dir(dir.join("region")).unwrap();
    assert_eq!(open(), None);
    assert!(!dir.join("level.dat").exists());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn chunk_wait_has_a_deadline_even_with_keep_alive_traffic() {
    use std::net::{TcpListener, TcpStream};
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let stream = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (mut peer, _) = listener.accept().unwrap();
    let packet = encode_frame(0x00, &[1, 2, 3, 4]);
    peer.write_all(&packet).unwrap();
    let mut session = PlayReader::new(stream);
    let deadline = Instant::now() + Duration::from_millis(100);
    assert!(
        session
            .until_deadline(MAP_CHUNK_BULK_ID, deadline)
            .is_none()
    );
    assert!(session.stream.read_timeout().unwrap().is_none());
    peer.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    let mut reply = vec![0; packet.len()];
    std::io::Read::read_exact(&mut peer, &mut reply).unwrap();
    assert_eq!(reply, packet);
}

#[test]
fn generated_spawn_reaches_the_client_after_lighting_and_survives_stop() {
    use ferrite_server::world::{Dimension, WorldReader};

    let dir = temp_world_dir();
    write_fixture(&dir, 4, false, "default", (0, 0));
    let server = Server::start_in(dir, &["--view-distance", "3", "--io-threads", "2"]);
    // The spawn column is generated before the view is requested, so
    // lighting must wait for the surrounding stored columns to arrive.
    let joined = read_view(&server, "D12Probe", 49, Some((0, 0)));
    let packet = &joined.columns[&(0, 0)];
    assert_eq!(
        packet[0], 7,
        "bedrock at the bottom of the generated column"
    );
    assert_eq!(joined.columns[&NOT_POPULATED][768], 2);
    let (_, dir) = server.stop_keeping_world();
    let world = WorldReader::open(&dir).unwrap();
    let (x, z) = NOT_POPULATED;
    let completed = world
        .read_chunk(Dimension::Overworld, x, z)
        .unwrap()
        .unwrap();
    assert!(completed.ready_for_client());
    assert_eq!(completed.block_id(0, 3, 0), 2);
    assert_eq!(completed.block_id(0, 32, 0), 0);
    let saved = world
        .read_chunk(Dimension::Overworld, 0, 0)
        .unwrap()
        .unwrap();
    assert!(saved.ready_for_client());
    assert_eq!(&packet[packet.len() - 256..], &saved.biomes());
    for y in 0..16 {
        for z in 0..16 {
            for x in 0..16 {
                let index = (y * 256 + z * 16 + x) as usize;
                assert_eq!(u16::from(packet[index]), saved.block(x, y, z).unwrap().id);
            }
        }
    }
    drop(world);
    fs::remove_dir_all(dir).unwrap();
}
#[ignore]
#[test]
fn empty_world_view_ten() {
    const VIEW: i32 = 10;
    let dir = temp_world_dir();
    // Negative radius writes no stored chunks: the whole view is generated.
    write_fixture(&dir, -1, false, "default", (0, 0));
    let mut server = Server::start_in(dir, &["--view-distance", "10", "--io-threads", "4"]);
    let mut stream = server.connect();
    // Generation of 441 columns can take minutes; keep the socket open and
    // answer keep-alives (session.until does) while the server works.
    stream
        .set_read_timeout(Some(Duration::from_secs(600)))
        .unwrap();
    stream
        .write_all(&[handshake(5, NextState::Login), login_start("D12Probe")].concat())
        .unwrap();
    let mut session = PlayReader::new(stream);
    assert_eq!(session.next().unwrap().id, LOGIN_SUCCESS_ID);
    session.until(JOIN_GAME_ID);
    session.until(SPAWN_POSITION_ID);
    session.until(PLAYER_POSITION_AND_LOOK_ID);
    let expected = (2 * VIEW + 1).pow(2) as usize; // 441
    let mut received = HashSet::new();
    // Generation of 441 columns can take minutes. Answer keep-alives and
    // read bulks frame by frame until the view square is complete, bounded
    // by a wall-clock deadline so a stall fails instead of hanging forever.
    let deadline = Instant::now() + Duration::from_secs(600);
    while received.len() < expected {
        assert!(
            Instant::now() < deadline,
            "view square incomplete after 600s: received {} of {expected}",
            received.len()
        );
        let Some(bulk) = session.next_within(Duration::from_secs(1)) else {
            continue;
        };
        if bulk.id == 0x00 && bulk.payload.len() == 4 {
            session
                .stream
                .write_all(&encode_frame(0x00, &bulk.payload))
                .unwrap();
            continue;
        }
        assert_ne!(bulk.id, 0x40, "server disconnected");
        if bulk.id != MAP_CHUNK_BULK_ID {
            continue;
        }
        if received.is_empty() {
            let started = Instant::now();
            server.command("save-all");
            server.expect_log("Saved the world");
            println!("save-all during generation: {:?}", started.elapsed());
        }
        let mut reader = &bulk.payload[..];
        let count = i16::from_be_bytes([reader[0], reader[1]]) as usize;
        let length = i32::from_be_bytes(reader[2..6].try_into().unwrap()) as usize;
        reader = &reader[7 + length..];
        assert_eq!(reader.len(), count * 12);
        for meta in reader.chunks(12) {
            let x = i32::from_be_bytes(meta[0..4].try_into().unwrap());
            let z = i32::from_be_bytes(meta[4..8].try_into().unwrap());
            received.insert((x, z));
        }
    }
    assert_eq!(received.len(), expected);
    for &(x, z) in &[(VIEW, VIEW), (VIEW, -VIEW), (-VIEW, VIEW), (-VIEW, -VIEW)] {
        assert!(received.contains(&(x, z)), "missing corner ({x}, {z})");
    }
    // Stationary: every received chunk lies within the view square.
    assert!(
        received
            .iter()
            .all(|&(x, z)| x.abs() <= VIEW && z.abs() <= VIEW)
    );
}
#[ignore]
#[test]
fn stop_during_generation() {
    let dir = temp_world_dir();
    // Negative radius writes no stored chunks: the whole view is generated.
    write_fixture(&dir, -1, false, "default", (0, 0));
    let mut server = Server::start_in(dir, &["--view-distance", "10", "--io-threads", "1"]);
    let mut stream = server.connect();
    stream
        .set_read_timeout(Some(Duration::from_secs(600)))
        .unwrap();
    stream
        .write_all(&[handshake(5, NextState::Login), login_start("D12Probe")].concat())
        .unwrap();
    let mut session = PlayReader::new(stream);
    assert_eq!(session.next().unwrap().id, LOGIN_SUCCESS_ID);
    session.until(JOIN_GAME_ID);
    session.until(SPAWN_POSITION_ID);
    // The player is placed and the view request queued; do not wait for the
    // whole view square. Give the generation queue a moment to fill, then
    // measure save-all and stop against the acknowledgment, not the view.
    session.until(PLAYER_POSITION_AND_LOOK_ID);
    std::thread::sleep(Duration::from_millis(500));
    let save_started = Instant::now();
    server.command("save-all");
    server.expect_log("Saved the world");
    let save_elapsed = save_started.elapsed();
    println!("save-all under generation: {save_elapsed:?}");
    let stop_started = Instant::now();
    let (status, _log) = server.stop_with_status();
    let stop_elapsed = stop_started.elapsed();
    println!("stop under generation: {stop_elapsed:?}");
    assert!(status.success(), "server exit status {status}");
}
