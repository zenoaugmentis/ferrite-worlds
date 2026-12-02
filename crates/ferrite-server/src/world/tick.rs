use std::io;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

const TICK_INTERVAL: Duration = Duration::from_millis(50);

pub fn run_ticks(shutdown: Receiver<io::Result<()>>, mut tick: impl FnMut()) -> io::Result<()> {
    loop {
        let next_tick = Instant::now() + TICK_INTERVAL;
        tick();

        match shutdown.recv_timeout(next_tick.saturating_duration_since(Instant::now())) {
            Ok(result) => return result,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                return Err(io::Error::new(
                    io::ErrorKind::BrokenPipe,
                    "console thread stopped without reporting shutdown",
                ));
            }
        }
    }
}
