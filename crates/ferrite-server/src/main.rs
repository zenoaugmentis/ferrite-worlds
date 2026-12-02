mod net;
mod players;

use std::env;
use std::ffi::OsString;
use std::fs;
use std::io::{self, BufRead};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use tokio::sync::watch;

const USAGE: &str = "Usage: ferrite-server --world-dir <path> [--bind <ip>] [--port <port>] \
                     [--motd <text>] [--max-players <n>]";

/// On `stop`, how long players get to receive "Server closed".
const SHUTDOWN_GRACE: Duration = Duration::from_secs(2);

struct Options {
    world_dir: PathBuf,
    address: SocketAddr,
    info: net::ServerInfo,
    max_players: u32,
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
                max_players = text.parse().map_err(|_| "--max-players needs a number")?
            }
            _ => return Err(format!("unexpected argument {flag}")),
        }
    }

    let world_dir = world_dir.ok_or("--world-dir is required")?;
    Ok(Options {
        world_dir,
        address: SocketAddr::new(ip, port),
        info,
        max_players,
    })
}

fn run(options: Options) -> io::Result<()> {
    fs::create_dir_all(&options.world_dir)?;
    // tokio serves the network only; the game tick will get its own thread.
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_name("network")
        .build()?;

    let (stop, shutdown) = watch::channel(false);
    let shared = Arc::new(net::Shared {
        info: options.info,
        players: players::Players::new(options.max_players),
        shutdown,
    });

    let listener = runtime.block_on(tokio::net::TcpListener::bind(options.address))?;
    let address = listener.local_addr()?;
    runtime.spawn(net::serve(listener, Arc::clone(&shared)));
    println!("Listening on {address}");
    println!(
        "Server ready. World directory: {}",
        options.world_dir.display()
    );

    // Console commands. End of input stops the server too, as before.
    let console = thread::Builder::new().name("console".into()).spawn(|| {
        for line in io::stdin().lock().lines() {
            match line {
                Ok(line) if line.trim() == "stop" => break,
                Ok(_) => {}
                Err(_) => break,
            }
        }
    })?;
    let _ = console.join();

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
    Ok(())
}
