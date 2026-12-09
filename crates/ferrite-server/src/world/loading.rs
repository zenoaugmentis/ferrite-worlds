use std::collections::HashMap;
use std::io;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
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

/// Work for the I/O thread, done in the order it was queued: a chunk
/// written before it is read again is read as written (D10).
enum Job {
    Read(Request),
    /// Write this version of the chunk; the result goes back with its id.
    Write(ChunkKey, u64, Arc<Chunk>),
    /// Answered once every job before it is done.
    Flush(Sender<()>),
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

/// The last version of a chunk sent to be written, until the I/O thread
/// confirms it. A failed write stays here: it is written again on the next
/// save, and the chunk is read from here, not from the older disk copy.
struct Unsaved {
    id: u64,
    chunk: Arc<Chunk>,
    error: Option<String>,
}

/// A chunk that could not be written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveFailure {
    pub key: ChunkKey,
    pub error: String,
}

type WriteResult = (ChunkKey, u64, io::Result<()>);

pub struct ChunkLoader {
    jobs: Sender<Job>,
    completions: Receiver<Completion>,
    written: Receiver<WriteResult>,
    unsaved: HashMap<ChunkKey, Unsaved>,
    next_write: u64,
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
        let world = Arc::new(world);
        let writer = Arc::clone(&world);
        Self::with_io(
            capacity,
            move |key| world.read_chunk(key.dimension, key.x, key.z),
            move |key, chunk| writer.write_chunk(key.dimension, key.x, key.z, chunk),
        )
    }

    #[cfg(test)]
    fn with_reader(
        capacity: usize,
        read: impl FnMut(ChunkKey) -> io::Result<Option<Chunk>> + Send + 'static,
    ) -> io::Result<Self> {
        Self::with_io(capacity, read, |_, _| Ok(()))
    }

    fn with_io(
        capacity: usize,
        mut read: impl FnMut(ChunkKey) -> io::Result<Option<Chunk>> + Send + 'static,
        mut write: impl FnMut(ChunkKey, &Chunk) -> io::Result<()> + Send + 'static,
    ) -> io::Result<Self> {
        if capacity == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "chunk loader capacity must be positive",
            ));
        }

        // Reads are limited by `outstanding`: every completion still counts
        // against capacity until publish_ready drains it. Writes are not
        // limited; they must never be dropped.
        let (jobs, queue) = mpsc::channel::<Job>();
        let (completed, completions) = mpsc::channel();
        let (wrote, written) = mpsc::channel::<WriteResult>();

        thread::Builder::new()
            .name("ferrite-chunk-io".into())
            .spawn(move || {
                for job in queue {
                    match job {
                        Job::Read(request) => {
                            let result = read(request.key);
                            if completed.send(Completion { request, result }).is_err() {
                                break;
                            }
                        }
                        Job::Write(key, id, chunk) => {
                            let result = write(key, &chunk);
                            if wrote.send((key, id, result)).is_err() {
                                break;
                            }
                        }
                        Job::Flush(done) => {
                            let _ = done.send(());
                        }
                    }
                }
            })?;

        Ok(Self {
            jobs,
            completions,
            written,
            unsaved: HashMap::new(),
            next_write: 0,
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
        // A version not confirmed on disk is newer than the disk copy.
        if let Some(unsaved) = self.unsaved.get(&key) {
            let state = ChunkState::Ready(Arc::clone(&unsaved.chunk));
            let request_id = self.next_id;
            self.next_id += 1;
            self.entries.insert(key, Entry { request_id, state });
            return Ok(RequestStatus::Queued);
        }
        if self.outstanding == self.capacity {
            return Ok(RequestStatus::QueueFull);
        }

        let id = self.next_id;
        self.jobs
            .send(Job::Read(Request { key, id }))
            .map_err(|_| stopped())?;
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

    pub fn state(&self, key: ChunkKey) -> Option<&ChunkState> {
        self.entries.get(&key).map(|entry| &entry.state)
    }

    /// The loaded chunk, to change. A copy still on its way to a player
    /// keeps the old contents (copy on write).
    pub fn chunk_mut(&mut self, key: ChunkKey) -> Option<&mut Chunk> {
        match self.entries.get_mut(&key) {
            Some(Entry {
                state: ChunkState::Ready(chunk),
                ..
            }) => Some(Arc::make_mut(chunk)),
            _ => None,
        }
    }

    /// Queues the loaded chunk to be written to its region file. Reads
    /// queued later see it. It counts as unsaved until the write succeeds.
    pub fn save(&mut self, key: ChunkKey) -> io::Result<bool> {
        let Some(ChunkState::Ready(chunk)) = self.state(key) else {
            return Ok(false);
        };
        let chunk = Arc::clone(chunk);
        self.write(key, chunk)?;
        Ok(true)
    }

    fn write(&mut self, key: ChunkKey, chunk: Arc<Chunk>) -> io::Result<()> {
        let id = self.next_write;
        self.next_write += 1;
        self.jobs
            .send(Job::Write(key, id, Arc::clone(&chunk)))
            .map_err(|_| stopped())?;
        self.unsaved.insert(
            key,
            Unsaved {
                id,
                chunk,
                error: None,
            },
        );
        Ok(())
    }

    /// Writes again every chunk whose last write failed.
    pub fn retry_failed(&mut self) -> io::Result<()> {
        let mut failed: Vec<(ChunkKey, Arc<Chunk>)> = self
            .unsaved
            .iter()
            .filter(|(_, unsaved)| unsaved.error.is_some())
            .map(|(key, unsaved)| (*key, Arc::clone(&unsaved.chunk)))
            .collect();
        failed.sort_unstable_by_key(|(key, _)| (key.x, key.z));
        for (key, chunk) in failed {
            self.write(key, chunk)?;
        }
        Ok(())
    }

    /// Takes the results of finished writes; returns the writes that failed
    /// since the last call. Superseded versions are ignored.
    pub fn poll_writes(&mut self) -> Vec<SaveFailure> {
        let mut failures = Vec::new();
        while let Ok((key, id, result)) = self.written.try_recv() {
            let Some(unsaved) = self.unsaved.get_mut(&key) else {
                continue;
            };
            if unsaved.id != id {
                continue;
            }
            match result {
                Ok(()) => {
                    self.unsaved.remove(&key);
                }
                Err(error) => {
                    let error = error.to_string();
                    failures.push(SaveFailure {
                        key,
                        error: error.clone(),
                    });
                    unsaved.error = Some(error);
                }
            }
        }
        failures
    }

    /// Waits until every queued read and write is done; returns every chunk
    /// whose last write failed (they stay queued for the next save).
    pub fn flush(&mut self) -> io::Result<Vec<SaveFailure>> {
        let (done, wait) = mpsc::channel();
        self.jobs.send(Job::Flush(done)).map_err(|_| stopped())?;
        wait.recv().map_err(|_| stopped())?;
        self.poll_writes();
        let mut failed: Vec<SaveFailure> = self
            .unsaved
            .iter()
            .filter_map(|(key, unsaved)| {
                unsaved.error.as_ref().map(|error| SaveFailure {
                    key: *key,
                    error: error.clone(),
                })
            })
            .collect();
        failed.sort_unstable_by_key(|failure| (failure.key.x, failure.key.z));
        Ok(failed)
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

fn stopped() -> io::Error {
    io::Error::new(io::ErrorKind::BrokenPipe, "chunk I/O thread stopped")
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
            level_rest: Default::default(),
            root_rest: Default::default(),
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
    fn failed_write_is_kept_read_back_and_retried() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let failing = Arc::new(AtomicBool::new(true));
        let fail = Arc::clone(&failing);
        let mut loader = ChunkLoader::with_io(
            4,
            |key| Ok(Some(empty_chunk(key))),
            move |_, _| {
                if fail.load(Ordering::SeqCst) {
                    Err(io::Error::other("disk full"))
                } else {
                    Ok(())
                }
            },
        )
        .unwrap();
        assert_eq!(loader.request(FIRST).unwrap(), RequestStatus::Queued);
        drain(&mut loader);
        loader
            .chunk_mut(FIRST)
            .unwrap()
            .set_block(0, 10, 0, 1, 0)
            .unwrap();
        assert!(loader.save(FIRST).unwrap());
        let failed = loader.flush().unwrap();
        assert_eq!(failed.len(), 1);
        assert_eq!(failed[0].key, FIRST);
        assert!(failed[0].error.contains("disk full"));

        // Out of memory and back: the unsaved version, not the disk copy.
        loader.unload(FIRST);
        assert_eq!(loader.request(FIRST).unwrap(), RequestStatus::Queued);
        assert!(matches!(
            loader.state(FIRST),
            Some(ChunkState::Ready(chunk)) if chunk.block(0, 10, 0).unwrap().id == 1
        ));
        // Still failing: reported again. Then the disk recovers.
        loader.retry_failed().unwrap();
        assert_eq!(loader.flush().unwrap().len(), 1);
        failing.store(false, Ordering::SeqCst);
        loader.retry_failed().unwrap();
        assert!(loader.flush().unwrap().is_empty());
        loader.unload(FIRST);
        loader.request(FIRST).unwrap();
        assert!(matches!(loader.state(FIRST), Some(ChunkState::Loading)));
        drain(&mut loader);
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
