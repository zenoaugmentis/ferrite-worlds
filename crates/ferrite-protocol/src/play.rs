//! The Play packets needed to keep a 1.7.10 client in the game (D05):
//! Join Game (S04 §7), Spawn Position, Player Position And Look, Keep Alive
//! and Disconnect. IDs and layouts follow the vanilla capture in `docs/D05.md`.

use crate::{DecodeError, PayloadReader, PayloadWriter, encode_frame, write_json_string};

/// S→C and C→S Keep Alive (one Int).
pub const KEEP_ALIVE_ID: i32 = 0x00;
pub const JOIN_GAME_ID: i32 = 0x01;
pub const TIME_UPDATE_ID: i32 = 0x03;
pub const SOUND_EFFECT_ID: i32 = 0x29;
pub const SPAWN_POSITION_ID: i32 = 0x05;
pub const PLAYER_POSITION_AND_LOOK_ID: i32 = 0x08;
pub const CHUNK_DATA_ID: i32 = 0x21;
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

/// S→C `0x21` Chunk Data: `Int x, Int z, Bool ground-up, UShort primary,
/// UShort add, Int length` and the zlib data. Ground-up with an empty
/// primary bitmap unloads the column on the client; vanilla still sends the
/// compressed biome array then.
pub fn encode_chunk_data(
    x: i32,
    z: i32,
    ground_up: bool,
    primary_bitmap: u16,
    add_bitmap: u16,
    compressed: &[u8],
) -> Vec<u8> {
    let length = i32::try_from(compressed.len()).expect("chunk data longer than i32::MAX");
    let payload = PayloadWriter::new()
        .int(x)
        .int(z)
        .boolean(ground_up)
        .unsigned_short(primary_bitmap)
        .unsigned_short(add_bitmap)
        .int(length)
        .bytes(compressed)
        .into_bytes();
    encode_frame(CHUNK_DATA_ID, &payload)
}

/// C→S `0x03` Player (on ground only).
pub const PLAYER_ID: i32 = 0x03;
/// C→S `0x04` Player Position: feet X, feet Y, stance (eye Y), Z, on ground.
pub const PLAYER_POSITION_ID: i32 = 0x04;
/// C→S `0x05` Player Look: yaw, pitch, on ground.
pub const PLAYER_LOOK_ID: i32 = 0x05;
/// C→S `0x06` Player Position And Look.
pub const PLAYER_POSITION_LOOK_ID: i32 = 0x06;

/// One of the C→S Player packets `0x03`–`0x06`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlayerMovement {
    /// Feet X, feet Y, stance (eye Y) and Z.
    pub position: Option<(f64, f64, f64, f64)>,
    /// Yaw and pitch in degrees.
    pub look: Option<(f32, f32)>,
    pub on_ground: bool,
}

