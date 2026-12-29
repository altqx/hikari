#![deny(unsafe_op_in_unsafe_fn)]

#[cfg(windows)]
mod agent_pipe;
pub mod console;
pub mod crash;
pub mod credentials;
pub mod drives;
pub mod freed_memory;
mod front_window;
pub mod hang_watchdog;
pub mod high_contrast;
mod loaded;
pub mod locale_formats;
pub mod memory_pressure;
pub mod message_box;
pub mod os_sandbox;
#[cfg(target_os = "linux")]
pub mod portal_look;
pub mod private_pipe;
pub mod protocol_channel;
pub mod reveal;
pub mod sandbox;
pub mod screen_sampler;
pub mod single_instance_host;
mod stack;
pub mod user_alone;
pub mod win_update;

#[cfg(windows)]
pub use agent_pipe::{AgentPipe, AgentPipeStream, connect_agent_pipe};
pub use console::print_to_callers_terminal;
pub use crash::{
    CRASH_MONITOR_FLAG, CRASH_RECORD_FILE, CrashError, CrashGuard, PanicRecord,
    discover_pending_dumps, install_panic_record_hook, run_crash_monitor_server,
    write_panic_record,
};
pub use credentials::{
    APP_KEY_SERVICE, CredentialError, FileKeyStore, MovingKeyStore, OsCredentialStore,
    app_key_store, local_only_key_store,
};
pub use drives::is_remote_drive;
pub use freed_memory::{arenas, cap_arenas, trim_freed_memory};
pub use front_window::front_window_at;
pub use hang_watchdog::{
    HangWatchdog, HangWatchdogConfig, RecoveryCallback, c_abort_for_test, disable_core_dumps,
    fault_for_test,
};
pub use locale_formats::{UserLocaleFormats, user_locale_formats};
pub use memory_pressure::{
    MAX_PSI_WINDOW_US, MIN_PSI_WINDOW_US, MemoryPressureConfig, MemoryPressureError,
    MemoryPressureLevel, MemoryPressureWatcher, PsiKind, PsiMetrics, PsiReading, PsiTrigger,
    classify_psi_reading, parse_psi_memory,
};
pub use message_box::show_error_box;
pub use os_sandbox::{OsSandbox, lua_node_sandbox};
pub use private_pipe::channel_problem;
pub use protocol_channel::{ProtocolWriter, protect_protocol_channel};
#[cfg(windows)]
pub use reveal::can_resolve_shell_item;
pub use reveal::{explorer_unavailable_reason, select_in_folder, wide_native_path};
#[cfg(unix)]
pub use sandbox::ShortBusSocket;
pub use sandbox::{
    ChildSetup, Coverage, Launcher, Network, OwnProfile, PipedChild, Profile, SandboxChild,
    SandboxOutput, own_profile_names, profile_name, system_coverage,
};
pub use screen_sampler::{NativeScreenSampler, PortalPickOutcome};
pub use single_instance_host::{
    DecodeStatus, HANDOFF_ACK, HANDOFF_COMMIT, HANDOFF_MAGIC, HANDOFF_TAKEN, HandedOn, KeptFiles,
    RawClientStream, RawServerListener, RawServerStream, RequestCallback, SingleInstance,
    SingleInstanceLocation, SingleInstanceRequest, SingleInstanceRole, SingleInstanceTimings,
    WindowRequest, connect_raw_client, decode_request, encode_commit, encode_options_request,
    encode_request, is_app_link, launch_files, save_handed_on, save_handed_on_at, take_handed_on,
};
pub use user_alone::{IntegrityLabel, is_for_user_alone, keep_for_user_alone, set_integrity_label};
pub use win_update::{
    DirEntryInfo, PRIVATE_STAGING_SDDL, RUNNING_MUTEX_NAME, SETUP_MUTEX_NAME,
    START_AFTER_SETUP_EVENT, ShellRunOutcome, StagedCopy, ask_start_after_named_setup,
    ask_start_after_setup, fetch_http_loopback_with_policy, fetch_https_with_policy,
    hold_running_mutex, hold_setup_mutex_for_test, is_protected_from_user, is_protected_tree,
    is_release_host_url, launch_installer, named_setup_running, run_hidden_and_wait, setup_running,
    stage_private_verified_copy, system_temp_folder, windows_version,
};
