#![forbid(unsafe_code)]

pub mod api_hosts;
pub mod archive;
mod backlog;
pub mod confinement;
pub mod installer;
pub mod marketplace;
pub mod media;
pub use hikari_minisign as minisign;

pub(crate) fn protocol_public_key(
    key: &hikari_plugin_protocol::manifest::MinisignPublicKey,
) -> hikari_minisign::PublicKey {
    hikari_minisign::PublicKey {
        id: key.key_id.to_le_bytes(),
        key: key.key,
    }
}
pub mod net;
pub mod output;
pub mod package;
pub mod package_file;
pub mod permission_text;
pub mod popups;
pub mod process;
pub mod program_clean_up;
pub mod program_downloads;
pub mod programs;
pub mod qml_imports;
pub mod registry_bridge;
pub mod secrets;
pub mod suggestions;
pub mod sync_bridge;
mod zip;
