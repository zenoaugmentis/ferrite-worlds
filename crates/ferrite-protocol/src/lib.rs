//! Minecraft Java Edition 1.7.10, protocol 5: wire types, framing and the
//! packets of Handshaking, Status, Login and the start of Play.
//!
//! The crate does no I/O. Callers feed received bytes into [`FrameDecoder`]
//! and write the byte vectors produced by [`encode_frame`]. The contract is
//! `docs/specs/protocol-5.md` (S04).

mod error;
mod frame;
pub mod interact;
mod json;
pub mod legacy;
pub mod packets;
pub mod play;
mod types;

pub use error::DecodeError;
pub use frame::{Frame, FrameDecoder, encode_frame};
pub use json::write_json_string;
pub use types::{PayloadReader, PayloadWriter, read_varint, varint_len, write_varint};

/// The only protocol version this crate speaks: Minecraft 1.7.10.
pub const PROTOCOL_VERSION: i32 = 5;
/// The version name vanilla 1.7.10 reports in Status Response.
pub const VERSION_NAME: &str = "1.7.10";
