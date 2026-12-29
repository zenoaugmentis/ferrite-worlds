use super::generator::populate::{PopulationWorker, TerrainCache};
use super::{Chunk, Dimension, WorldReader};
use crate::metrics::Samples;
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, DefaultHasher, Hash, Hasher};
use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct ChunkKey {
    pub dimension: Dimension,
    pub x: i32,
    pub z: i32,
}

/// A fast hasher for chunk keys: the light engine (D13) looks chunks up
/// tens of thousands of times a tick, and keys are three small integers
/// the server makes itself, so a strong hash buys nothing here.
#[derive(Default)]
pub struct KeyHasher(u64);

impl Hasher for KeyHasher {
    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.write_u64(u64::from(byte));
        }
    }

    fn write_u8(&mut self, n: u8) {
        self.write_u64(u64::from(n));
    }

    fn write_u32(&mut self, n: u32) {
        self.write_u64(u64::from(n));
    }

    fn write_i32(&mut self, n: i32) {
        self.write_u64(u64::from(n as u32));
    }

    fn write_isize(&mut self, n: isize) {
        self.write_u64(n as u64);
    }

    fn write_u64(&mut self, n: u64) {
        // FxHash's step.
        self.0 = (self.0.rotate_left(5) ^ n).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    }

    fn finish(&self) -> u64 {
        self.0
    }
}

type KeyMap<V> = HashMap<ChunkKey, V, BuildHasherDefault<KeyHasher>>;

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

struct Generation {
    request: Request,
    stored: Option<Box<Chunk>>,
}

/// Work for an I/O thread, done in the order it was queued. Every job of
/// one chunk goes to the same thread, so a chunk written before it is read
/// again is read as written (D10).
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
    /// Time the I/O thread spent on the read.
    read_time: Duration,
}

/// One I/O thread's read and write.
pub type ReadFn = Box<dyn FnMut(ChunkKey) -> io::Result<Option<Chunk>> + Send>;
pub type WriteFn = Box<dyn FnMut(ChunkKey, &Chunk) -> io::Result<()> + Send>;

/// Measurements of finished reads (D11), taken with [`ChunkLoader::take_stats`].
#[derive(Debug, Default)]
pub struct LoadStats {
    /// I/O thread time per read (µs).
    pub read_us: Samples,
    /// Request to publish, for reads without a debug delay (µs).
    pub wait_us: Samples,
    /// Reads held by a debug delay.
    pub delayed: u64,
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
    requested: Instant,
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
    /// One queue per I/O thread.
    jobs: Vec<Sender<Job>>,
    completions: Receiver<Completion>,
    written: Receiver<WriteResult>,
    unsaved: HashMap<ChunkKey, Unsaved>,
    next_write: u64,
    entries: KeyMap<Entry>,
    capacity: usize,
    outstanding: usize,
    next_id: u64,
    delays: Vec<ChunkDelay>,
    /// Finished reads waiting out their delay.
    held: Vec<(Instant, Completion)>,
    /// Kept only once [`ChunkLoader::collect_stats`] is called (`--metrics`):
    /// a server without it collects nothing.
    stats: Option<LoadStats>,
    /// One cancellation flag and join handle per CPU worker. The flag is set
    /// on drop to stop queued generation without waiting on its backlog; the
    /// handle is joined after the disk queues and CPU senders are dropped.
    cpu_workers: Vec<(Sender<Generation>, Arc<AtomicBool>, thread::JoinHandle<()>)>,
    /// Join handles for the disk threads, joined on drop after the queues are
    /// cleared so no queued write or flush is abandoned.
    disk_workers: Vec<thread::JoinHandle<()>>,
}

impl ChunkLoader {
    /// A loader with `workers` I/O threads reading and writing `world`.
    pub fn new(world: WorldReader, capacity: usize, workers: usize) -> io::Result<Self> {
        let world = Arc::new(world);
        Self::with_workers(capacity, workers, |_| {
            let reader = Arc::clone(&world);
            let writer = Arc::clone(&world);
            (
                Box::new(move |key: ChunkKey| reader.read_chunk(key.dimension, key.x, key.z)),
                Box::new(move |key: ChunkKey, chunk: &Chunk| {
                    writer.write_chunk(key.dimension, key.x, key.z, chunk)
                }),
            )
        })
    }

