#![forbid(unsafe_code)]

pub mod activity;
pub mod ipc;
pub mod presence;

pub use activity::{
    Activity, Choices, PresenceTexts, ProjectChoice, ProjectChoiceKind, Scene, WORKSPACE_PRESETS,
    compose, link_url_valid,
};
pub use ipc::{IpcConnection, IpcTransport, LocalSocketTransport};
pub use presence::{
    DiscordPresence, PresenceConfig, PresenceOptions, SITE_URL, TabState, WorkspaceState,
};

pub(crate) fn uuid_v4() -> String {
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
