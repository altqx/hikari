#![deny(unsafe_op_in_unsafe_fn)]

pub mod crash;
pub mod credentials;
pub mod private_pipe;
pub mod protocol_channel;
pub mod reveal;
pub mod screen_sampler;
pub mod single_instance;
pub mod user_alone;

pub use crash::{
    CRASH_MONITOR_FLAG, CrashError, CrashGuard, discover_pending_dumps, install_panic_record_hook,
    run_crash_monitor_server, run_crash_monitor_server_with_poll_timeout, write_panic_record,
};
pub use credentials::{CredentialError, FileKeyStore, OsCredentialStore};
pub use private_pipe::{PipeAdmitsFn, PrivatePipeServer, PrivatePipeStream, channel_problem};
pub use protocol_channel::{ProtocolWriter, protect_protocol_channel};
pub use reveal::{select_in_folder, wide_native_path};
pub use screen_sampler::{NativeScreenSampler, PortalPickOutcome};
pub use single_instance::{
    AcquireOutcome, InstanceEndpoint, SingleInstancePayload, SingleInstanceServer, WakeFn,
    acquire_or_forward, session_scope_key,
};
pub use user_alone::{IntegrityLabel, is_for_user_alone, keep_for_user_alone, set_integrity_label};
