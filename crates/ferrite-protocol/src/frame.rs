//! Framing from S04 §2: `Length: VarInt | Packet ID: VarInt | Payload`.
//! Length covers the ID and payload. Protocol 5 has no compression envelope.

use crate::{DecodeError, read_varint, write_varint};

/// One decoded frame: packet ID and the raw payload after it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub id: i32,
    pub payload: Vec<u8>,
}

/// Encodes a packet as a complete frame ready to be written to the socket.
pub fn encode_frame(id: i32, payload: &[u8]) -> Vec<u8> {
    let mut body = Vec::with_capacity(payload.len() + 5);
    write_varint(&mut body, id);
    body.extend_from_slice(payload);
    let length = i32::try_from(body.len()).expect("frame longer than i32::MAX");
    let mut out = Vec::with_capacity(body.len() + 5);
    write_varint(&mut out, length);
    out.extend_from_slice(&body);
    out
}

/// Reassembles frames from an arbitrary split of the TCP byte stream.
///
/// A read may return part of a frame or several frames; feed every chunk with
/// [`FrameDecoder::feed`] and drain [`FrameDecoder::next_frame`] until `Ok(None)`.
#[derive(Debug)]
pub struct FrameDecoder {
    buffer: Vec<u8>,
    max_frame_len: usize,
}

impl FrameDecoder {
    /// `max_frame_len` limits `Length` (ID plus payload) before the body is buffered.
    pub fn new(max_frame_len: usize) -> Self {
        Self {
            buffer: Vec::new(),
            max_frame_len,
        }
    }

    pub fn set_max_frame_len(&mut self, max_frame_len: usize) {
        self.max_frame_len = max_frame_len;
    }

    pub fn feed(&mut self, bytes: &[u8]) {
        self.buffer.extend_from_slice(bytes);
    }

    /// Bytes received but not yet returned as frames.
    pub fn buffered(&self) -> &[u8] {
        &self.buffer
    }

    pub fn next_frame(&mut self) -> Result<Option<Frame>, DecodeError> {
        let Some((length, prefix)) = read_varint(&self.buffer)? else {
            return Ok(None);
        };
        let body_len = usize::try_from(length)
            .ok()
            .filter(|&n| n >= 1 && n <= self.max_frame_len)
            .ok_or(DecodeError::BadFrameLength(length))?;
        if self.buffer.len() < prefix + body_len {
            return Ok(None);
        }
        let body = &self.buffer[prefix..prefix + body_len];
        let (id, id_len) = read_varint(body)?.ok_or(DecodeError::UnexpectedEnd)?;
        if id < 0 {
            return Err(DecodeError::BadPacketId(id));
        }
        let frame = Frame {
            id,
            payload: body[id_len..].to_vec(),
        };
        self.buffer.drain(..prefix + body_len);
        Ok(Some(frame))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // S04 §4/§5 vectors captured from vanilla 1.7.10.
    const HANDSHAKE_STATUS: [u8; 16] = [
        0x0f, 0x00, 0x05, 0x09, b'1', b'2', b'7', b'.', b'0', b'.', b'0', b'.', b'1', 0x63, 0xdd,
        0x01,
    ];
    const REQUEST: [u8; 2] = [0x01, 0x00];
    const PING: [u8; 10] = [0x09, 0x01, 1, 2, 3, 4, 5, 6, 7, 8];

    fn all_frames(decoder: &mut FrameDecoder) -> Vec<Frame> {
        std::iter::from_fn(|| decoder.next_frame().unwrap()).collect()
    }

    #[test]
    fn encodes_reference_vectors() {
        assert_eq!(encode_frame(0x00, &HANDSHAKE_STATUS[2..]), HANDSHAKE_STATUS);
        assert_eq!(encode_frame(0x00, &[]), REQUEST);
        assert_eq!(encode_frame(0x01, &PING[2..]), PING);
    }

    #[test]
    fn decodes_several_frames_from_one_segment() {
        let mut decoder = FrameDecoder::new(256);
        decoder.feed(&[HANDSHAKE_STATUS.as_slice(), &REQUEST, &PING].concat());
        let frames = all_frames(&mut decoder);
        assert_eq!(frames.len(), 3);
        assert_eq!(
            frames[0],
            Frame {
                id: 0,
                payload: HANDSHAKE_STATUS[2..].to_vec()
            }
        );
        assert_eq!(
            frames[1],
            Frame {
                id: 0,
                payload: vec![]
            }
        );
        assert_eq!(
            frames[2],
            Frame {
                id: 1,
                payload: vec![1, 2, 3, 4, 5, 6, 7, 8]
            }
        );
        assert!(decoder.buffered().is_empty());
    }

    #[test]
    fn decodes_frames_fed_one_byte_at_a_time() {
        let stream = [HANDSHAKE_STATUS.as_slice(), &REQUEST, &PING].concat();
        let mut decoder = FrameDecoder::new(256);
        let mut frames = Vec::new();
        for byte in stream {
            decoder.feed(&[byte]);
            frames.extend(all_frames(&mut decoder));
        }
        assert_eq!(frames.iter().map(|f| f.id).collect::<Vec<_>>(), [0, 0, 1]);
    }

    #[test]
    fn multi_byte_length_prefix_split_across_reads() {
        let payload = vec![0xab; 300];
        let frame = encode_frame(0x00, &payload);
        assert_eq!(&frame[..2], &[0xad, 0x02]); // 301 = ID + payload
        let mut decoder = FrameDecoder::new(1024);
        decoder.feed(&frame[..1]);
        assert_eq!(decoder.next_frame(), Ok(None));
        decoder.feed(&frame[1..]);
        assert_eq!(decoder.next_frame(), Ok(Some(Frame { id: 0, payload })));
    }

    #[test]
    fn rejects_bad_lengths_and_ids() {
        let reject = |bytes: &[u8], max: usize| {
            let mut decoder = FrameDecoder::new(max);
            decoder.feed(bytes);
            decoder.next_frame()
        };
        assert_eq!(reject(&[0x00], 16), Err(DecodeError::BadFrameLength(0)));
        assert_eq!(
            reject(&[0xff, 0xff, 0xff, 0xff, 0x0f], 16),
            Err(DecodeError::BadFrameLength(-1))
        );
        assert_eq!(reject(&[0x11], 16), Err(DecodeError::BadFrameLength(17)));
        assert_eq!(
            reject(&[0x80, 0x80, 0x80, 0x80, 0x80, 0x01], 16),
            Err(DecodeError::VarIntTooLong)
        );
        assert_eq!(
            reject(&[0x05, 0xff, 0xff, 0xff, 0xff, 0x0f], 16),
            Err(DecodeError::BadPacketId(-1))
        );
        // The length is checked before the body arrives.
        assert_eq!(
            reject(&[0xff, 0xff, 0x7f], 4096),
            Err(DecodeError::BadFrameLength(2_097_151))
        );
    }
}
