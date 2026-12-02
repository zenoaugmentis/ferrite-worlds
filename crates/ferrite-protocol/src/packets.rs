//! Pre-play packets of protocol 5 (S04 §4–§6).

use crate::{
    DecodeError, PROTOCOL_VERSION, PayloadReader, PayloadWriter, VERSION_NAME, encode_frame,
    write_json_string,
};

/// C→S Handshake ID in the Handshaking state.
pub const HANDSHAKE_ID: i32 = 0x00;
/// C→S Status Request and S→C Status Response.
pub const STATUS_REQUEST_ID: i32 = 0x00;
pub const STATUS_RESPONSE_ID: i32 = 0x00;
/// C→S Ping and S→C Pong in the Status state.
pub const PING_ID: i32 = 0x01;
pub const PONG_ID: i32 = 0x01;
/// C→S Login Start and S→C Disconnect in the Login state.
pub const LOGIN_START_ID: i32 = 0x00;
pub const LOGIN_DISCONNECT_ID: i32 = 0x00;
/// S→C Login Success; the next packet is in the Play state.
pub const LOGIN_SUCCESS_ID: i32 = 0x02;

/// Reason vanilla 1.7.10 sends when `max-players` are online.
pub const SERVER_FULL: &str = "The server is full!";

/// Vanilla 1.7.10 limits the handshake address to 255 characters.
pub const MAX_SERVER_ADDRESS_CHARS: usize = 255;
/// Vanilla 1.7.10 limits the Login Start name to 16 characters.
pub const MAX_USERNAME_CHARS: usize = 16;

/// Reason vanilla 1.7.10 sends to a client with protocol below 5.
pub const OUTDATED_CLIENT: &str = "Outdated client! Please use 1.7.10";
/// Reason vanilla 1.7.10 sends to a client with protocol above 5.
pub const OUTDATED_SERVER: &str = "Outdated server! I'm still on 1.7.10";

/// State requested by the Handshake `Next State` field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NextState {
    Status,
    Login,
    /// Any other value. Vanilla closes the connection.
    Other(i32),
}

/// C→S `0x00` Handshake.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Handshake {
    pub protocol_version: i32,
    pub server_address: String,
    pub server_port: u16,
    pub next_state: NextState,
}

impl Handshake {
    pub fn decode(payload: &[u8]) -> Result<Self, DecodeError> {
        let mut reader = PayloadReader::new(payload);
        let protocol_version = reader.varint()?;
        let server_address = reader.string(MAX_SERVER_ADDRESS_CHARS)?.to_owned();
        let server_port = reader.unsigned_short()?;
        let next_state = match reader.varint()? {
            1 => NextState::Status,
            2 => NextState::Login,
            other => NextState::Other(other),
        };
        reader.finish()?;
        Ok(Self {
            protocol_version,
            server_address,
            server_port,
            next_state,
        })
    }

    pub fn encode(&self) -> Vec<u8> {
        let next_state = match self.next_state {
            NextState::Status => 1,
            NextState::Login => 2,
            NextState::Other(value) => value,
        };
        let payload = PayloadWriter::new()
            .varint(self.protocol_version)
            .string(&self.server_address)
            .unsigned_short(self.server_port)
            .varint(next_state)
            .into_bytes();
        encode_frame(HANDSHAKE_ID, &payload)
    }
}

/// The login refusal vanilla 1.7.10 sends right after a Login Handshake with
/// another protocol version, before Login Start. `None` for protocol 5.
pub fn version_rejection(protocol_version: i32) -> Option<&'static str> {
    match protocol_version.cmp(&PROTOCOL_VERSION) {
        std::cmp::Ordering::Less => Some(OUTDATED_CLIENT),
        std::cmp::Ordering::Greater => Some(OUTDATED_SERVER),
        std::cmp::Ordering::Equal => None,
    }
}

/// C→S `0x00` Status Request: empty payload.
pub fn decode_status_request(payload: &[u8]) -> Result<(), DecodeError> {
    PayloadReader::new(payload).finish()
}

/// C→S `0x01` Ping: one Long, echoed back unchanged in Pong.
pub fn decode_ping(payload: &[u8]) -> Result<i64, DecodeError> {
    let mut reader = PayloadReader::new(payload);
    let token = reader.long()?;
    reader.finish()?;
    Ok(token)
}

/// S→C `0x01` Pong frame.
pub fn encode_pong(token: i64) -> Vec<u8> {
    encode_frame(PONG_ID, &PayloadWriter::new().long(token).into_bytes())
}

/// Server list data reported in Status Response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerStatus {
    pub motd: String,
    pub players_online: u32,
    pub players_max: u32,
}

impl ServerStatus {
    /// JSON in vanilla's field order and form: `description` is a plain string
    /// and `version.protocol` is always 5, whatever the client sent.
    pub fn to_json(&self) -> String {
        let mut json = String::from("{\"description\":");
        write_json_string(&mut json, &self.motd);
        json.push_str(&format!(
            ",\"players\":{{\"max\":{},\"online\":{}}},\"version\":{{\"name\":",
            self.players_max, self.players_online
        ));
        write_json_string(&mut json, VERSION_NAME);
        json.push_str(&format!(",\"protocol\":{PROTOCOL_VERSION}}}}}"));
        json
    }

    /// S→C `0x00` Status Response frame.
    pub fn encode_response(&self) -> Vec<u8> {
        encode_frame(
            STATUS_RESPONSE_ID,
            &PayloadWriter::new().string(&self.to_json()).into_bytes(),
        )
    }
}

