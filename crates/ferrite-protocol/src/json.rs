//! Minimal JSON string output, matching how vanilla 1.7.10 (Gson with its
//! default HTML-safe escaping) writes Status Response and Disconnect reasons.

/// Appends `value` as a JSON string literal.
///
/// Like Gson's default writer it escapes `"`, `\`, control characters,
/// U+2028/U+2029 and the HTML-sensitive `<`, `>`, `&`, `=`, `'` as `\uXXXX`.
pub fn write_json_string(out: &mut String, value: &str) {
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            '<' | '>' | '&' | '=' | '\'' | '\u{2028}' | '\u{2029}' | '\0'..='\u{1f}' => {
                out.push_str(&format!("\\u{:04x}", ch as u32));
            }
            _ => out.push(ch),
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::write_json_string;

    fn json(value: &str) -> String {
        let mut out = String::new();
        write_json_string(&mut out, value);
        out
    }

    #[test]
    fn escapes_like_gson() {
        assert_eq!(json("A Minecraft Server"), "\"A Minecraft Server\"");
        assert_eq!(json("I'm \"x\" \\ y"), "\"I\\u0027m \\\"x\\\" \\\\ y\"");
        assert_eq!(json("<a&b=c>"), "\"\\u003ca\\u0026b\\u003dc\\u003e\"");
        assert_eq!(json("a\nb\tc\u{1}"), "\"a\\nb\\tc\\u0001\"");
        assert_eq!(json("§cМир\u{2028}"), "\"§cМир\\u2028\"");
    }
}
