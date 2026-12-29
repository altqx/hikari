/// Generates a random RFC 4122 version 4 UUID, panicking when the OS CSPRNG is unavailable.
pub fn uuid_v4() -> String {
    try_uuid_v4().expect("OS CSPRNG unavailable")
}

/// Generates a random RFC 4122 version 4 UUID from the OS CSPRNG.
pub fn try_uuid_v4() -> Result<String, getrandom::Error> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes)?;
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex = format!("{:032x}", u128::from_be_bytes(bytes));
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    ))
}
