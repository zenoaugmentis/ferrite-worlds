//! Field types from S04 §2: VarInt, String, Unsigned Short, Long.

use crate::DecodeError;

const VARINT_MAX_BYTES: usize = 5;

/// Appends `value` as a VarInt: 7-bit groups, least significant first,
/// high bit marks continuation. Negative values take 5 bytes (no ZigZag).
pub fn write_varint(out: &mut Vec<u8>, value: i32) {
    let mut rest = value as u32;
    loop {
        let part = (rest & 0x7f) as u8;
        rest >>= 7;
        if rest == 0 {
            out.push(part);
            return;
        }
        out.push(part | 0x80);
    }
}

/// Number of bytes [`write_varint`] produces for `value`.
pub fn varint_len(value: i32) -> usize {
    let bits = 32 - (value as u32).leading_zeros() as usize;
    bits.div_ceil(7).max(1)
}

/// Reads a VarInt from the start of `bytes`.
///
/// Returns `Ok(None)` when the bytes end inside an otherwise valid VarInt,
/// so a stream decoder can wait for more input. On success returns the value
/// and the number of bytes consumed.
pub fn read_varint(bytes: &[u8]) -> Result<Option<(i32, usize)>, DecodeError> {
    let mut value: u32 = 0;
    for (index, &byte) in bytes.iter().take(VARINT_MAX_BYTES).enumerate() {
        if index == VARINT_MAX_BYTES - 1 && byte & 0xf0 != 0 {
            // The fifth byte may only carry the top 4 bits and no continuation.
            return Err(DecodeError::VarIntTooLong);
        }
        value |= u32::from(byte & 0x7f) << (7 * index);
        if byte & 0x80 == 0 {
            return Ok(Some((value as i32, index + 1)));
        }
    }
    if bytes.len() >= VARINT_MAX_BYTES {
        Err(DecodeError::VarIntTooLong)
    } else {
        Ok(None)
    }
}

/// Sequential reader over one packet payload. Every packet decoder ends with
/// [`PayloadReader::finish`], so trailing bytes are an error, as in the S04 probe.
#[derive(Debug)]
pub struct PayloadReader<'a> {
    bytes: &'a [u8],
}

impl<'a> PayloadReader<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Self { bytes }
    }

    fn take(&mut self, count: usize) -> Result<&'a [u8], DecodeError> {
        if self.bytes.len() < count {
            return Err(DecodeError::UnexpectedEnd);
        }
        let (head, tail) = self.bytes.split_at(count);
        self.bytes = tail;
        Ok(head)
    }

    pub fn varint(&mut self) -> Result<i32, DecodeError> {
        match read_varint(self.bytes)? {
            Some((value, used)) => {
                self.bytes = &self.bytes[used..];
                Ok(value)
            }
            None => Err(DecodeError::UnexpectedEnd),
        }
    }

    pub fn unsigned_byte(&mut self) -> Result<u8, DecodeError> {
        Ok(self.take(1)?[0])
    }

    pub fn byte(&mut self) -> Result<i8, DecodeError> {
        Ok(self.take(1)?[0] as i8)
    }

    pub fn short(&mut self) -> Result<i16, DecodeError> {
        let bytes = self.take(2)?;
        Ok(i16::from_be_bytes([bytes[0], bytes[1]]))
    }

    pub fn bytes(&mut self, count: usize) -> Result<&'a [u8], DecodeError> {
        self.take(count)
    }

    pub fn unsigned_short(&mut self) -> Result<u16, DecodeError> {
        let bytes = self.take(2)?;
        Ok(u16::from_be_bytes([bytes[0], bytes[1]]))
    }

    pub fn long(&mut self) -> Result<i64, DecodeError> {
        let bytes = self.take(8)?;
        Ok(i64::from_be_bytes(bytes.try_into().expect("8 bytes")))
    }

    pub fn int(&mut self) -> Result<i32, DecodeError> {
        let bytes = self.take(4)?;
        Ok(i32::from_be_bytes(bytes.try_into().expect("4 bytes")))
    }

    pub fn double(&mut self) -> Result<f64, DecodeError> {
        let bytes = self.take(8)?;
        Ok(f64::from_be_bytes(bytes.try_into().expect("8 bytes")))
    }

    pub fn float(&mut self) -> Result<f32, DecodeError> {
        let bytes = self.take(4)?;
        Ok(f32::from_be_bytes(bytes.try_into().expect("4 bytes")))
    }

    /// A Boolean byte: vanilla reads any non-zero value as true.
    pub fn boolean(&mut self) -> Result<bool, DecodeError> {
        Ok(self.take(1)?[0] != 0)
    }

    /// Reads a VarInt-prefixed UTF-8 string of at most `max_chars` characters.
    /// The byte length is limited to `max_chars * 4` before any bytes are read.
    pub fn string(&mut self, max_chars: usize) -> Result<&'a str, DecodeError> {
        let length = self.varint()?;
        let byte_len = usize::try_from(length).map_err(|_| DecodeError::BadStringLength(length))?;
        if byte_len > max_chars.saturating_mul(4) {
            return Err(DecodeError::BadStringLength(length));
        }
        let text =
            std::str::from_utf8(self.take(byte_len)?).map_err(|_| DecodeError::InvalidUtf8)?;
        if text.chars().count() > max_chars {
            return Err(DecodeError::BadStringLength(length));
        }
        Ok(text)
    }

    pub fn finish(self) -> Result<(), DecodeError> {
        match self.bytes.len() {
            0 => Ok(()),
            n => Err(DecodeError::TrailingBytes(n)),
        }
    }
}

