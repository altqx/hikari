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
