#![forbid(unsafe_code)]

pub mod analytics;
pub mod star_prompt;

pub use analytics::{
    AI_VERSION_PROPERTIES, AiVersionsProvider, Analytics, AnalyticsConfig,
    BUILTIN_KARAOKE_TEMPLATER, BatchRequest, BatchResponse, BatchTransport, DEFAULT_ENDPOINT,
    FIRST_FLUSH_MS, FLUSH_INTERVAL_MS, FRAME_BUCKETS, FrameCounter, MAX_BATCH_SIZE, MAX_BYTES,
    MAX_EVENTS, MAX_LAYOUT_CHANGES, PendingBatch, StartFacts, WHAT_IS_SENT_URL, arch_id,
    conforming, conforms, do_not_track, frame_bucket, os_id, panel_id, scale_bucket,
    screens_bucket, session_bucket, time_bucket,
};
pub use star_prompt::{REPOSITORY_URL, StarPrompt, StarPromptConfig};

/// Generates a random RFC 4122 version 4 UUID from the OS CSPRNG.
pub fn uuid_v4() -> String {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).expect("OS CSPRNG unavailable");
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        bytes[0],
        bytes[1],
        bytes[2],
        bytes[3],
        bytes[4],
        bytes[5],
        bytes[6],
        bytes[7],
        bytes[8],
        bytes[9],
        bytes[10],
        bytes[11],
        bytes[12],
        bytes[13],
        bytes[14],
        bytes[15],
    )
}