/// Builds a packet payload field by field.
#[derive(Debug, Default)]
pub struct PayloadWriter {
    bytes: Vec<u8>,
}

impl PayloadWriter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn varint(mut self, value: i32) -> Self {
        write_varint(&mut self.bytes, value);
        self
    }

    pub fn unsigned_short(mut self, value: u16) -> Self {
        self.bytes.extend_from_slice(&value.to_be_bytes());
        self
    }

    pub fn long(mut self, value: i64) -> Self {
        self.bytes.extend_from_slice(&value.to_be_bytes());
        self
    }

    pub fn int(mut self, value: i32) -> Self {
        self.bytes.extend_from_slice(&value.to_be_bytes());
        self
    }

    pub fn short(mut self, value: i16) -> Self {
        self.bytes.extend_from_slice(&value.to_be_bytes());
        self
    }

    /// Raw bytes with no length prefix.
    pub fn bytes(mut self, value: &[u8]) -> Self {
        self.bytes.extend_from_slice(value);
        self
    }

    pub fn unsigned_byte(mut self, value: u8) -> Self {
        self.bytes.push(value);
        self
    }

    pub fn byte(mut self, value: i8) -> Self {
        self.bytes.extend_from_slice(&value.to_be_bytes());
        self
    }

    pub fn boolean(mut self, value: bool) -> Self {
        self.bytes.push(u8::from(value));
        self
    }

    pub fn float(mut self, value: f32) -> Self {
        self.bytes.extend_from_slice(&value.to_be_bytes());
        self
    }

    pub fn double(mut self, value: f64) -> Self {
        self.bytes.extend_from_slice(&value.to_be_bytes());
        self
    }

    pub fn string(mut self, value: &str) -> Self {
        let length = i32::try_from(value.len()).expect("string longer than i32::MAX bytes");
        write_varint(&mut self.bytes, length);
        self.bytes.extend_from_slice(value.as_bytes());
        self
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode(value: i32) -> Vec<u8> {
        let mut out = Vec::new();
        write_varint(&mut out, value);
        out
    }

    #[test]
    fn varint_boundaries_round_trip() {
        let cases: &[(i32, &[u8])] = &[
            (0, &[0x00]),
            (1, &[0x01]),
            (127, &[0x7f]),
            (128, &[0x80, 0x01]),
            (255, &[0xff, 0x01]),
            (25565, &[0xdd, 0xc7, 0x01]),
            (2_097_151, &[0xff, 0xff, 0x7f]),
            (i32::MAX, &[0xff, 0xff, 0xff, 0xff, 0x07]),
            (-1, &[0xff, 0xff, 0xff, 0xff, 0x0f]),
            (i32::MIN, &[0x80, 0x80, 0x80, 0x80, 0x08]),
        ];
        for &(value, bytes) in cases {
            assert_eq!(encode(value), bytes, "encode {value}");
            assert_eq!(varint_len(value), bytes.len(), "len {value}");
            assert_eq!(
                read_varint(bytes),
                Ok(Some((value, bytes.len()))),
                "decode {value}"
            );
        }
    }

    #[test]
    fn varint_incomplete_and_overlong() {
        assert_eq!(read_varint(&[]), Ok(None));
        assert_eq!(read_varint(&[0x80, 0x80]), Ok(None));
        assert_eq!(
            read_varint(&[0x80, 0x80, 0x80, 0x80, 0x80]),
            Err(DecodeError::VarIntTooLong)
        );
        assert_eq!(
            read_varint(&[0xff, 0xff, 0xff, 0xff, 0x10]),
            Err(DecodeError::VarIntTooLong)
        );
        assert_eq!(
            read_varint(&[0x80, 0x80, 0x80, 0x80, 0x80, 0x00]),
            Err(DecodeError::VarIntTooLong)
        );
    }

    #[test]
    fn string_limits_and_utf8() {
        let bytes = PayloadWriter::new().string("Ферр").into_bytes();
        let mut reader = PayloadReader::new(&bytes);
        assert_eq!(reader.string(4), Ok("Ферр"));
        reader.finish().unwrap();

        // 4 characters but 8 bytes: counted by characters, not bytes.
        assert_eq!(
            PayloadReader::new(&bytes).string(3),
            Err(DecodeError::BadStringLength(8))
        );
        assert_eq!(
            PayloadReader::new(&[0x02, 0xc3, 0x28]).string(16),
            Err(DecodeError::InvalidUtf8)
        );
        assert_eq!(
            PayloadReader::new(&[0x05, b'a']).string(16),
            Err(DecodeError::UnexpectedEnd)
        );
        let negative = [0xff, 0xff, 0xff, 0xff, 0x0f];
        assert_eq!(
            PayloadReader::new(&negative).string(16),
            Err(DecodeError::BadStringLength(-1))
        );
    }

    #[test]
    fn fixed_width_fields_are_big_endian() {
        let bytes = PayloadWriter::new()
            .unsigned_short(25565)
            .long(0x0102_0304_0506_0708)
            .into_bytes();
        assert_eq!(bytes, [0x63, 0xdd, 1, 2, 3, 4, 5, 6, 7, 8]);
        let mut reader = PayloadReader::new(&bytes);
        assert_eq!(reader.unsigned_short(), Ok(25565));
        assert_eq!(reader.long(), Ok(0x0102_0304_0506_0708));
        reader.finish().unwrap();
    }

    #[test]
    fn trailing_bytes_are_rejected() {
        let mut reader = PayloadReader::new(&[0x01, 0x02]);
        reader.varint().unwrap();
        assert_eq!(reader.finish(), Err(DecodeError::TrailingBytes(1)));
    }
}
