mod game;
mod net;
mod players;

use std::env;
use std::ffi::OsString;
use std::fs;
use std::io::{self, BufRead};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Duration;

use ferrite_protocol::play::GameMode;
use ferrite_server::world::WorldReader;
use ferrite_server::world::loading::{ChunkDelay, ChunkLoader};
use ferrite_server::world::spawn::{DEFAULT_SPAWN_PROTECTION, MAX_SPAWN_PROTECTION};
use ferrite_server::world::tick::run_ticks;
use tokio::sync::watch;

const USAGE: &str = "Usage: ferrite-server --world-dir <path> [--bind <ip>] [--port <port>] \
                     [--motd <text>] [--max-players <n>] [--gamemode <0-2>] \
                     [--difficulty <0-3>] [--view-distance <3-15>] [--spawn-protection <n>] \
                     [--allow-flight <true|false>] [--debug-chunk-delay <ms>[@<cx>,<cz>]]... \
                     [--io-threads <1-16>] [--metrics <file>]";

/// Chunk I/O threads at most (D11).
const MAX_IO_THREADS: usize = 16;

/// On `stop`, how long players get to receive "Server closed".
const SHUTDOWN_GRACE: Duration = Duration::from_secs(2);

struct Options {
    world_dir: PathBuf,
    address: SocketAddr,
    info: net::ServerInfo,
    max_players: u32,
    game_mode: GameMode,
    difficulty: u8,
    view_distance: i32,
    spawn_protection: i32,
    allow_flight: bool,
    chunk_delays: Vec<ChunkDelay>,
    io_threads: usize,
    metrics: Option<PathBuf>,
}

fn main() -> ExitCode {
    let options = match parse_args(env::args_os().skip(1)) {
        Ok(options) => options,
        Err(message) => {
            eprintln!("ferrite-server: {message}\n{USAGE}");
            return ExitCode::FAILURE;
        }
    };

    if let Err(error) = run(options) {
        eprintln!("ferrite-server: {error}");
        return ExitCode::FAILURE;
    }

    ExitCode::SUCCESS
}

fn parse_args(mut args: impl Iterator<Item = OsString>) -> Result<Options, String> {
    let mut world_dir = None;
    let mut ip = IpAddr::V4(Ipv4Addr::LOCALHOST);
    let mut port: u16 = 25565;
    let mut info = net::ServerInfo {
        motd: "A Minecraft Server".into(),
    };
    let mut max_players = 20;
    // Defaults of vanilla 1.7.10 server.properties.
    let mut game_mode = GameMode::Survival;
    let mut difficulty = 1;
    let mut view_distance = 10;
    let mut spawn_protection = DEFAULT_SPAWN_PROTECTION;
    let mut allow_flight = false;
    let mut chunk_delays = Vec::new();
    let mut io_threads = 1;
    let mut metrics = None;

    while let Some(flag) = args.next() {
        let flag = flag
            .into_string()
            .map_err(|_| "arguments must be valid Unicode".to_owned())?;
        let value = args.next().ok_or(format!("{flag} needs a value"))?;
        if flag == "--world-dir" {
            if value.is_empty() {
                return Err("--world-dir must not be empty".into());
            }
            world_dir = Some(PathBuf::from(value));
            continue;
        }
        if flag == "--metrics" {
            if value.is_empty() {
                return Err("--metrics must not be empty".into());
            }
            metrics = Some(PathBuf::from(value));
            continue;
        }
        let text = value
            .into_string()
            .map_err(|_| format!("{flag} value must be valid Unicode"))?;
        match flag.as_str() {
            "--bind" => ip = text.parse().map_err(|_| "--bind needs an IP address")?,
            "--port" => port = text.parse().map_err(|_| "--port needs a number 0-65535")?,
            "--motd" => info.motd = text,
            "--max-players" => {
                max_players = text.parse().map_err(|_| "--max-players needs a number")?
            }
            "--gamemode" => {
                game_mode = match text.as_str() {
                    "0" | "survival" => GameMode::Survival,
                    "1" | "creative" => GameMode::Creative,
                    "2" | "adventure" => GameMode::Adventure,
                    _ => return Err("--gamemode needs 0-2 or survival, creative, adventure".into()),
                }
            }
            "--difficulty" => {
                difficulty = text
                    .parse()
                    .ok()
                    .filter(|value| *value <= 3)
                    .ok_or("--difficulty needs a number 0-3")?
            }
            // Vanilla clamps view-distance from server.properties to 3..=15.
            "--view-distance" => {
                view_distance = text
                    .parse::<i32>()
                    .map_err(|_| "--view-distance needs a number")?
                    .clamp(3, 15)
            }
            // Zero or negative turns protection off, as in vanilla.
            "--spawn-protection" => {
                spawn_protection = text
                    .parse()
                    .ok()
                    .filter(|value| *value <= MAX_SPAWN_PROTECTION)
                    .ok_or(format!(
                        "--spawn-protection needs a number up to {MAX_SPAWN_PROTECTION}"
                    ))?
            }
            "--allow-flight" => {
                allow_flight = match text.as_str() {
                    "true" => true,
                    "false" => false,
                    _ => return Err("--allow-flight needs true or false".into()),
                }
            }
            "--io-threads" => {
                io_threads = text
                    .parse()
                    .ok()
                    .filter(|threads| (1..=MAX_IO_THREADS).contains(threads))
                    .ok_or(format!("--io-threads needs a number 1-{MAX_IO_THREADS}"))?
            }
            "--debug-chunk-delay" => chunk_delays.push(
                parse_chunk_delay(&text)
                    .ok_or("--debug-chunk-delay needs <ms> or <ms>@<cx>,<cz>")?,
            ),
            _ => return Err(format!("unexpected argument {flag}")),
        }
    }

    let world_dir = world_dir.ok_or("--world-dir is required")?;
    Ok(Options {
        world_dir,
        address: SocketAddr::new(ip, port),
        info,
        max_players,
        game_mode,
        difficulty,
        view_distance,
        spawn_protection,
        allow_flight,
        chunk_delays,
        io_threads,
        metrics,
    })
}

