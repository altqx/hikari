#![forbid(unsafe_code)]

pub mod activity;
pub mod ipc;
pub mod presence;

pub use activity::{
    ACTIVITY_ORDER, Activity, Choices, DETAILS_SETTING, PROJECT_SETTING, ProjectChoice,
    ProjectChoiceKind, SHOW_SETTING, STATE_SETTING, Scene, activity_from_key, activity_key,
    activity_label, compose, episode_in, link_url_valid, preset_label, shown_activity,
};
pub use ipc::{
    DiscordIpc, IpcConnection, IpcMessage, IpcTransport, LocalSocketTransport, MAX_PAYLOAD, Opcode,
    ReadStatus, decode, default_candidates, encode,
};
pub use presence::{
    DEFAULT_CLIENT_ID, DiscordPresence, PresenceConfig, SITE_URL, TabState, WorkspacePresenceState,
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
