//! The Play packets needed to keep a 1.7.10 client in the game (D05):
//! Join Game (S04 §7), Spawn Position, Player Position And Look, Keep Alive
//! and Disconnect. IDs and layouts follow the vanilla capture in `docs/D05.md`.

use crate::{DecodeError, PayloadReader, PayloadWriter, encode_frame, write_json_string};

/// S→C and C→S Keep Alive (one Int).
pub const KEEP_ALIVE_ID: i32 = 0x00;
pub const JOIN_GAME_ID: i32 = 0x01;
pub const SPAWN_POSITION_ID: i32 = 0x05;
pub const PLAYER_POSITION_AND_LOOK_ID: i32 = 0x08;
pub const MAP_CHUNK_BULK_ID: i32 = 0x26;
pub const DISCONNECT_ID: i32 = 0x40;

/// Vanilla 1.7.10 puts at most 5 columns in one Map Chunk Bulk and sends one
/// such packet per player per tick.
pub const MAX_BULK_COLUMNS: usize = 5;

/// Placement of one column inside a Map Chunk Bulk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BulkColumn {
    pub x: i32,
    pub z: i32,
    pub primary_bitmap: u16,
    pub add_bitmap: u16,
}

/// S→C `0x26` Map Chunk Bulk: `Short` column count, `Int` compressed length,
/// `Bool` sky light, the zlib stream of all columns (ground-up, in the same
/// order), then per column `Int x, Int z, UShort primary, UShort add` (S07).
pub fn encode_map_chunk_bulk(
    sky_light: bool,
    compressed: &[u8],
    columns: &[BulkColumn],
) -> Vec<u8> {
    let count = i16::try_from(columns.len()).expect("too many columns in one bulk");
    let length = i32::try_from(compressed.len()).expect("bulk data longer than i32::MAX");
    let mut payload = PayloadWriter::new()
        .short(count)
        .int(length)
        .boolean(sky_light)
        .bytes(compressed);
    for column in columns {
        payload = payload
            .int(column.x)
            .int(column.z)
            .unsigned_short(column.primary_bitmap)
            .unsigned_short(column.add_bitmap);
    }
    encode_frame(MAP_CHUNK_BULK_ID, &payload.into_bytes())
}

/// Vanilla's limit for one frame: the largest 3-byte VarInt.
pub const MAX_PLAY_FRAME: usize = 2_097_151;

/// Eye height that vanilla 1.7.10 adds to the feet Y in S→C Position And
/// Look (a float in the game, hence the f32 widening).
pub const PLAYER_EYE_HEIGHT: f64 = 1.62_f32 as f64;

/// Reason vanilla 1.7.10 gives the older session when the same player logs in again.
pub const DUPLICATE_LOGIN: &str = "You logged in from another location";
/// Reason vanilla 1.7.10 gives every player when the server stops.
pub const SERVER_CLOSED: &str = "Server closed";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GameMode {
    Survival = 0,
    Creative = 1,
    Adventure = 2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dimension {
    Nether = -1,
    Overworld = 0,
    End = 1,
}

/// S→C `0x01` Join Game: the first Play packet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoinGame {
    pub entity_id: i32,
    pub game_mode: GameMode,
    pub hardcore: bool,
    pub dimension: Dimension,
    /// 0 peaceful … 3 hard.
    pub difficulty: u8,
    pub max_players: u8,
    /// `default`, `flat`, `largeBiomes` or `amplified`.
    pub level_type: String,
}

impl JoinGame {
    pub fn encode(&self) -> Vec<u8> {
        // The hardcore flag is bit 3 of the game mode byte.
        let game_mode = self.game_mode as u8 | if self.hardcore { 0x08 } else { 0 };
        let payload = PayloadWriter::new()
            .int(self.entity_id)
            .unsigned_byte(game_mode)
            .byte(self.dimension as i8)
            .unsigned_byte(self.difficulty)
            .unsigned_byte(self.max_players)
            .string(&self.level_type)
            .into_bytes();
        encode_frame(JOIN_GAME_ID, &payload)
    }
}

/// S→C `0x05` Spawn Position: the compass target, in block coordinates.
pub fn encode_spawn_position(x: i32, y: i32, z: i32) -> Vec<u8> {
    let payload = PayloadWriter::new().int(x).int(y).int(z).into_bytes();
    encode_frame(SPAWN_POSITION_ID, &payload)
}

/// S→C `0x08` Player Position And Look, absolute. `y` is the feet position;
/// the packet carries the eye position, as vanilla sends it. The client
/// closes the "Downloading terrain" screen on the first one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlayerPosition {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub yaw: f32,
    pub pitch: f32,
    pub on_ground: bool,
}

impl PlayerPosition {
    pub fn encode(&self) -> Vec<u8> {
        let payload = PayloadWriter::new()
            .double(self.x)
            .double(self.y + PLAYER_EYE_HEIGHT)
            .double(self.z)
            .float(self.yaw)
            .float(self.pitch)
            .boolean(self.on_ground)
            .into_bytes();
        encode_frame(PLAYER_POSITION_AND_LOOK_ID, &payload)
    }
}

