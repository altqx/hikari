#![deny(unsafe_op_in_unsafe_fn)]

pub mod crash;
pub mod single_instance;

pub use crash::{
    CRASH_MONITOR_FLAG, CrashError, CrashGuard, discover_pending_dumps, install_panic_record_hook,
    run_crash_monitor_server, write_panic_record,
};
pub use single_instance::{
    AcquireOutcome, InstanceEndpoint, SingleInstancePayload, SingleInstanceServer, WakeFn,
    acquire_or_forward, session_scope_key,
};
