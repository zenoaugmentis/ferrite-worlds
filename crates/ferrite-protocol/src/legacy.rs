//! Legacy server-list ping (pre-1.7 clients). It is not framed: the client
//! opens with byte `0xFE` (optionally followed by `0x01` and more data) and the
//! server answers with a kick packet `0xFF`, a UTF-16 length and a UTF-16BE
//! string, then closes. A 1.7.10 client only uses it as a fallback.
//!
//! Observed on the vanilla 1.7.10 stand: `FE 01` is answered with
//! `§1\0127\01.7.10\0<motd>\0<online>\0<max>`.

use crate::VERSION_NAME;

/// First byte of a legacy ping. It is also a valid first byte of a VarInt
/// frame length (for example `FE 01` is 254), so see [`classify`].
pub const LEGACY_PING_BYTE: u8 = 0xfe;
const LEGACY_EXTENDED_BYTE: u8 = 0x01;
/// Plugin-message byte that starts the 1.6 extension of the request.
const LEGACY_PLUGIN_BYTE: u8 = 0xfa;
const KICK_BYTE: u8 = 0xff;

/// What the first bytes of a connection are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Opening {
    /// Not decidable yet: wait for more bytes.
    NeedMore,
    /// A legacy ping; answer with [`encode_legacy_status`].
    Legacy { extended: bool },
    /// An ordinary framed packet.
    Framed,
}

/// Decides whether a connection starts with a legacy ping, from the bytes
/// received so far. The answer does not depend on how TCP split them.
///
/// `more_may_follow` is false once the client stopped sending (a short wait
/// expired or the stream ended); a pending prefix then counts as the request.
///
/// - `FE` alone: beta 1.8–1.3 ping.
/// - `FE 01`: 1.4–1.5 ping; `FE 01 FA ...`: 1.6 ping.
/// - `FE xx` with `xx != 01`, or `FE 01 xx` with `xx != FA`: a frame whose
///   VarInt length starts with `FE`. A frame of length 254 starts `FE 01 00`
///   (Handshake ID); vanilla 1.7.10 also treats it as a frame.
pub fn classify(prefix: &[u8], more_may_follow: bool) -> Opening {
    match prefix {
        [] => Opening::NeedMore,
        [first, ..] if *first != LEGACY_PING_BYTE => Opening::Framed,
        [_] if more_may_follow => Opening::NeedMore,
        [_] => Opening::Legacy { extended: false },
        [_, second, ..] if *second != LEGACY_EXTENDED_BYTE => Opening::Framed,
        [_, _] if more_may_follow => Opening::NeedMore,
        [_, _] => Opening::Legacy { extended: true },
        [_, _, third, ..] if *third == LEGACY_PLUGIN_BYTE => Opening::Legacy { extended: true },
        _ => Opening::Framed,
    }
}
/// Protocol number vanilla 1.7.10 reports in the legacy reply.
const LEGACY_PROTOCOL: u32 = 127;

/// The reply to a legacy ping. `extended` comes from [`classify`]: 1.4–1.6
/// clients (`FE 01 ...`) get the `§1` form, a bare `FE` (beta 1.8–1.3) gets
/// the older `motd§online§max` form. As in vanilla 1.7.10, the MOTD is
/// sent unchanged in both forms, even when it contains `§`.
pub fn encode_legacy_status(motd: &str, online: u32, max: u32, extended: bool) -> Vec<u8> {
    let text = if extended {
        format!("§1\0{LEGACY_PROTOCOL}\0{VERSION_NAME}\0{motd}\0{online}\0{max}")
    } else {
        format!("{motd}§{online}§{max}")
    };
    let units: Vec<u16> = text.encode_utf16().collect();
    let length = u16::try_from(units.len()).unwrap_or(u16::MAX);
    let mut out = Vec::with_capacity(3 + units.len() * 2);
    out.push(KICK_BYTE);
    out.extend_from_slice(&length.to_be_bytes());
    for unit in units.iter().take(usize::from(length)) {
        out.extend_from_slice(&unit.to_be_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extended_reply_matches_vanilla_capture() {
        let reply = encode_legacy_status("A Minecraft Server", 0, 20, true);
        let mut expected = vec![0xff, 0x00, 0x25];
        for unit in "§1\u{0}127\u{0}1.7.10\u{0}A Minecraft Server\u{0}0\u{0}20".encode_utf16() {
            expected.extend_from_slice(&unit.to_be_bytes());
        }
        assert_eq!(reply, expected);
    }

    #[test]
    fn classify_does_not_depend_on_read_boundaries() {
        use Opening::*;
        // Waiting for more bytes, then deciding once the client went quiet.
        assert_eq!(classify(&[0xfe], true), NeedMore);
        assert_eq!(classify(&[0xfe], false), Legacy { extended: false });
        assert_eq!(classify(&[0xfe, 0x01], true), NeedMore);
        assert_eq!(classify(&[0xfe, 0x01], false), Legacy { extended: true });
        // 1.6 request: decided by the plugin byte, whatever follows.
        assert_eq!(
            classify(&[0xfe, 0x01, 0xfa], true),
            Legacy { extended: true }
        );
        // Frames whose VarInt length starts with FE: 254 = FE 01, 382 = FE 02.
        assert_eq!(classify(&[0xfe, 0x01, 0x00], true), Framed);
        assert_eq!(classify(&[0xfe, 0x02], true), Framed);
        assert_eq!(classify(&[0x0f, 0x00], true), Framed);
        assert_eq!(classify(&[], true), NeedMore);
    }

    #[test]
    fn handshake_of_254_bytes_is_a_frame() {
        // ID 1 + version 1 + address (2 + 247) + port 2 + state 1 = 254 bytes.
        let address = "x".repeat(247);
        let handshake = crate::packets::Handshake {
            protocol_version: 5,
            server_address: address,
            server_port: 25565,
            next_state: crate::packets::NextState::Status,
        }
        .encode();
        assert_eq!(&handshake[..3], &[0xfe, 0x01, 0x00]);
        assert_eq!(classify(&handshake, true), Opening::Framed);
    }

    #[test]
    fn bare_reply_uses_section_separators() {
        let reply = encode_legacy_status("M§x", 1, 2, false);
        let text: Vec<u16> = reply[3..]
            .chunks(2)
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect();
        assert_eq!(String::from_utf16(&text).unwrap(), "M§x§1§2");
    }
}
