//! Session measurements (D11): tick time, chunk load latency and queue
//! sizes, summarised as percentiles when the server stops.

use std::fmt::Write as _;
use std::time::{Duration, Instant};

/// A series of measurements in one unit (microseconds or a count).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Samples(Vec<u64>);

impl Samples {
    pub fn push(&mut self, value: u64) {
        self.0.push(value);
    }

    pub fn push_duration(&mut self, value: Duration) {
        self.push(u64::try_from(value.as_micros()).unwrap_or(u64::MAX));
    }

    pub fn extend(&mut self, other: Samples) {
        self.0.extend(other.0);
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Nearest-rank percentile (`p` in 0..=100); 0 without samples.
    pub fn percentile(&self, p: f64) -> u64 {
        if self.0.is_empty() {
            return 0;
        }
        let mut sorted = self.0.clone();
        sorted.sort_unstable();
        let rank = ((p / 100.0) * sorted.len() as f64).ceil() as usize;
        sorted[rank.clamp(1, sorted.len()) - 1]
    }

    pub fn max(&self) -> u64 {
        self.0.iter().copied().max().unwrap_or(0)
    }

    pub fn mean(&self) -> f64 {
        if self.0.is_empty() {
            return 0.0;
        }
        self.0.iter().map(|&v| v as f64).sum::<f64>() / self.0.len() as f64
    }

    fn json(&self) -> String {
        format!(
            "{{\"count\": {}, \"p50\": {}, \"p95\": {}, \"p99\": {}, \"max\": {}, \"mean\": {:.1}}}",
            self.len(),
            self.percentile(50.0),
            self.percentile(95.0),
            self.percentile(99.0),
            self.max(),
            self.mean()
        )
    }

    fn line(&self, unit: &str) -> String {
        format!(
            "p50 {}{unit}, p95 {}{unit}, p99 {}{unit}, max {}{unit} ({} samples)",
            self.percentile(50.0),
            self.percentile(95.0),
            self.percentile(99.0),
            self.max(),
            self.len()
        )
    }
}

/// What a running server measured since it started.
#[derive(Debug)]
pub struct SessionMetrics {
    started: Instant,
    pub io_threads: usize,
    /// Work of one tick, without the wait for the next one (µs).
    pub tick_us: Samples,
    /// Chunk reads requested and not yet published, at the end of each tick.
    pub load_queue: Samples,
    /// Columns queued for players and not yet written to their sockets,
    /// all players together, at the end of each tick.
    pub send_queue: Samples,
    /// Time an I/O thread spent reading and decoding one chunk (µs).
    pub read_us: Samples,
    /// From the request to the chunk being ready on the tick thread (µs),
    /// for reads without a debug delay.
    pub wait_us: Samples,
    /// Reads held by `--debug-chunk-delay`, left out of `wait_us`.
    pub delayed: u64,
}

impl SessionMetrics {
    pub fn new(io_threads: usize) -> Self {
        Self {
            started: Instant::now(),
            io_threads,
            tick_us: Samples::default(),
            load_queue: Samples::default(),
            send_queue: Samples::default(),
            read_us: Samples::default(),
            wait_us: Samples::default(),
            delayed: 0,
        }
    }

    /// Ticks per second since the start.
    pub fn tps(&self) -> f64 {
        let seconds = self.started.elapsed().as_secs_f64();
        if seconds == 0.0 {
            0.0
        } else {
            self.tick_us.len() as f64 / seconds
        }
    }

    /// Lines for the server log.
    pub fn summary(&self) -> Vec<String> {
        vec![
            format!(
                "Metrics: {} ticks in {:.1} s ({:.2} TPS), {} I/O thread(s)",
                self.tick_us.len(),
                self.started.elapsed().as_secs_f64(),
                self.tps(),
                self.io_threads
            ),
            format!("Metrics: tick time {}", self.tick_us.line(" µs")),
            format!("Metrics: chunk read {}", self.read_us.line(" µs")),
            format!(
                "Metrics: chunk wait {}; {} delayed by debug",
                self.wait_us.line(" µs"),
                self.delayed
            ),
            format!("Metrics: load queue {}", self.load_queue.line("")),
            format!("Metrics: send queue {}", self.send_queue.line("")),
        ]
    }

    /// The summary as JSON (times in microseconds).
    pub fn json(&self) -> String {
        let mut out = String::from("{\n");
        let _ = writeln!(out, "  \"io_threads\": {},", self.io_threads);
        let _ = writeln!(
            out,
            "  \"seconds\": {:.3},",
            self.started.elapsed().as_secs_f64()
        );
        let _ = writeln!(out, "  \"ticks\": {},", self.tick_us.len());
        let _ = writeln!(out, "  \"tps\": {:.3},", self.tps());
        let _ = writeln!(out, "  \"tick_us\": {},", self.tick_us.json());
        let _ = writeln!(out, "  \"chunk_read_us\": {},", self.read_us.json());
        let _ = writeln!(out, "  \"chunk_wait_us\": {},", self.wait_us.json());
        let _ = writeln!(out, "  \"chunks_delayed\": {},", self.delayed);
        let _ = writeln!(out, "  \"load_queue\": {},", self.load_queue.json());
        let _ = writeln!(out, "  \"send_queue\": {}", self.send_queue.json());
        out.push_str("}\n");
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nearest_rank_percentiles() {
        let mut samples = Samples::default();
        assert_eq!(samples.percentile(99.0), 0);
        for value in (1..=100).rev() {
            samples.push(value);
        }
        assert_eq!(samples.percentile(50.0), 50);
        assert_eq!(samples.percentile(95.0), 95);
        assert_eq!(samples.percentile(99.0), 99);
        assert_eq!(samples.percentile(100.0), 100);
        assert_eq!(samples.percentile(0.0), 1);
        assert_eq!(samples.max(), 100);
        assert_eq!(samples.mean(), 50.5);
        let mut one = Samples::default();
        one.push(7);
        assert_eq!((one.percentile(50.0), one.percentile(99.0)), (7, 7));
    }

    #[test]
    fn json_has_every_series() {
        let mut metrics = SessionMetrics::new(4);
        metrics.tick_us.push(1200);
        metrics.delayed = 3;
        let json = metrics.json();
        for key in [
            "\"io_threads\": 4",
            "\"tick_us\": {\"count\": 1, \"p50\": 1200",
            "\"chunks_delayed\": 3",
            "\"send_queue\"",
        ] {
            assert!(json.contains(key), "{key} in {json}");
        }
    }
}
