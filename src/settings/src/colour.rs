/// "#RRGGBB" or "#RRGGBBAA" as 0xAARRGGBB.
pub fn parse_colour(text: &str) -> Option<u32> {
    let digits = text.strip_prefix('#')?;
    if digits.len() != 6 && digits.len() != 8 {
        return None;
    }
    let mut rgba = 0u32;
    for byte in digits.bytes() {
        rgba = rgba << 4 | char::from(byte).to_digit(16)?;
    }
    Some(if digits.len() == 6 {
        0xFF00_0000 | rgba
    } else {
        (rgba & 0xFF) << 24 | rgba >> 8
    })
}
