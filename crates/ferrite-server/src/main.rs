use ferrite_server::world::WorldReader;
mod net;

use std::env;
use std::ffi::OsString;
use std::fs;
use std::io::{self, BufRead};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener};
use std::path::PathBuf;
use std::process::ExitCode;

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

fn run(world_dir: PathBuf) -> io::Result<()> {
    fs::create_dir_all(&world_dir)?;
    let world = WorldReader::open(world_dir)?;
    println!("Server ready. World directory: {}", world.path().display());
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
    fs::create_dir_all(&options.world_dir)?;
    let listener = TcpListener::bind(options.address)?;
    let address = listener.local_addr()?;
    net::spawn_listener(listener, options.info)?;
    println!("Listening on {address}");
    println!(
        "Server ready. World directory: {}",
        options.world_dir.display()
    );

    for line in io::stdin().lock().lines() {
        if line?.trim() == "stop" {
            break;
        }
    }

    println!("Server stopped.");
    Ok(())
}
