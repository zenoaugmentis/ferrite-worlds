mod net;

use fastnbt::Value;
use ferrite_server::world::loading::{ChunkKey, ChunkLoader};
use ferrite_server::world::tick::run_ticks;
use ferrite_server::world::{Dimension, WorldReader};
use std::env;
use std::ffi::OsString;
use std::fs;
use std::io::{self, BufRead};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::mpsc;
use std::thread;

const USAGE: &str = "Usage: ferrite-server --world-dir <path> [--bind <ip>] [--port <port>] \
                     [--motd <text>] [--max-players <n>]";

struct Options {
    world_dir: PathBuf,
    address: SocketAddr,
    info: net::ServerInfo,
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
        max_players: 20,
    };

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
        let text = value
            .into_string()
            .map_err(|_| format!("{flag} value must be valid Unicode"))?;
        match flag.as_str() {
            "--bind" => ip = text.parse().map_err(|_| "--bind needs an IP address")?,
            "--port" => port = text.parse().map_err(|_| "--port needs a number 0-65535")?,
            "--motd" => info.motd = text,
            "--max-players" => {
                info.max_players = text.parse().map_err(|_| "--max-players needs a number")?
            }
            _ => return Err(format!("unexpected argument {flag}")),
        }
    }

    let world_dir = world_dir.ok_or("--world-dir is required")?;
    Ok(Options {
        world_dir,
        address: SocketAddr::new(ip, port),
        info,
    })
}

fn run(options: Options) -> io::Result<()> {
    const CHUNK_LOAD_CAPACITY: usize = 32;
    const CHUNK_PUBLISH_BUDGET: usize = 8;

    fs::create_dir_all(&options.world_dir)?;
    let world = WorldReader::open(options.world_dir)?;
    let spawn_chunk = spawn_chunk_key(&world);
    let world_path = world.path().to_owned();
    let mut chunks = ChunkLoader::new(world, CHUNK_LOAD_CAPACITY)?;
    if let Some(key) = spawn_chunk {
        chunks.request(key)?;
    }

    let listener = TcpListener::bind(options.address)?;
    let address = listener.local_addr()?;
    net::spawn_listener(listener, options.info)?;
    println!("Listening on {address}");
    println!("Server ready. World directory: {}", world_path.display());

    let (shutdown_tx, shutdown_rx) = mpsc::channel();
    thread::Builder::new()
        .name("ferrite-console".into())
        .spawn(move || {
            let _ = shutdown_tx.send(read_until_stop());
        })?;

    run_ticks(shutdown_rx, || chunks.publish_ready(CHUNK_PUBLISH_BUDGET))?;

    println!("Server stopped.");
    Ok(())
}

fn read_until_stop() -> io::Result<()> {
    for line in io::stdin().lock().lines() {
        if line?.trim() == "stop" {
            break;
        }
    }
    Ok(())
}

fn spawn_chunk_key(world: &WorldReader) -> Option<ChunkKey> {
    let Value::Compound(data) = world.level_data()?.get("Data")? else {
        return None;
    };
    let (Value::Int(x), Value::Int(z)) = (data.get("SpawnX")?, data.get("SpawnZ")?) else {
        return None;
    };

    Some(ChunkKey {
        dimension: Dimension::Overworld,
        x: x.div_euclid(16),
        z: z.div_euclid(16),
    })
}