/// `<ms>` delays every chunk, `<ms>@<cx>,<cz>` one column.
fn parse_chunk_delay(text: &str) -> Option<ChunkDelay> {
    let (ms, chunk) = match text.split_once('@') {
        Some((ms, at)) => {
            let (x, z) = at.split_once(',')?;
            (ms, Some((x.trim().parse().ok()?, z.trim().parse().ok()?)))
        }
        None => (text, None),
    };
    Some(ChunkDelay {
        delay: Duration::from_millis(ms.parse().ok()?),
        chunk,
    })
}

fn run(options: Options) -> io::Result<()> {
    const CHUNK_LOAD_CAPACITY: usize = 32;
    // Publishing a finished read is cheap; drain what the reader produced.
    const CHUNK_PUBLISH_BUDGET: usize = CHUNK_LOAD_CAPACITY;

    fs::create_dir_all(&options.world_dir)?;
    let world = WorldReader::open_server(options.world_dir)?;
    let level = world.level_info();
    let world_path = world.path().to_owned();
    // Unsupported or incomplete generation settings still allow existing chunks.
    let mut chunks = if let Some(seed) = world.default_generator_seed() {
        ChunkLoader::with_generator(world, CHUNK_LOAD_CAPACITY, options.io_threads, seed)?
    } else {
        eprintln!(
            "World generation disabled: missing or unsupported level.dat settings (expected default v1 and a Long RandomSeed)"
        );
        ChunkLoader::new(world, CHUNK_LOAD_CAPACITY, options.io_threads)?
    };
    if options.metrics.is_some() {
        chunks.collect_stats();
    }
    if !options.chunk_delays.is_empty() {
        println!("Debug: delaying chunks {:?}", options.chunk_delays);
        chunks.set_delays(options.chunk_delays.clone());
    }
    // D07: start reading the spawn chunk before anyone joins.
    let (spawn_x, _, spawn_z) = level.spawn;
    chunks.request(ferrite_server::world::loading::ChunkKey {
        dimension: ferrite_server::world::Dimension::Overworld,
        x: spawn_x.div_euclid(16),
        z: spawn_z.div_euclid(16),
    })?;
    let (world_tx, world_rx) = mpsc::channel();
    let mut game = game::Game::new(
        chunks,
        level.clone(),
        game::GameOptions {
            view_distance: options.view_distance,
            spawn_protection: options.spawn_protection,
            creative: options.game_mode == GameMode::Creative,
            adventure: options.game_mode == GameMode::Adventure,
            allow_flight: options.allow_flight,
            world_dir: world_path.clone(),
            io_threads: options.io_threads,
            metrics: options.metrics.is_some(),
        },
        world_rx,
    );

    // Tokio runs the network while the main thread runs world ticks.
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_name("network")
        .build()?;

    let (stop, shutdown) = watch::channel(false);
    let shared = Arc::new(net::Shared {
        info: options.info,
        players: players::Players::new(options.max_players),
        world_settings: net::WorldSettings {
            game_mode: options.game_mode,
            difficulty: options.difficulty,
            level,
        },
        world: world_tx.clone(),
        clock: game.clock(),
        shutdown,
    });

    let listener = runtime.block_on(tokio::net::TcpListener::bind(options.address))?;
    let address = listener.local_addr()?;
    runtime.spawn(net::serve(listener, Arc::clone(&shared)));
    println!("Listening on {address}");
    println!("Server ready. World directory: {}", world_path.display());

    let (shutdown_tx, shutdown_rx) = mpsc::channel();
    thread::Builder::new()
        .name("console".into())
        .spawn(move || {
            let _ = shutdown_tx.send(read_console(&world_tx));
        })?;

    let tick_result = run_ticks(shutdown_rx, || game.tick(CHUNK_PUBLISH_BUDGET));

    // Vanilla saves the players and the world before it stops (D10).
    println!("Saving worlds");
    let saved = game.save(true);
    if !saved {
        println!("Some changes could not be saved (see above)");
    }
    // D11: the session's measurements.
    if let (Some(path), Some(metrics)) = (&options.metrics, game.metrics()) {
        for line in metrics.summary() {
            println!("{line}");
        }
        if let Err(error) = fs::write(path, metrics.json()) {
            println!("Writing metrics to {} failed: {error}", path.display());
        }
    }

    // Vanilla tells every player "Server closed" before it exits.
    let _ = stop.send(true);
    shared
        .players
        .disconnect_all(ferrite_protocol::play::SERVER_CLOSED);
    runtime.block_on(async {
        let deadline = tokio::time::Instant::now() + SHUTDOWN_GRACE;
        while shared.players.online() > 0 && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    });
    runtime.shutdown_timeout(Duration::from_millis(100));
    println!("Server stopped.");
    tick_result?;
    // The players are gone either way; a script that restarts the server
    // must still learn that changes were lost.
    if !saved {
        return Err(io::Error::other(
            "the last save failed: some changes were not written",
        ));
    }
    Ok(())
}