/// C→S `0x00` Login Start: the player name.
pub fn decode_login_start(payload: &[u8]) -> Result<String, DecodeError> {
    let mut reader = PayloadReader::new(payload);
    let name = reader.string(MAX_USERNAME_CHARS)?.to_owned();
    reader.finish()?;
    Ok(name)
}

/// S→C `0x00` Login Disconnect frame with a plain-text reason, serialized as
/// vanilla does for a text chat component: a JSON string.
pub fn encode_login_disconnect(reason: &str) -> Vec<u8> {
    let mut json = String::new();
    write_json_string(&mut json, reason);
    encode_frame(
        LOGIN_DISCONNECT_ID,
        &PayloadWriter::new().string(&json).into_bytes(),
    )
}

/// S→C `0x02` Login Success. `uuid` is the hyphenated text form, as vanilla
/// 1.7.10 sends it (36 characters).
pub fn encode_login_success(uuid: &str, username: &str) -> Vec<u8> {
    let payload = PayloadWriter::new()
        .string(uuid)
        .string(username)
        .into_bytes();
    encode_frame(LOGIN_SUCCESS_ID, &payload)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FrameDecoder;

    #[test]
    fn login_success_matches_vanilla_length() {
        // Body length 47 for S07Probe on the vanilla stand.
        let frame = encode_login_success("8ff71c5e-9c16-3b85-9d87-4fc0105abacd", "S07Probe");
        assert_eq!(frame[0] as usize, 47);
        assert_eq!(frame[1], 0x02);
    }

    fn single_frame(bytes: &[u8]) -> crate::Frame {
        let mut decoder = FrameDecoder::new(1 << 16);
        decoder.feed(bytes);
        let frame = decoder.next_frame().unwrap().unwrap();
        assert!(decoder.buffered().is_empty());
        frame
    }

    #[test]
    fn handshake_matches_s04_vector() {
        let handshake = Handshake {
            protocol_version: 5,
            server_address: "127.0.0.1".into(),
            server_port: 25565,
            next_state: NextState::Status,
        };
        let bytes = handshake.encode();
        assert_eq!(
            bytes,
            [
                0x0f, 0x00, 0x05, 0x09, b'1', b'2', b'7', b'.', b'0', b'.', b'0', b'.', b'1', 0x63,
                0xdd, 0x01
            ]
        );
        assert_eq!(
            Handshake::decode(&single_frame(&bytes).payload),
            Ok(handshake)
        );
    }

    #[test]
    fn handshake_rejects_trailing_and_long_address() {
        let mut payload = PayloadWriter::new()
            .varint(5)
            .string("a")
            .unsigned_short(1)
            .varint(1)
            .into_bytes();
        payload.push(0);
        assert_eq!(
            Handshake::decode(&payload),
            Err(DecodeError::TrailingBytes(1))
        );
        let long = "a".repeat(256);
        let payload = PayloadWriter::new()
            .varint(5)
            .string(&long)
            .unsigned_short(1)
            .varint(1)
            .into_bytes();
        assert_eq!(
            Handshake::decode(&payload),
            Err(DecodeError::BadStringLength(256))
        );
    }

    #[test]
    fn status_response_is_byte_identical_to_vanilla() {
        let status = ServerStatus {
            motd: "A Minecraft Server".into(),
            players_online: 0,
            players_max: 20,
        };
        let expected = r#"{"description":"A Minecraft Server","players":{"max":20,"online":0},"version":{"name":"1.7.10","protocol":5}}"#;
        assert_eq!(status.to_json(), expected);
        let frame = single_frame(&status.encode_response());
        assert_eq!(frame.id, STATUS_RESPONSE_ID);
        // Body length observed on the vanilla stand: 111 (ID + VarInt + 109 bytes).
        assert_eq!(frame.payload.len() + 1, 111);
    }

    #[test]
    fn ping_pong_echo_token() {
        let token = 0x0102_0304_0506_0708;
        assert_eq!(decode_ping(&[1, 2, 3, 4, 5, 6, 7, 8]), Ok(token));
        assert_eq!(encode_pong(token), [0x09, 0x01, 1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(decode_ping(&[1, 2, 3]), Err(DecodeError::UnexpectedEnd));
        assert_eq!(
            decode_status_request(&[0]),
            Err(DecodeError::TrailingBytes(1))
        );
    }

    #[test]
    fn version_rejections_match_vanilla() {
        assert_eq!(version_rejection(4), Some(OUTDATED_CLIENT));
        assert_eq!(version_rejection(6), Some(OUTDATED_SERVER));
        assert_eq!(version_rejection(5), None);
        // Body lengths observed on the vanilla stand: 38 and 45.
        assert_eq!(
            single_frame(&encode_login_disconnect(OUTDATED_CLIENT))
                .payload
                .len()
                + 1,
            38
        );
        let frame = single_frame(&encode_login_disconnect(OUTDATED_SERVER));
        assert_eq!(frame.payload.len() + 1, 45);
        assert_eq!(
            PayloadReader::new(&frame.payload).string(100),
            Ok("\"Outdated server! I\\u0027m still on 1.7.10\"")
        );
    }

    #[test]
    fn login_start_name_limit() {
        let payload = PayloadWriter::new().string("S04Probe").into_bytes();
        assert_eq!(decode_login_start(&payload), Ok("S04Probe".to_owned()));
        let payload = PayloadWriter::new().string(&"x".repeat(17)).into_bytes();
        assert_eq!(
            decode_login_start(&payload),
            Err(DecodeError::BadStringLength(17))
        );
    }
}