pub fn encode_keep_alive(id: i32) -> Vec<u8> {
    encode_frame(KEEP_ALIVE_ID, &PayloadWriter::new().int(id).into_bytes())
}

/// C→S `0x00` Keep Alive: the ID the client echoes back.
pub fn decode_keep_alive(payload: &[u8]) -> Result<i32, DecodeError> {
    let mut reader = PayloadReader::new(payload);
    let id = reader.int()?;
    reader.finish()?;
    Ok(id)
}

/// S→C `0x40` Disconnect in Play, with a plain-text reason as a JSON string.
pub fn encode_disconnect(reason: &str) -> Vec<u8> {
    let mut json = String::new();
    write_json_string(&mut json, reason);
    encode_frame(
        DISCONNECT_ID,
        &PayloadWriter::new().string(&json).into_bytes(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FrameDecoder;

    fn body_len(frame: &[u8]) -> usize {
        let mut decoder = FrameDecoder::new(MAX_PLAY_FRAME);
        decoder.feed(frame);
        let decoded = decoder.next_frame().unwrap().unwrap();
        assert!(decoder.buffered().is_empty());
        decoded.payload.len() + 1
    }

    #[test]
    fn join_game_matches_vanilla_layout() {
        let join = JoinGame {
            entity_id: 0,
            game_mode: GameMode::Survival,
            hardcore: false,
            dimension: Dimension::Overworld,
            difficulty: 1,
            max_players: 20,
            level_type: "flat".into(),
        };
        let frame = join.encode();
        // Body length 14 with level type "flat" on the vanilla stand (S07).
        assert_eq!(body_len(&frame), 14);
        assert_eq!(
            &frame[1..],
            &[0x01, 0, 0, 0, 0, 0, 0, 1, 20, 4, b'f', b'l', b'a', b't']
        );
        // Hardcore sets bit 3; the Nether is -1.
        let hard = JoinGame {
            hardcore: true,
            dimension: Dimension::Nether,
            ..join
        };
        assert_eq!(&hard.encode()[6..8], &[0x08, 0xff]);
    }

    #[test]
    fn position_carries_eye_height_like_vanilla() {
        let position = PlayerPosition {
            x: 589.5,
            y: 4.0,
            z: 1551.5,
            yaw: 0.0,
            pitch: 0.0,
            on_ground: false,
        };
        let frame = position.encode();
        // Body length 34 and Y 5.620000004768372 on the vanilla stand (S07).
        assert_eq!(body_len(&frame), 34);
        let y = f64::from_be_bytes(frame[10..18].try_into().unwrap());
        assert_eq!(y, 5.620000004768372);
    }

    #[test]
    fn map_chunk_bulk_layout_matches_s07() {
        let columns = [
            BulkColumn {
                x: 37,
                z: 96,
                primary_bitmap: 1,
                add_bitmap: 0,
            },
            BulkColumn {
                x: -1,
                z: -2,
                primary_bitmap: 0x8001,
                add_bitmap: 0x8000,
            },
        ];
        let frame = encode_map_chunk_bulk(true, &[0xaa; 3], &columns);
        let mut decoder = FrameDecoder::new(MAX_PLAY_FRAME);
        decoder.feed(&frame);
        let decoded = decoder.next_frame().unwrap().unwrap();
        assert_eq!(decoded.id, MAP_CHUNK_BULK_ID);
        // S07: 1 ID + 7 header + compressed + 12 per column.
        assert_eq!(decoded.payload.len() + 1, 1 + 7 + 3 + 2 * 12);
        assert_eq!(
            &decoded.payload[..10],
            &[0, 2, 0, 0, 0, 3, 1, 0xaa, 0xaa, 0xaa]
        );
        assert_eq!(
            &decoded.payload[10..22],
            &[0, 0, 0, 37, 0, 0, 0, 96, 0, 1, 0, 0]
        );
        assert_eq!(
            &decoded.payload[22..],
            &[
                0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xfe, 0x80, 0x01, 0x80, 0x00
            ]
        );
    }

    #[test]
    fn keep_alive_and_disconnect() {
        assert_eq!(encode_keep_alive(0x0102_0304), [0x05, 0x00, 1, 2, 3, 4]);
        assert_eq!(decode_keep_alive(&[1, 2, 3, 4]), Ok(0x0102_0304));
        assert_eq!(
            decode_keep_alive(&[1, 2, 3]),
            Err(DecodeError::UnexpectedEnd)
        );
        let frame = encode_disconnect(DUPLICATE_LOGIN);
        assert_eq!(frame[1], 0x40);
        assert_eq!(&frame[3..], b"\"You logged in from another location\"");
        assert_eq!(body_len(&encode_spawn_position(1, 2, 3)), 13);
    }
}