/// Reads console commands until `stop`; others go to the world thread.
fn read_console(world: &game::WorldSender) -> io::Result<()> {
    for line in io::stdin().lock().lines() {
        let line = line?;
        let command = line.trim().trim_start_matches('/');
        if command == "stop" {
            break;
        }
        let _ = world.send(game::WorldRequest::Console(command.to_owned()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(extra: &[&str]) -> Result<Options, String> {
        let args = ["--world-dir", "w"].iter().chain(extra);
        parse_args(args.map(OsString::from))
    }

    #[test]
    fn metrics_flags() {
        let options = parse(&[]).unwrap();
        assert_eq!((options.io_threads, options.metrics), (1, None));
        let options = parse(&["--io-threads", "4", "--metrics", "m.json"]).unwrap();
        assert_eq!(options.io_threads, 4);
        assert_eq!(options.metrics, Some(PathBuf::from("m.json")));
        for bad in ["0", "17", "x"] {
            assert!(parse(&["--io-threads", bad]).is_err());
        }
        assert!(parse(&["--metrics", ""]).is_err());
        assert!(!USAGE.contains("  ["), "usage lines are joined cleanly");
    }

    #[test]
    fn movement_flags() {
        assert!(!parse(&[]).unwrap().allow_flight);
        assert!(parse(&["--allow-flight", "true"]).unwrap().allow_flight);
        assert!(parse(&["--allow-flight", "1"]).is_err());
        let options = parse(&[
            "--debug-chunk-delay",
            "500",
            "--debug-chunk-delay",
            "3000@1,-2",
        ])
        .unwrap();
        assert_eq!(
            options.chunk_delays,
            [
                ChunkDelay {
                    delay: Duration::from_millis(500),
                    chunk: None
                },
                ChunkDelay {
                    delay: Duration::from_secs(3),
                    chunk: Some((1, -2))
                }
            ]
        );
        assert!(parse(&["--debug-chunk-delay", "5@1"]).is_err());
    }

    #[test]
    fn spawn_protection_is_bounded() {
        assert_eq!(parse(&[]).unwrap().spawn_protection, 16);
        let edge = MAX_SPAWN_PROTECTION.to_string();
        assert_eq!(
            parse(&["--spawn-protection", &edge])
                .unwrap()
                .spawn_protection,
            MAX_SPAWN_PROTECTION
        );
        // Negative turns protection off in vanilla and is accepted.
        assert_eq!(
            parse(&["--spawn-protection", "-1"])
                .unwrap()
                .spawn_protection,
            -1
        );
        for bad in ["30000001", "2147483647", "2147483648", "x"] {
            let error = parse(&["--spawn-protection", bad]).err().unwrap();
            assert!(error.contains("--spawn-protection"), "{bad}: {error}");
        }
    }
}