    /// As [`ChunkLoader::new`], and a missing Overworld chunk is generated
    /// from `seed` (vanilla's `default` world type, D12). Each I/O thread
    /// builds its own generator: the chunk depends only on the seed and its
    /// coordinates, so the thread count and the request order do not change
    /// it. The generated chunk has decoration but still needs D13 lighting.
    /// Existing chunks always take precedence over generated terrain.
    pub fn with_generator(
        world: WorldReader,
        capacity: usize,
        workers: usize,
        seed: i64,
    ) -> io::Result<Self> {
        let structures = world.level_info().map_features;
        let cache = TerrainCache::new(seed);
        let world = Arc::new(world);
        Self::with_workers_inner(
            capacity,
            workers,
            |_| {
                let reader = Arc::clone(&world);
                let writer = Arc::clone(&world);
                (
                    Box::new(move |key: ChunkKey| {
                        if let Some(chunk) = reader.read_chunk(key.dimension, key.x, key.z)? {
                            return Ok(Some(chunk));
                        }
                        Ok(None)
                    }),
                    Box::new(move |key: ChunkKey, chunk: &Chunk| {
                        writer.write_chunk(key.dimension, key.x, key.z, chunk)
                    }),
                )
            },
            Some(move |_| {
                // One generator per CPU worker: the chunk depends only on the
                // seed and its coordinates, so the worker count and request
                // order do not change it.
                cache.worker()
            }),
            structures,
        )
    }

    #[cfg(test)]
    fn with_reader(
        capacity: usize,
        read: impl FnMut(ChunkKey) -> io::Result<Option<Chunk>> + Send + 'static,
    ) -> io::Result<Self> {
        Self::with_io(capacity, read, |_, _| Ok(()))
    }

    #[cfg(test)]
    fn with_io(
        capacity: usize,
        read: impl FnMut(ChunkKey) -> io::Result<Option<Chunk>> + Send + 'static,
        write: impl FnMut(ChunkKey, &Chunk) -> io::Result<()> + Send + 'static,
    ) -> io::Result<Self> {
        let mut io: Option<(ReadFn, WriteFn)> = Some((Box::new(read), Box::new(write)));
        Self::with_workers(capacity, 1, |_| io.take().expect("one worker"))
    }

