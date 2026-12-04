use std::collections::HashMap;
use std::io;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::thread;
use std::time::{Duration, Instant};

use super::{Chunk, Dimension, WorldReader};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct ChunkKey {
    pub dimension: Dimension,
    pub x: i32,
    pub z: i32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RequestStatus {
    Queued,
    AlreadyRequested,
    QueueFull,
}

pub enum ChunkState {
    Loading,
    /// Shared so that a loaded chunk can go to players without a copy (D08).
    Ready(Arc<Chunk>),
    Missing,
    Failed(io::Error),
}

struct Request {
    key: ChunkKey,
    id: u64,
}

struct Completion {
    request: Request,
    result: io::Result<Option<Chunk>>,
}

/// Test and diagnostics aid (`--debug-chunk-delay`): publish a finished
/// read only after `delay`, for one column or, with `chunk: None`, for all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChunkDelay {
    pub delay: Duration,
    pub chunk: Option<(i32, i32)>,
}

struct Entry {
    request_id: u64,
    state: ChunkState,
}

pub struct ChunkLoader {
    requests: SyncSender<Request>,
    completions: Receiver<Completion>,
    entries: HashMap<ChunkKey, Entry>,
    capacity: usize,
    outstanding: usize,
    next_id: u64,
    delays: Vec<ChunkDelay>,
    /// Finished reads waiting out their delay.
    held: Vec<(Instant, Completion)>,
}

impl ChunkLoader {
    pub fn new(world: WorldReader, capacity: usize) -> io::Result<Self> {
        Self::with_reader(capacity, move |key| {
            world.read_chunk(key.dimension, key.x, key.z)
        })
    }

