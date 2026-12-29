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