/// Decodes a C→S Player packet; `None` for other packet IDs.
pub fn decode_player_movement(
    id: i32,
    payload: &[u8],
) -> Option<Result<PlayerMovement, DecodeError>> {
    let (has_position, has_look) = match id {
        PLAYER_ID => (false, false),
        PLAYER_POSITION_ID => (true, false),
        PLAYER_LOOK_ID => (false, true),
        PLAYER_POSITION_LOOK_ID => (true, true),
        _ => return None,
    };
    let mut reader = PayloadReader::new(payload);
    let mut read = || {
        let position = if has_position {
            Some((
                reader.double()?,
                reader.double()?,
                reader.double()?,
                reader.double()?,
            ))
        } else {
            None
        };
        let look = if has_look {
            Some((reader.float()?, reader.float()?))
        } else {
            None
        };
        let on_ground = reader.boolean()?;
        Ok(PlayerMovement {
            position,
            look,
            on_ground,
        })
    };
    let movement = read();
    Some(movement.and_then(|movement| reader.finish().map(|()| movement)))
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

/// S→C `0x03` Time Update: the world age and the time of day. A clock
/// that stands still (`doDaylightCycle` false) goes as a negative time of
/// day, -1 for 0, as vanilla's `S03PacketTimeUpdate` sends it.
pub fn encode_time_update(world_age: i64, time_of_day: i64, daylight_cycle: bool) -> Vec<u8> {
    let time_of_day = match (daylight_cycle, time_of_day) {
        (true, time) => time,
        (false, 0) => -1,
        (false, time) => -time,
    };
    let payload = PayloadWriter::new()
        .long(world_age)
        .long(time_of_day)
        .into_bytes();
    encode_frame(TIME_UPDATE_ID, &payload)
}

/// S→C `0x29` Sound Effect: a named sound at a point. Coordinates go as
/// eighths of a block, pitch as `pitch * 63` in 0..=255, as vanilla's
/// `S29PacketSoundEffect` writes them.
pub fn encode_sound_effect(name: &str, x: f64, y: f64, z: f64, volume: f32, pitch: f32) -> Vec<u8> {
    let payload = PayloadWriter::new()
        .string(name)
        .int((x * 8.0) as i32)
        .int((y * 8.0) as i32)
        .int((z * 8.0) as i32)
        .float(volume)
        .unsigned_byte(((pitch * 63.0) as i32).clamp(0, 255) as u8)
        .into_bytes();
    encode_frame(SOUND_EFFECT_ID, &payload)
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
    fn player_movement_packets() {
        // Captured from the vanilla client on the S09 stand (D09).
        let mut position = Vec::new();
        for value in [466.69999998807907_f64, 4.0, 5.62, -550.5] {
            position.extend(value.to_be_bytes());
        }
        position.push(1);
        let decoded = decode_player_movement(PLAYER_POSITION_ID, &position)
            .unwrap()
            .unwrap();
        assert_eq!(
            decoded.position,
            Some((466.69999998807907, 4.0, 5.62, -550.5))
        );
        assert!(decoded.on_ground && decoded.look.is_none());
        let look = [0x42, 0xb4, 0, 0, 0xc1, 0x20, 0, 0, 0];
        let decoded = decode_player_movement(PLAYER_LOOK_ID, &look)
            .unwrap()
            .unwrap();
        assert_eq!(decoded.look, Some((90.0, -10.0)));
        assert_eq!(
            decode_player_movement(PLAYER_ID, &[1, 0]).unwrap(),
            Err(DecodeError::TrailingBytes(1))
        );
        assert!(decode_player_movement(0x0a, &[]).is_none());
    }

    #[test]
    fn chunk_unload_layout() {
        // S09 capture: unload of column (25, -37), biomes of plains.
        let frame = encode_chunk_data(
            25,
            -37,
            true,
            0,
            0,
            &[
                0x78, 0x9c, 0x63, 0x64, 0x1c, 0xd9, 0x00, 0x00, 0x81, 0x80, 0x01, 0x01,
            ],
        );
        let mut decoder = FrameDecoder::new(MAX_PLAY_FRAME);
        decoder.feed(&frame);
        let decoded = decoder.next_frame().unwrap().unwrap();
        assert_eq!(decoded.id, CHUNK_DATA_ID);
        assert_eq!(
            decoded.payload[..17],
            [
                0, 0, 0, 0x19, 0xff, 0xff, 0xff, 0xdb, 1, 0, 0, 0, 0, 0, 0, 0, 12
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
        let time = encode_time_update(24_000, 6000, true);
        assert_eq!(body_len(&time), 17);
        assert_eq!(
            &time[time.len() - 16..],
            [0, 0, 0, 0, 0, 0, 0x5d, 0xc0, 0, 0, 0, 0, 0, 0, 0x17, 0x70]
        );
        let still = encode_time_update(1, 6000, false);
        assert_eq!(&still[still.len() - 8..], (-6000_i64).to_be_bytes());
        let still = encode_time_update(1, 0, false);
        assert_eq!(&still[still.len() - 8..], (-1_i64).to_be_bytes());
    }
}
