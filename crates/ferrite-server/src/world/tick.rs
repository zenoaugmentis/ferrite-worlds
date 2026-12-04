use std::io;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

const TICK_INTERVAL: Duration = Duration::from_millis(50);
/// Vanilla 1.7.10 skips a backlog over 2 s instead of running the missed
/// ticks back to back ("Can't keep up!").
const MAX_CATCH_UP: Duration = Duration::from_secs(2);

/// Runs `tick` 20 times a second until the console reports shutdown.
///
/// Ticks follow a fixed schedule, like vanilla's accumulator: a wait that
/// overshoots (Windows rounds timed waits up to its ~15.6 ms timer, turning
/// 50 ms into 62.5 ms) is made up by a shorter next wait, so the rate stays
/// at 20 per second on average.
pub fn run_ticks(shutdown: Receiver<io::Result<()>>, mut tick: impl FnMut()) -> io::Result<()> {
    let mut next_tick = Instant::now();
    loop {
        tick();
        next_tick += TICK_INTERVAL;
        let now = Instant::now();
        let behind = now.saturating_duration_since(next_tick);
        if behind > MAX_CATCH_UP {
            println!(
                "Can't keep up! Running {}ms behind, skipping {} tick(s)",
                behind.as_millis(),
                behind.as_millis() / TICK_INTERVAL.as_millis()
            );
            next_tick = now;
        }

        match shutdown.recv_timeout(next_tick.saturating_duration_since(now)) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::thread;

    #[test]
    fn keeps_twenty_ticks_per_second() {
        let (stop, shutdown) = mpsc::channel();
        let stopper = thread::spawn(move || {
            thread::sleep(Duration::from_secs(2));
            let _ = stop.send(Ok(()));
        });
        let mut ticks = 0;
        run_ticks(shutdown, || ticks += 1).unwrap();
        stopper.join().unwrap();
        // 2 s at 20 per second: 40 (+1 for the tick at time zero). A loop
        // that waits 50 ms from "now" gets about 32 on Windows.
        assert!((38..=42).contains(&ticks), "{ticks} ticks in 2 s");
    }
}
