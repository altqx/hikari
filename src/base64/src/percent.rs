/// Decodes the `%XX` escapes of `text`. A malformed escape stays as it is, and bytes that aren't
/// UTF-8 become U+FFFD.
pub fn decode_lossy(text: &str) -> String {
    String::from_utf8_lossy(&unescape(text).bytes).into_owned()
}

/// Decodes the `%XX` escapes of `text`; returns `None` for a malformed escape or a result that
/// isn't UTF-8.
pub fn decode_strict(text: &str) -> Option<String> {
    let unescaped = unescape(text);
    if unescaped.malformed {
        return None;
    }
    String::from_utf8(unescaped.bytes).ok()
}

struct Unescaped {
    bytes: Vec<u8>,
    malformed: bool,
}

fn unescape(text: &str) -> Unescaped {
    let mut bytes = Vec::with_capacity(text.len());
    let mut malformed = false;
    let mut rest = text.as_bytes();
    while let [first, after @ ..] = rest {
        if *first == b'%' {
            if let Some(byte) = escaped_byte(after) {
                bytes.push(byte);
                rest = &after[2..];
                continue;
            }
            malformed = true;
        }
        bytes.push(*first);
        rest = after;
    }
    Unescaped { bytes, malformed }
}

fn escaped_byte(after: &[u8]) -> Option<u8> {
    let high = hex_digit(*after.first()?)?;
    let low = hex_digit(*after.get(1)?)?;
    Some((high << 4) | low)
}

fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}