    fn with_reader(
        capacity: usize,
        mut read: impl FnMut(ChunkKey) -> io::Result<Option<Chunk>> + Send + 'static,
    ) -> io::Result<Self> {
        if capacity == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "chunk loader capacity must be positive",
            ));
        }

        let (requests, jobs) = mpsc::sync_channel::<Request>(capacity);
        // Every completion still counts against capacity until publish_ready drains it.
        let (completed, completions) = mpsc::channel();

        thread::Builder::new()
            .name("ferrite-chunk-reader".into())
            .spawn(move || {
                for request in jobs {
                    let result = read(request.key);
                    if completed.send(Completion { request, result }).is_err() {
                        break;
                    }
                }
            })?;

        Ok(Self {
            requests,
            completions,
            entries: HashMap::new(),
            capacity,
            outstanding: 0,
            next_id: 0,
            delays: Vec::new(),
            held: Vec::new(),
        })
    }

    /// Delays publishing of finished reads (see [`ChunkDelay`]).
    pub fn set_delays(&mut self, delays: Vec<ChunkDelay>) {
        self.delays = delays;
    }

    fn delay_of(&self, key: ChunkKey) -> Option<Duration> {
        self.delays
            .iter()
            .filter(|d| d.chunk.is_none_or(|chunk| chunk == (key.x, key.z)))
            .map(|d| d.delay)
            .max()
    }

    pub fn request(&mut self, key: ChunkKey) -> io::Result<RequestStatus> {
        if self.entries.contains_key(&key) {
            return Ok(RequestStatus::AlreadyRequested);
        }
        if self.outstanding == self.capacity {
            return Ok(RequestStatus::QueueFull);
        }

        let id = self.next_id;
        match self.requests.try_send(Request { key, id }) {
            Ok(()) => {
                self.next_id += 1;
                self.outstanding += 1;
                self.entries.insert(
                    key,
                    Entry {
                        request_id: id,
                        state: ChunkState::Loading,
                    },
                );
                Ok(RequestStatus::Queued)
            }
            Err(TrySendError::Full(_)) => Ok(RequestStatus::QueueFull),
            Err(TrySendError::Disconnected(_)) => Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "chunk reader stopped",
            )),
        }
    }

    pub fn state(&self, key: ChunkKey) -> Option<&ChunkState> {
        self.entries.get(&key).map(|entry| &entry.state)
    }

    pub fn unload(&mut self, key: ChunkKey) {
        self.entries.remove(&key);
    }

    pub fn publish_ready(&mut self, budget: usize) {
        let now = Instant::now();
        let mut published = 0;
        while published < budget {
            let completion = if let Some(index) = self.held.iter().position(|(at, _)| *at <= now) {
                self.held.swap_remove(index).1
            } else {
                let Ok(completion) = self.completions.try_recv() else {
                    break;
                };
                if let Some(delay) = self.delay_of(completion.request.key) {
                    self.held.push((now + delay, completion));
                    continue;
                }
                completion
            };
            published += 1;
            self.outstanding -= 1;

            let Request { key, id } = completion.request;
            let Some(entry) = self.entries.get_mut(&key) else {
                continue;
            };
            if entry.request_id != id {
                continue;
            }

            entry.state = match completion.result {
                Ok(Some(chunk)) => ChunkState::Ready(Arc::new(chunk)),
                Ok(None) => ChunkState::Missing,
                Err(error) => ChunkState::Failed(error),
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::tick::run_ticks;
    use std::time::{Duration, Instant};

    const TIMEOUT: Duration = Duration::from_secs(5);

    const FIRST: ChunkKey = ChunkKey {
        dimension: Dimension::Overworld,
        x: -1,
        z: 0,
    };
    const SECOND: ChunkKey = ChunkKey {
        dimension: Dimension::Nether,
        ..FIRST
    };

    fn empty_chunk(key: ChunkKey) -> Chunk {
        Chunk {
            sections: std::array::from_fn(|_| None),
            biomes: None,
            dimension: key.dimension,
            terrain_populated: true,
            light_populated: true,
        }
    }

    fn drain(loader: &mut ChunkLoader) {
        let deadline = Instant::now() + TIMEOUT;
        while loader.outstanding != 0 {
            loader.publish_ready(1);
            assert!(Instant::now() < deadline, "chunk reader did not complete");
            thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn coalesces_requests_and_limits_outstanding_reads() {
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let mut loader = ChunkLoader::with_reader(1, move |key| {
            started_tx.send(key).unwrap();
            release_rx.recv_timeout(TIMEOUT).unwrap();
            Ok(None)
        })
        .unwrap();

        assert_eq!(loader.request(FIRST).unwrap(), RequestStatus::Queued);
        assert_eq!(started_rx.recv_timeout(TIMEOUT).unwrap(), FIRST);
        assert_eq!(
            loader.request(FIRST).unwrap(),
            RequestStatus::AlreadyRequested
        );
        assert_eq!(loader.request(SECOND).unwrap(), RequestStatus::QueueFull);
        assert!(loader.state(SECOND).is_none());

        release_tx.send(()).unwrap();
        drain(&mut loader);
        assert!(matches!(loader.state(FIRST), Some(ChunkState::Missing)));

        assert_eq!(loader.request(SECOND).unwrap(), RequestStatus::Queued);
        assert_eq!(started_rx.recv_timeout(TIMEOUT).unwrap(), SECOND);
        release_tx.send(()).unwrap();
        drain(&mut loader);
    }

    #[test]
    fn discards_stale_completion_after_unload_and_rerequest() {
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let mut loader = ChunkLoader::with_reader(2, move |key| {
            started_tx.send(key).unwrap();
            release_rx.recv_timeout(TIMEOUT).unwrap();
            Ok(Some(empty_chunk(key)))
        })
        .unwrap();

        assert_eq!(loader.request(FIRST).unwrap(), RequestStatus::Queued);
        assert_eq!(started_rx.recv_timeout(TIMEOUT).unwrap(), FIRST);
        loader.unload(FIRST);
        assert!(loader.state(FIRST).is_none());
        assert_eq!(loader.request(FIRST).unwrap(), RequestStatus::Queued);

        release_tx.send(()).unwrap();
        assert_eq!(started_rx.recv_timeout(TIMEOUT).unwrap(), FIRST);
        loader.publish_ready(1);
        assert_eq!(loader.outstanding, 1);
        assert!(matches!(loader.state(FIRST), Some(ChunkState::Loading)));

        release_tx.send(()).unwrap();
        drain(&mut loader);
        assert!(matches!(loader.state(FIRST), Some(ChunkState::Ready(_))));
    }

    #[test]
    fn server_ticks_continue_while_another_chunk_read_is_delayed() {
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let mut loader = ChunkLoader::with_reader(2, move |key| {
            if key == SECOND {
                started_tx.send(()).unwrap();
                release_rx.recv_timeout(TIMEOUT).unwrap();
            }
            Ok(Some(empty_chunk(key)))
        })
        .unwrap();

        assert_eq!(loader.request(FIRST).unwrap(), RequestStatus::Queued);
        drain(&mut loader);
        assert_eq!(loader.request(SECOND).unwrap(), RequestStatus::Queued);
        started_rx.recv_timeout(TIMEOUT).unwrap();

        let (shutdown_tx, shutdown_rx) = mpsc::channel();
        let (observed_tx, observed_rx) = mpsc::channel();
        let ticks = thread::spawn(move || {
            run_ticks(shutdown_rx, || {
                loader.publish_ready(8);
                let first_ready = matches!(
                    loader.state(FIRST),
                    Some(ChunkState::Ready(chunk)) if chunk.block(0, 0, 0).is_some()
                );
                let second_ready = matches!(loader.state(SECOND), Some(ChunkState::Ready(_)));
                let _ = observed_tx.send((first_ready, second_ready));
            })
        });

        for _ in 0..3 {
            assert_eq!(observed_rx.recv_timeout(TIMEOUT).unwrap(), (true, false));
        }
        release_tx.send(()).unwrap();

        let deadline = Instant::now() + TIMEOUT;
        loop {
            let (first_ready, second_ready) = observed_rx
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .unwrap();
            assert!(first_ready);
            if second_ready {
                break;
            }
        }

        shutdown_tx.send(Ok(())).unwrap();
        ticks.join().unwrap().unwrap();
        println!("D07: three server ticks ran with the first chunk ready and the second held");
    }
}
