#![deny(unsafe_op_in_unsafe_fn)]

pub mod crash;
pub mod protocol_channel;
pub mod reveal;
pub mod single_instance;

pub use crash::{
    CRASH_MONITOR_FLAG, CrashError, CrashGuard, discover_pending_dumps, install_panic_record_hook,
    run_crash_monitor_server, write_panic_record,
};
pub use protocol_channel::{ProtocolWriter, protect_protocol_channel};
pub use reveal::{select_in_folder, wide_native_path};
pub use single_instance::{
    AcquireOutcome, InstanceEndpoint, SingleInstancePayload, SingleInstanceServer, WakeFn,
    acquire_or_forward, session_scope_key,
};
