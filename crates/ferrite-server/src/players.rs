//! Who is online: offline identities, entity IDs and one session per player.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex};

use ferrite_protocol::play::PlayerPosition;
use ferrite_server::world::Chunk;
use md5::{Digest, Md5};
use tokio::sync::{mpsc, watch};

/// Messages from the world thread to one player's connection task. Kicks
/// and teleports do not go through this queue: see [`Joined::kicked`] and
/// [`Joined::position`].
#[derive(Debug)]
pub enum Outgoing {
    /// Send these columns in one Map Chunk Bulk, then report `batch` back
    /// as written ([`crate::game::WorldRequest::Written`]).
    Chunks {
        batch: u64,
        columns: Vec<ChunkColumn>,
    },
    /// Unload these columns on the client (D09).
    Unload(Vec<UnloadColumn>),
    /// Encoded packets to write as they are: block changes, effects (D10).
    Frames(Vec<u8>),
}

/// A column that left the player's view, with the biomes vanilla repeats
/// in the unload packet.
#[derive(Debug, Clone)]
pub struct UnloadColumn {
    pub x: i32,
    pub z: i32,
    pub biomes: Box<[u8; 256]>,
}

/// A loaded chunk on its way to a player.
#[derive(Clone)]
pub struct ChunkColumn {
    pub x: i32,
    pub z: i32,
    pub chunk: Arc<Chunk>,
}

impl fmt::Debug for ChunkColumn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ChunkColumn({}, {})", self.x, self.z)
    }
}

/// Offline-mode UUID: version 3 (MD5) of `OfflinePlayer:<name>`, in the
/// hyphenated form vanilla 1.7.10 sends in Login Success (S07).
pub fn offline_uuid(name: &str) -> String {
    let mut bytes: [u8; 16] = Md5::digest(format!("OfflinePlayer:{name}").as_bytes()).into();
    bytes[6] = (bytes[6] & 0x0f) | 0x30; // version 3
    bytes[8] = (bytes[8] & 0x3f) | 0x80; // RFC 4122 variant
    let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SessionId(u64);

/// A player admitted by [`Players::join`].
#[derive(Debug)]
pub struct Joined {
    pub session: SessionId,
    pub uuid: String,
    pub entity_id: i32,
    pub outbox: mpsc::Receiver<Outgoing>,
    /// The sending end of `outbox`, for the world thread.
    pub sender: mpsc::Sender<Outgoing>,
    /// Becomes `Some(reason)` when the server disconnects this session. It is
    /// separate from `outbox`, so a kick arrives even when chunks fill it.
    pub kicked: watch::Receiver<Option<String>>,
    /// The sending end of `kicked`, for the world thread (D09 kicks).
    pub kick: Arc<watch::Sender<Option<String>>>,
    /// The latest Player Position And Look the world wants the client to
    /// take; only the newest matters, so it never queues behind chunks.
    pub position: watch::Receiver<Option<PlayerPosition>>,
    pub position_sender: watch::Sender<Option<PlayerPosition>>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum JoinError {
    Full,
}

struct Entry {
    session: SessionId,
    kick: Arc<watch::Sender<Option<String>>>,
}

#[derive(Default)]
struct Inner {
    by_uuid: HashMap<String, Entry>,
    next_entity_id: i32,
    next_session: u64,
}

pub struct Players {
    inner: Mutex<Inner>,
    max_players: u32,
}

impl Players {
    pub fn new(max_players: u32) -> Self {
        Self {
            inner: Mutex::default(),
            max_players,
        }
    }

    pub fn max_players(&self) -> u32 {
        self.max_players
    }

    pub fn online(&self) -> u32 {
        let count = self.lock().by_uuid.len();
        u32::try_from(count).unwrap_or(u32::MAX)
    }

    /// Admits a player. As in vanilla 1.7.10 the server-full check counts the
    /// players already online, and a session with the same identity is told
    /// to disconnect ("You logged in from another location") and replaced.
    pub fn join(&self, name: &str) -> Result<Joined, JoinError> {
        let uuid = offline_uuid(name);
        let mut inner = self.lock();
        if inner.by_uuid.len() >= self.max_players as usize {
            return Err(JoinError::Full);
        }
        let (sender, outbox) = mpsc::channel(16);
        let session = SessionId(inner.next_session);
        inner.next_session += 1;
        let entity_id = inner.next_entity_id;
        inner.next_entity_id = inner.next_entity_id.wrapping_add(1);
        let (kick, kicked) = watch::channel(None);
        let kick = Arc::new(kick);
        let (position_sender, position) = watch::channel(None);
        let entry = Entry {
            session,
            kick: Arc::clone(&kick),
        };
        if let Some(previous) = inner.by_uuid.insert(uuid.clone(), entry) {
            // The value stays readable after the sender is dropped here.
            let reason = ferrite_protocol::play::DUPLICATE_LOGIN.to_owned();
            previous.kick.send_replace(Some(reason));
        }
        Ok(Joined {
            session,
            uuid,
            entity_id,
            outbox,
            sender,
            kicked,
            kick,
            position,
            position_sender,
        })
    }

    /// Removes the player unless a newer session already replaced it.
    pub fn leave(&self, uuid: &str, session: SessionId) {
        let mut inner = self.lock();
        if inner
            .by_uuid
            .get(uuid)
            .is_some_and(|entry| entry.session == session)
        {
            inner.by_uuid.remove(uuid);
        }
    }

    pub fn disconnect_all(&self, reason: &str) {
        for entry in self.lock().by_uuid.values() {
            entry.kick.send_replace(Some(reason.to_owned()));
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        // A panic while holding the lock cannot leave the map half-updated.
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offline_uuids_match_vanilla() {
        // Login Success of the vanilla 1.7.10 stand (D05 capture).
        assert_eq!(
            offline_uuid("DupProbe"),
            "8ff71c5e-9c16-3b85-9d87-4fc0105abacd"
        );
        assert_ne!(offline_uuid("Steve"), offline_uuid("steve"));
    }

    #[test]
    fn duplicate_login_replaces_the_older_session() {
        let players = Players::new(20);
        let first = players.join("Alex").unwrap();
        // The world thread filled the first session's queue with chunks.
        while first
            .sender
            .try_send(Outgoing::Chunks {
                batch: 0,
                columns: Vec::new(),
            })
            .is_ok()
        {}
        let second = players.join("Alex").unwrap();
        assert_eq!(players.online(), 1);
        assert_ne!(first.entity_id, second.entity_id);
        assert_eq!(
            first.kicked.borrow().as_deref(),
            Some("You logged in from another location")
        );
        assert_eq!(*second.kicked.borrow(), None);
        // The older session leaving must not remove the newer one.
        players.leave(&first.uuid, first.session);
        assert_eq!(players.online(), 1);
        players.leave(&second.uuid, second.session);
        assert_eq!(players.online(), 0);
    }

    #[test]
    fn full_server_refuses_new_players() {
        let players = Players::new(1);
        let _alex = players.join("Alex").unwrap();
        assert_eq!(players.join("Steve").unwrap_err(), JoinError::Full);
        // Vanilla counts the online session even for the same player.
        assert_eq!(players.join("Alex").unwrap_err(), JoinError::Full);
    }
}