    /// `make(index)` gives each of the `workers` threads its read and write.
    pub fn with_workers(
        capacity: usize,
        workers: usize,
        make: impl FnMut(usize) -> (ReadFn, WriteFn),
    ) -> io::Result<Self> {
        Self::with_workers_inner(
            capacity,
            workers,
            make,
            None::<fn(usize) -> PopulationWorker>,
            false,
        )
    }
    /// As [`ChunkLoader::with_workers`], plus a generation factory. When a
    /// disk read returns `Ok(None)` for an Overworld chunk, the request is
    /// forwarded to a dedicated CPU worker (one per I/O thread) that owns a
    /// generator and sends the completion back under the original request id.
    /// Writes and flushes bypass generation entirely, so a slow generator
    /// never delays saving or stopping the server.
    fn with_workers_inner(
        capacity: usize,
        workers: usize,
        mut make: impl FnMut(usize) -> (ReadFn, WriteFn),
        mut make_generator: Option<impl FnMut(usize) -> PopulationWorker>,
        structures: bool,
    ) -> io::Result<Self> {
        if capacity == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "chunk loader capacity must be positive",
            ));
        }
        if workers == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "chunk loader needs at least one I/O thread",
            ));
        }
        // Reads are limited by `outstanding`: every completion still counts
        // against capacity until publish_ready drains it. Writes are not
        // limited; they must never be dropped.
        let (completed, completions) = mpsc::channel();
        let (wrote, written) = mpsc::channel::<WriteResult>();
        let mut jobs = Vec::with_capacity(workers);
        let mut cpu_workers = Vec::with_capacity(workers);
        let mut disk_workers = Vec::with_capacity(workers);
        for index in 0..workers {
            let (queue_tx, queue) = mpsc::channel::<Job>();
            let (mut read, mut write) = make(index);
            let completed = completed.clone();
            let wrote = wrote.clone();
            let name = if workers == 1 {
                "ferrite-chunk-io".to_owned()
            } else {
                format!("ferrite-chunk-io-{index}")
            };
            // A dedicated CPU worker owns the generator for this I/O thread.
            // The disk thread forwards missing Overworld chunks to it and
            // keeps processing writes and flushes while generation runs.
            let gen_tx = make_generator
                .as_mut()
                .map(|make| {
                    let (tx, rx) = mpsc::channel::<Generation>();
                    let mut generator = make(index);
                    let cancelled = Arc::new(AtomicBool::new(false));
                    let cancelled_thread = Arc::clone(&cancelled);
                    let completed = completed.clone();
                    let name = if workers == 1 {
                        "ferrite-chunk-gen".to_owned()
                    } else {
                        format!("ferrite-chunk-gen-{index}")
                    };
                    let handle = thread::Builder::new().name(name).spawn(move || {
                        for Generation { request, stored } in rx {
                            if cancelled.load(Ordering::Relaxed) {
                                break;
                            }
                            let started = Instant::now();
                            let key = request.key;
                            let result = match stored {
                                Some(chunk) => generator.finish(key.x, key.z, structures, *chunk),
                                None => generator.generate(key.x, key.z, structures),
                            };
                            let read_time = started.elapsed();
                            let completion = Completion {
                                request,
                                result: Ok(Some(result)),
                                read_time,
                            };
                            if completed.send(completion).is_err() {
                                break;
                            }
                        }
                    })?;
                    cpu_workers.push((tx.clone(), cancelled_thread, handle));
                    Ok::<_, io::Error>(tx)
                })
                .transpose()?;
            let handle = thread::Builder::new().name(name).spawn(move || {
                for job in queue {
                    match job {
                        Job::Read(request) => {
                            let started = Instant::now();
                            let result = read(request.key);
                            let read_time = started.elapsed();
                            // Never turn a read error into a generation request.
                            let mut result = result;
                            if let (Ok(stored), Some(gen_tx)) = (&mut result, &gen_tx) {
                                if request.key.dimension == Dimension::Overworld
                                    && stored.as_ref().is_none_or(|c| !c.terrain_populated)
                                {
                                    // If the CPU worker is gone (cancelled),
                                    // answer the request as a failure instead
                                    // of stopping the disk loop: writes and
                                    // flushes still queued must be processed.
                                    if let Err(err) = gen_tx.send(Generation {
                                        request,
                                        stored: stored.take().map(Box::new),
                                    }) {
                                        let completion = Completion {
                                            request: err.0.request,
                                            result: Err(stopped()),
                                            read_time,
                                        };
                                        if completed.send(completion).is_err() {
                                            break;
                                        }
                                    }
                                    continue;
                                }
                            }
                            let completion = Completion {
                                request,
                                result,
                                read_time,
                            };
                            if completed.send(completion).is_err() {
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
                // The disk thread is gone: drop the CPU sender so the CPU
                // worker's channel closes and it stops generating. The
                // cancellation flag is set by `Drop` before the senders are
                // dropped, so a worker mid-generation exits on its next check.
                drop(gen_tx);
            })?;
            disk_workers.push(handle);
            jobs.push(queue_tx);
        }
        Ok(Self {
            jobs,
            completions,
            written,
            unsaved: HashMap::new(),
            next_write: 0,
            entries: KeyMap::default(),
            capacity,
            outstanding: 0,
            next_id: 0,
            delays: Vec::new(),
            held: Vec::new(),
            stats: None,
            cpu_workers,
            disk_workers,
        })
    }

    /// The I/O thread for a chunk: always the same one, so the jobs of one
    /// chunk stay in order.
    fn queue_of(&self, key: ChunkKey) -> &Sender<Job> {
        let mut hasher = DefaultHasher::new();
        key.hash(&mut hasher);
        &self.jobs[(hasher.finish() % self.jobs.len() as u64) as usize]
    }

    /// Reads requested and not yet published.
    pub fn outstanding(&self) -> usize {
        self.outstanding
    }

    /// Starts measuring finished reads (D11, `--metrics`).
    pub fn collect_stats(&mut self) {
        self.stats.get_or_insert_with(LoadStats::default);
    }

    /// Measurements since the last call; empty unless collected.
    pub fn take_stats(&mut self) -> LoadStats {
        self.stats.as_mut().map(std::mem::take).unwrap_or_default()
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
            self.entries.insert(
                key,
                Entry {
                    request_id,
                    state,
                    requested: Instant::now(),
                },
            );
            return Ok(RequestStatus::Queued);
        }
        if self.outstanding == self.capacity {
            return Ok(RequestStatus::QueueFull);
        }

        let id = self.next_id;
        self.queue_of(key)
            .send(Job::Read(Request { key, id }))
            .map_err(|_| stopped())?;
        self.next_id += 1;
        self.outstanding += 1;
        self.entries.insert(
            key,
            Entry {
                request_id: id,
                state: ChunkState::Loading,
                requested: Instant::now(),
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
        self.queue_of(key)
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
        for queue in &self.jobs {
            queue
                .send(Job::Flush(done.clone()))
                .map_err(|_| stopped())?;
        }
        // Drop the original sender so `recv` returns once every disk thread
        // has answered its flush, even if a thread exits without answering.
        drop(done);
        for _ in &self.jobs {
            wait.recv().map_err(|_| stopped())?;
        }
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

    /// Takes up to `budget` finished reads; returns the chunks that became
    /// loaded.
    pub fn publish_ready(&mut self, budget: usize) -> Vec<ChunkKey> {
        let now = Instant::now();
        let mut published = 0;
        let mut loaded = Vec::new();
        while published < budget {
            let (completion, delayed) =
                if let Some(index) = self.held.iter().position(|(at, _)| *at <= now) {
                    (self.held.swap_remove(index).1, true)
                } else {
                    let Ok(completion) = self.completions.try_recv() else {
                        break;
                    };
                    if let Some(delay) = self.delay_of(completion.request.key) {
                        self.held.push((now + delay, completion));
                        continue;
                    }
                    (completion, false)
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

            if let Some(stats) = &mut self.stats {
                stats.read_us.push_duration(completion.read_time);
                if delayed {
                    stats.delayed += 1;
                } else {
                    stats
                        .wait_us
                        .push_duration(now.saturating_duration_since(entry.requested));
                }
            }
            entry.state = match completion.result {
                Ok(Some(chunk)) => {
                    loaded.push(key);
                    ChunkState::Ready(Arc::new(chunk))
                }
                Ok(None) => ChunkState::Missing,
                Err(error) => ChunkState::Failed(error),
            };
        }
        loaded
    }
}
impl Drop for ChunkLoader {
    fn drop(&mut self) {
        // Stop queued generation without waiting on its backlog: set each
        // CPU worker's cancellation flag, then drain any writes still in
        // flight so nothing is lost. The disk threads exit when their queue
        // senders are dropped, and each one drops its CPU sender so the CPU
        // worker's channel closes.
        for (_, cancelled, _) in &self.cpu_workers {
            cancelled.store(true, Ordering::Relaxed);
        }
        // Drain writes: a write already queued must complete before the
        // loader is gone, but generation is abandoned.
        let _ = self.flush();
        // Drop the disk queues so every disk thread's channel closes, then
        // join the disk threads: a queued write or flush must complete before
        // the loader is gone. Each disk thread drops its CPU sender on exit,
        // so the CPU workers' channels close too.
        self.jobs.clear();
        let disk_workers = std::mem::take(&mut self.disk_workers);
        for handle in disk_workers {
            let _ = handle.join();
        }
        // Drop the CPU senders and join the CPU workers. A worker
        // mid-generation checks the cancellation flag on its next loop
        // iteration and exits; joining here guarantees no worker outlives the
        // loader.
        let cpu_workers = std::mem::take(&mut self.cpu_workers);
        for (sender, _, handle) in cpu_workers {
            drop(sender);
            let _ = handle.join();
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
            light: crate::world::light::ChunkLight::new([0; 256]),
            tile_ticks: Vec::new(),
            stored_tile_ticks: false,
            needs_initial_save: false,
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
    fn collects_no_stats_unless_asked() {
        let mut loader = ChunkLoader::with_reader(4, |key| Ok(Some(empty_chunk(key)))).unwrap();
        loader.request(FIRST).unwrap();
        drain(&mut loader);
        assert!(loader.stats.is_none());
        assert!(loader.take_stats().read_us.is_empty());
    }

    #[test]
    fn worker_threads_read_in_parallel() {
        let (started_tx, started_rx) = mpsc::channel();
        let mut releases = Vec::new();
        let mut loader = ChunkLoader::with_workers(8, 2, |_| {
            let (release_tx, release_rx) = mpsc::channel::<()>();
            releases.push(release_tx);
            let started = started_tx.clone();
            (
                Box::new(move |key: ChunkKey| {
                    started.send(key).unwrap();
                    release_rx.recv_timeout(TIMEOUT).unwrap();
                    Ok(Some(empty_chunk(key)))
                }),
                Box::new(|_: ChunkKey, _: &Chunk| Ok(())),
            )
        })
        .unwrap();
        loader.collect_stats();
        // Two chunks that go to different threads.
        let worker = |loader: &ChunkLoader, key| {
            let queue = loader.queue_of(key) as *const Sender<Job>;
            loader
                .jobs
                .iter()
                .position(|q| std::ptr::eq(q, queue))
                .unwrap()
        };
        let first = FIRST;
        let second = (0..64)
            .map(|x| ChunkKey { x, ..FIRST })
            .find(|&key| worker(&loader, key) != worker(&loader, first))
            .unwrap();
        loader.request(first).unwrap();
        loader.request(second).unwrap();
        // Both reads are under way before either is let go.
        let mut seen = [
            started_rx.recv_timeout(TIMEOUT).unwrap(),
            started_rx.recv_timeout(TIMEOUT).unwrap(),
        ];
        seen.sort_by_key(|key| key.x);
        let mut expected = [first, second];
        expected.sort_by_key(|key| key.x);
        assert_eq!(seen, expected);
        for release in &releases {
            release.send(()).unwrap();
        }
        drain(&mut loader);
        assert!(matches!(loader.state(first), Some(ChunkState::Ready(_))));
        assert!(matches!(loader.state(second), Some(ChunkState::Ready(_))));
        let stats = loader.take_stats();
        assert_eq!((stats.read_us.len(), stats.wait_us.len()), (2, 2));
        assert!(loader.take_stats().read_us.is_empty());
    }

    #[test]
    fn reads_while_another_chunk_of_the_region_grows_the_file() {
        let dir = std::env::temp_dir().join(format!("ferrite read write {}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let world = Arc::new(WorldReader::open(&dir).unwrap());
        let chunk = |x| {
            let mut chunk = empty_chunk(ChunkKey {
                dimension: Dimension::Overworld,
                x,
                z: 0,
            });
            chunk
                .level_rest
                .insert("xPos".into(), fastnbt::Value::Int(x));
            chunk
                .level_rest
                .insert("zPos".into(), fastnbt::Value::Int(0));
            chunk
        };
        let stable = chunk(1);
        world
            .write_chunk(Dimension::Overworld, 1, 0, &stable)
            .unwrap();
        let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let readers: Vec<_> = (0..3)
            .map(|_| {
                let (world, done) = (Arc::clone(&world), Arc::clone(&done));
                thread::spawn(move || {
                    let mut reads = 0;
                    while !done.load(std::sync::atomic::Ordering::Relaxed) || reads == 0 {
                        world
                            .read_chunk(Dimension::Overworld, 1, 0)
                            .unwrap()
                            .unwrap();
                        reads += 1;
                    }
                })
            })
            .collect();
        // Every write appends a new chunk at the end of the file and points
        // its header entry past the old end; incompressible bytes keep each
        // one over a sector.
        let mut random = 0x2545_f491_4f6c_dd1d_u64;
        for slot in 2..1024 {
            let (x, z) = (slot % 32, slot / 32);
            let mut new = chunk(x);
            new.level_rest.insert("zPos".into(), fastnbt::Value::Int(z));
            let bytes: Vec<i8> = (0..6000)
                .map(|_| {
                    random ^= random << 13;
                    random ^= random >> 7;
                    random ^= random << 17;
                    random as i8
                })
                .collect();
            new.level_rest.insert(
                "Noise".into(),
                fastnbt::Value::ByteArray(fastnbt::ByteArray::new(bytes)),
            );
            world.write_chunk(Dimension::Overworld, x, z, &new).unwrap();
        }
        done.store(true, std::sync::atomic::Ordering::Relaxed);
        for reader in readers {
            reader.join().expect("a read failed while the file grew");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn four_threads_write_one_region_and_read_it_back() {
        let dir = std::env::temp_dir().join(format!("ferrite io threads {}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let world = WorldReader::open(&dir).unwrap();
        let mut loader = ChunkLoader::new(world, 64, 4).unwrap();
        let keys: Vec<ChunkKey> = (0..64)
            .map(|i| ChunkKey {
                dimension: Dimension::Overworld,
                x: i % 8,
                z: i / 8,
            })
            .collect();
        // Every chunk is new: read as missing, then filled and saved.
        for &key in &keys {
            loader.request(key).unwrap();
        }
        drain(&mut loader);
        for &key in &keys {
            let mut chunk = empty_chunk(key);
            chunk
                .level_rest
                .insert("xPos".into(), fastnbt::Value::Int(key.x));
            chunk
                .level_rest
                .insert("zPos".into(), fastnbt::Value::Int(key.z));
            for y in 0..(key.x + key.z * 8) {
                chunk.set_block(y % 16, y, 0, 1, 0).unwrap();
            }
            loader.entries.get_mut(&key).unwrap().state = ChunkState::Ready(Arc::new(chunk));
            assert!(loader.save(key).unwrap());
        }
        assert!(loader.flush().unwrap().is_empty());
        for &key in &keys {
            loader.unload(key);
            loader.request(key).unwrap();
        }
        drain(&mut loader);
        for &key in &keys {
            let Some(ChunkState::Ready(chunk)) = loader.state(key) else {
                panic!("{key:?} not read back");
            };
            let height = key.x + key.z * 8;
            for y in 0..64 {
                let id = chunk.block(y % 16, y, 0).unwrap().id;
                assert_eq!(id, u16::from(y < height), "{key:?} y {y}");
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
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

    #[test]
    fn map_features_control_generation_and_saved_chunks_take_precedence() {
        use crate::world::{generator::Generator, light::Light};
        use fastnbt::Value;
        use flate2::{Compression, write::GzEncoder};
        use std::io::Write;

        let dir = std::env::temp_dir().join(format!(
            "ferrite-map-features-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&dir).unwrap();
        assert!(WorldReader::open(&dir).unwrap().level_info().map_features);
        let key = ChunkKey {
            dimension: Dimension::Overworld,
            x: -26,
            z: 49,
        };
        let load = |enabled: bool| {
            let data = Value::Compound(HashMap::from([
                ("version".into(), Value::Int(19133)),
                ("RandomSeed".into(), Value::Long(12345)),
                ("MapFeatures".into(), Value::Byte(i8::from(enabled))),
            ]));
            let file = std::fs::File::create(dir.join("level.dat")).unwrap();
            let mut gzip = GzEncoder::new(file, Compression::default());
            gzip.write_all(&fastnbt::to_bytes(&HashMap::from([("Data", data)])).unwrap())
                .unwrap();
            gzip.finish().unwrap();
            let world = WorldReader::open(&dir).unwrap();
            let level = world.level_info();
            assert_eq!(level.map_features, enabled);
            let mut loader = ChunkLoader::with_generator(world, 8, 2, level.seed).unwrap();
            loader.request(key).unwrap();
            let deadline = Instant::now() + Duration::from_secs(120);
            while loader.outstanding() > 0 {
                loader.publish_ready(8);
                assert!(Instant::now() < deadline);
                thread::sleep(Duration::from_millis(1));
            }
            let Some(ChunkState::Ready(chunk)) = loader.state(key) else {
                panic!("missing test chunk");
            };
            (**chunk).clone()
        };
        let plain = load(false);
        assert_ne!(plain.block(1, 66, 1).unwrap().id, 85);
        let hut = load(true);
        assert_eq!(hut.block(1, 66, 1).unwrap().id, 85);
        assert!(hut.needs_initial_save);
        assert!(hut.terrain_populated && !hut.ready_for_client());

        let mut chunks = HashMap::from([((key.x, key.z), hut)]);
        let mut light = Light::new(true);
        light.tick_chunk(&mut chunks, key.x, key.z);
        assert!(!chunks[&(key.x, key.z)].ready_for_client());
        let generator = Generator::new(12345);
        for x in key.x - 2..=key.x + 2 {
            for z in key.z - 2..=key.z + 2 {
                chunks
                    .entry((x, z))
                    .or_insert_with(|| generator.chunk(x, z));
            }
        }
        light.tick_chunk(&mut chunks, key.x, key.z);
        let lit = &chunks[&(key.x, key.z)];
        assert!(lit.ready_for_client());
        WorldReader::open(&dir)
            .unwrap()
            .write_chunk(key.dimension, key.x, key.z, lit)
            .unwrap();
        let restored = load(false);
        assert!(!restored.needs_initial_save);
        assert!(restored.ready_for_client());
        assert_eq!(restored.biomes(), lit.biomes());
        for x in 0..16 {
            for z in 0..16 {
                for y in 0..256 {
                    assert_eq!(restored.block(x, y, z), lit.block(x, y, z));
                }
            }
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_missing_overworld_chunk_is_generated_the_same_on_every_thread() {
        let dir = std::env::temp_dir().join(format!("ferrite gen {}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let world = WorldReader::open(&dir).unwrap();
        let stored = ChunkKey {
            dimension: Dimension::Overworld,
            x: 0,
            z: 0,
        };
        let mut on_disk = empty_chunk(stored);
        on_disk
            .level_rest
            .insert("xPos".into(), fastnbt::Value::Int(0));
        on_disk
            .level_rest
            .insert("zPos".into(), fastnbt::Value::Int(0));
        on_disk.set_block(0, 255, 0, 49, 0).unwrap();
        world
            .write_chunk(Dimension::Overworld, 0, 0, &on_disk)
            .unwrap();

        let generated = ChunkKey {
            dimension: Dimension::Overworld,
            x: 3,
            z: -2,
        };
        let nether = ChunkKey {
            dimension: Dimension::Nether,
            ..generated
        };
        let column = |chunk: &Chunk| {
            let mut cells = Vec::new();
            for y in 0..256 {
                for z in 0..16 {
                    for x in 0..16 {
                        let block = chunk.block(x, y, z).unwrap();
                        if block.id != 0 {
                            cells.push((x, y, z, block.id, block.meta));
                        }
                    }
                }
            }
            cells
        };
        let load = |workers: usize| {
            let world = WorldReader::open(&dir).unwrap();
            let mut loader = ChunkLoader::with_generator(world, 8, workers, 42).unwrap();
            loader.request(stored).unwrap();
            loader.request(generated).unwrap();
            loader.request(nether).unwrap();
            let deadline = Instant::now() + Duration::from_secs(120);
            while loader.outstanding() != 0 {
                loader.publish_ready(8);
                assert!(Instant::now() < deadline, "generator did not finish");
                thread::sleep(Duration::from_millis(1));
            }
            let Some(ChunkState::Ready(stored_chunk)) = loader.state(stored) else {
                panic!("stored chunk was not read");
            };
            assert_eq!(stored_chunk.block(0, 255, 0).unwrap().id, 49);
            let Some(ChunkState::Ready(made)) = loader.state(generated) else {
                panic!("missing chunk was not generated");
            };
            assert!(made.terrain_populated);
            assert!(!made.light_populated);
            assert!(!made.ready_for_client());
            assert!(matches!(loader.state(nether), Some(ChunkState::Missing)));
            column(made)
        };

        let one = load(1);
        let four = load(4);
        assert_eq!(one, four);
        assert!(one.iter().any(|&(_, y, _, id, _)| y == 0 && id == 7));
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn writes_and_flushes_bypass_generation_backlog() {
        // A full generation backlog must not delay a write or a flush: the
        // disk thread forwards missing Overworld chunks to the CPU worker and
        // keeps processing writes and flushes while generation runs.
        let cache = TerrainCache::new(12345);
        let mut loader = ChunkLoader::with_workers_inner(
            32,
            1,
            |_| {
                (
                    Box::new(|_: ChunkKey| Ok(None)),
                    Box::new(|_: ChunkKey, _: &Chunk| Ok(())),
                )
            },
            Some(move |_| cache.worker()),
            false,
        )
        .unwrap();
        // Queue 32 distinct Overworld chunks; every read returns Ok(None), so
        // each is forwarded to the CPU worker and the generation backlog fills.
        for x in 0..32 {
            let key = ChunkKey {
                dimension: Dimension::Overworld,
                x,
                z: 0,
            };
            assert_eq!(loader.request(key).unwrap(), RequestStatus::Queued);
        }
        // Enqueue a write and flush it. The write must complete even though
        // the generation backlog is still pending.
        let key = ChunkKey {
            dimension: Dimension::Overworld,
            x: 0,
            z: 0,
        };
        loader.write(key, Arc::new(empty_chunk(key))).unwrap();
        assert!(loader.flush().unwrap().is_empty());
        // The write was processed: poll_writes cleared it from `unsaved`.
        assert!(loader.unsaved.is_empty());
        // The generation backlog is still pending: fewer than 32 completions
        // have arrived, because generation is slow relative to the write.
        let mut completed = 0;
        while let Ok(completion) = loader.completions.try_recv() {
            let _ = completion;
            completed += 1;
        }
        assert!(
            completed < 32,
            "generation backlog was unexpectedly drained"
        );
        // Dropping the loader must not process the entire backlog: it cancels
        // generation and joins the CPU worker within a bounded time.
        drop(loader);
    }
    #[test]
    fn cancellation_does_not_skip_queued_writes() {
        // A single disk thread and a single CPU worker. The first disk read
        // is blocked on a gate so the remaining reads and writes stay queued
        // behind it. Cancelling generation must not stop the disk loop: the
        // queued writes must still run, and flush/drop must finish in bounded
        // time even though the CPU worker has already stopped.
        let (gate_tx, gate_rx) = mpsc::channel::<()>();
        let (writes_tx, writes_rx) = mpsc::channel::<ChunkKey>();
        let mut gate_rx = Some(gate_rx);
        let mut loader = ChunkLoader::with_workers_inner(
            32,
            1,
            |_| {
                let gate_rx = gate_rx.take().unwrap();
                let writes_tx = writes_tx.clone();
                (
                    Box::new(move |key: ChunkKey| {
                        // Block the first read; later reads return Ok(None)
                        // and are forwarded to the CPU worker.
                        if key.x == 0 {
                            gate_rx.recv_timeout(TIMEOUT).unwrap();
                        }
                        Ok(None)
                    }),
                    Box::new(move |key: ChunkKey, _: &Chunk| {
                        writes_tx.send(key).unwrap();
                        Ok(())
                    }),
                )
            },
            Some(move |_| TerrainCache::new(12345).worker()),
            false,
        )
        .unwrap();
        // Queue several missing Overworld reads. The first blocks the disk
        // thread; the rest sit in the queue behind it.
        for x in 0..4 {
            let key = ChunkKey {
                dimension: Dimension::Overworld,
                x,
                z: 0,
            };
            assert_eq!(loader.request(key).unwrap(), RequestStatus::Queued);
        }
        // Queue a write behind the blocked read.
        let write_key = ChunkKey {
            dimension: Dimension::Overworld,
            x: 10,
            z: 0,
        };
        loader
            .write(write_key, Arc::new(empty_chunk(write_key)))
            .unwrap();
        // Cancel generation and stop the CPU worker before the disk thread
        // reaches the remaining reads. The CPU worker is woken by sending a
        // dummy request, then it observes the flag and exits.
        let (sender, cancelled, handle) = loader.cpu_workers.pop().unwrap();
        cancelled.store(true, Ordering::Relaxed);
        sender
            .send(Generation {
                request: Request {
                    key: write_key,
                    id: u64::MAX,
                },
                stored: None,
            })
            .unwrap();
        handle.join().unwrap();
        // Release the disk gate. The disk thread now processes the remaining
        // reads (forwarding to a dead CPU worker, which must not break the
        // loop) and then the queued write.
        gate_tx.send(()).unwrap();
        // The write must still be executed.
        assert_eq!(writes_rx.recv_timeout(TIMEOUT).unwrap(), write_key);
        let (finished, wait) = mpsc::channel();
        let join = thread::spawn(move || {
            assert!(loader.flush().unwrap().is_empty());
            drop(loader);
            finished.send(()).unwrap();
        });
        wait.recv_timeout(TIMEOUT).expect("flush or drop stalled");
        join.join().unwrap();
    }
    #[test]
    fn flush_detects_lost_ack() {
        // A disk thread that exits without answering its flush must not hang
        // `flush`: the original `done` sender is dropped, so `recv` returns
        // an error once every disk thread has stopped.
        let mut loader = ChunkLoader::with_reader(1, |_| Ok(None)).unwrap();
        // Replace the disk queue with a fresh channel whose receiver we own,
        // so the real disk thread is gone and no one will answer the flush.
        let (tx, rx) = mpsc::channel::<Job>();
        loader.jobs[0] = tx;
        // A fake worker receives the flush and drops it without answering.
        let worker = thread::spawn(move || {
            let Job::Flush(_done) = rx.recv_timeout(TIMEOUT).unwrap() else {
                panic!("expected a flush job");
            };
            // Drop `_done` without sending an ack.
        });
        let (finished, wait) = mpsc::channel();
        let join = thread::spawn(move || {
            assert!(loader.flush().is_err());
            drop(loader);
            finished.send(()).unwrap();
        });
        wait.recv_timeout(TIMEOUT).expect("flush or drop stalled");
        join.join().unwrap();
        worker.join().unwrap();
    }
}
