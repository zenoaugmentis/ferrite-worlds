use std::fmt;

/// A malformed or disallowed byte sequence. After any of these the
/// connection cannot be resynchronised and must be closed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecodeError {
    /// A VarInt used more than 5 bytes or does not fit in 32 bits.
    VarIntTooLong,
    /// The payload ended before a field was complete.
    UnexpectedEnd,
    /// A frame length is zero, negative or larger than the allowed limit.
    BadFrameLength(i32),
    /// A packet ID is negative.
    BadPacketId(i32),
    /// A string length is negative or over its limit, in bytes or characters.
    BadStringLength(i32),
    /// String bytes are not valid UTF-8.
    InvalidUtf8,
    /// Bytes remained after the last field of a packet.
    TrailingBytes(usize),
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::VarIntTooLong => write!(f, "VarInt longer than 5 bytes or over 32 bits"),
            Self::UnexpectedEnd => write!(f, "packet truncated"),
            Self::BadFrameLength(n) => write!(f, "invalid frame length {n}"),
            Self::BadPacketId(n) => write!(f, "invalid packet ID {n}"),
            Self::BadStringLength(n) => write!(f, "invalid string length {n}"),
            Self::InvalidUtf8 => write!(f, "string is not valid UTF-8"),
            Self::TrailingBytes(n) => write!(f, "{n} trailing payload bytes"),
        }
    }
}

impl std::error::Error for DecodeError {}
