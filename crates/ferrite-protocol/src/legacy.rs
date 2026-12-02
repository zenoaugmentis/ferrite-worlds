//! Legacy server-list ping (pre-1.7 clients). It is not framed: the client
//! opens with byte `0xFE` (optionally followed by `0x01` and more data) and the
//! server answers with a kick packet `0xFF`, a UTF-16 length and a UTF-16BE
//! string, then closes. A 1.7.10 client only uses it as a fallback.
//!
//! Observed on the vanilla 1.7.10 stand: `FE 01` is answered with
//! `§1\0127\01.7.10\0<motd>\0<online>\0<max>`.

use crate::VERSION_NAME;

/// First byte of a legacy ping. A framed packet cannot start with it in
/// practice: it would announce a frame longer than any pre-play limit.
pub const LEGACY_PING_BYTE: u8 = 0xfe;
const KICK_BYTE: u8 = 0xff;
/// Protocol number vanilla 1.7.10 reports in the legacy reply.
const LEGACY_PROTOCOL: u32 = 127;

/// The reply to a legacy ping. `extended` is true when anything followed the
/// `0xFE` byte (1.4–1.6 clients send `FE 01 ...`); a bare `FE` (beta 1.8–1.3)
/// gets the older `motd§online§max` form. As in vanilla 1.7.10, the MOTD is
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
    fn bare_reply_uses_section_separators() {
        let reply = encode_legacy_status("M§x", 1, 2, false);
        let text: Vec<u16> = reply[3..]
            .chunks(2)
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect();
        assert_eq!(String::from_utf16(&text).unwrap(), "M§x§1§2");
    }
}
