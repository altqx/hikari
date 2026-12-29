#![forbid(unsafe_code)]
#![cfg_attr(not(test), windows_subsystem = "windows")]

#[cfg(not(panic = "unwind"))]
compile_error!("hikarisub must be built with panic = \"unwind\" (#1884)");

mod accounts;
mod agent_host;
mod agent_scripts;
mod ai_agents;
mod ai_channel;
mod ai_follow;
mod ai_mcp_project;
mod ai_ports;
mod ai_questions;
mod ai_review;
#[cfg(all(test, target_os = "linux"))]
mod ai_sandbox;
mod ai_sign_in;
mod ai_updates;
mod api_host;
mod assistant_wiring;
mod audio_open;
mod audio_player;
mod audio_track_menu;
mod audio_wiring;
mod automation_plugins;
mod background_open;
mod background_save;
mod background_writes;
mod banners;
mod bundled_files;
mod chapters_panel;
mod chapters_wiring;
mod chrome;
mod comparison;
mod compile_command;
mod convert_command;
mod crash_monitor_log;
mod crash_test;
mod document_commands;
mod drive;
mod earlier_folders;
mod file_bars;
mod file_fonts;
mod file_io;
mod freed_memory;
mod generated_lines;
mod launch_handover;
mod layout_modes;
mod library_check;
mod lifecycle;
mod line_generators;
mod line_pictures;
mod mcp_switch;
mod media_association;
mod media_commands;
mod media_tabs;
mod minor_dialogs;
mod motion_wiring;
mod mux;
mod named_video;
mod no_sound;
mod node_mode;
mod panels;
mod picture_click;
mod picture_memory;
mod presence;
mod project_garbage;
mod project_key_providers;
mod projects;
mod quick_open;
mod reference_wiring;
mod sample_frame;
mod secondary_panels;
mod settings_start;
mod slow_lines;
mod source_control;
mod system_appearance;
mod tab_media;
mod tab_menu;
mod tab_moves;
mod translation_question;
mod typeset_wiring;
mod update_transport;
mod usage;
mod video_dialogs;
mod video_follow;
mod video_open;
mod video_questions;
mod video_source;
mod video_wiring;
mod window_media;
mod windows;

use std::env;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::rc::Rc;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use futures::StreamExt;
use futures::channel::oneshot;
use gpui::{
    App, AsyncApp, BorrowAppContext, Context, Entity, Global, Subscription, Window, div, prelude::*,
};
use hikari_a11y::{AnnouncementHost, AnnouncementHostHandle};
use hikari_ai::agent_controller::AgentController;
use hikari_ai::features::{AiFeaturePorts, AiFeatures, AiMcp, AiMcpServers};
use hikari_ai::mcp_server::mcp_endpoint_file;
use hikari_ai::providers::{KeyError, KeyStore};
use hikari_ai::review_controller::ReviewController;
use hikari_ai::settings_controller::AiSettingsController;
use hikari_ai_ui::{
    AgentPanelRegistration, AiReviewHub, AiSettingsBridge, AiSettingsBridgeHandle,
    AiSettingsPageRegistration, AiSettingsTargets, RestoreCheckpointOutcome,
    RestoreCheckpointRequest, TimelineAction, new_ai_settings_store, register_ai_commands,
    restore_checkpoint_via_review_hub,
};
use hikari_audio_core::SharedAudioPeaks;
use hikari_automation::{AutomationReset, LuaNodeHelper, LuaNodeHelperOptions};
use hikari_automation_ui::{
    AutomationCommandsGlobal, install_video_template_cover, register_automation_commands,
};
use hikari_dock::{DockLabels, DockWorkspace};
use hikari_editor::{ScreenSamplerFactoryGlobal, bind_ass_input_keys, register_editor_panel};
use hikari_ffms2::Ffms2DecoderFactory;
use hikari_font_sys::LibassFontService;
use hikari_fonts_ui::{FontCatalogsHandle, register_fonts_ui};
use hikari_hss_generate::LuaHelper;
use hikari_hunspell::hunspell_spelling_loader;
use hikari_i18n::FluentArgs;
use hikari_libass::LibassRendererFactory;
use hikari_mecab::LazyMecabAnalyzer;
use hikari_os_hooks::{
    APP_KEY_SERVICE, CRASH_MONITOR_FLAG, CRASH_RECORD_FILE, CrashError, CrashGuard,
    NativeScreenSampler, OsSandbox, PanicRecord, SingleInstance, SingleInstanceLocation,
    SingleInstanceRequest, app_key_store, install_panic_record_hook, lua_node_sandbox,
    print_to_callers_terminal, run_crash_monitor_server, show_error_box,
};
use hikari_package_info::{detect_current_package_kind, format_version, format_version_line};
use hikari_panel_grid::{
    GridPanelRegistration, PANEL_GRID, filter_opened_file, format_grid_panel_description,
};
use hikari_panel_video::{
    DockVideoResizeSink, VideoResizeSink, VideoResizeSinkHandle, install_video_resize_sink,
    register_video_commands, register_video_panel,
};
use hikari_panel_workspace::LogPanelRegistration;
use hikari_pcre2::Pcre2Engine;
use hikari_perf::command::{
    CommandRequest, CommandResponse, PERF_COMMAND_OUT_ENV, PERF_COMMANDS_ENV, format_trace_event,
    read_requests, write_responses,
};
use hikari_plugins_ui::{
    PluginQuickInput, PluginRuntimeGlobal, let_plugins_start, register_plugins_ui,
    start_marketplace,
};
use hikari_seams::{CredentialStore, ServiceError, ServiceRegistry};
use hikari_settings::{Defaults, UserFolder, UserFolderEnv, WindowId};
use hikari_shell::{
    CommandRegistry, ContextMenuHost, DialogHost, EditorFocusEntity, EditorFocusHandle,
    ForwardedLaunchQueue, ForwardedRequest, HotkeyCaptureHandle, HotkeyCapturePopup, I18nEntity,
    I18nHandle, InlineOverlayHandle, InlineOverlayHost, Keymap, KeymapHandle, LocaleChanged,
    MediaSessionEntity, MediaSessionHandle, MenuBarHost, PanelRegistrationStore, ProblemsEntity,
    ProblemsHandle, QuickInputHost, ServiceRegistryGlobal, SettingsEntity, SettingsHandle,
    SettingsPageRegistry, SharedSessionEntity, SharedSessionHandle, SheetHost, StatusBarHost,
    TaskPoolGlobal, ToastHandle, ToastHost, WindowDocumentChanged, WindowRequest, WorkspaceEntity,
    WorkspaceHandle, active_theme, check_stored_shortcuts, colour_to_rgba, default_menu_bar,
    install_shell_globals, install_status_bar, launch_files, register_shell_window,
    set_window_value,
};
use hikari_spelling::{
    SharedSpellChecker, SpellChecker, legacy_spelling_text, merge_dictionary_folder,
};
use hikari_spelling_ui::{
    GrammarServiceEntity, GrammarServiceHandle, HarperGrammarBackend, SpellingServiceAdapter,
    SpellingServiceEntity, SpellingServiceHandle, load_dictionaries, register_spelling_ui,
};
use hikari_task_pool::{TaskPool, default_workers};
use hikari_theme::{HikariAssets, UiFontResolver, UiFontStyled as _};
use hikari_updates::{UpdateEnvironment, UpdateInstaller};
use hikari_visual_overlay::HikariShapeClipper;
use hikari_webview_core::WebViewBackend;
use hikari_webview_panel::{WebViewRuntime, install_webview_runtime};

mod docs_export;

use ai_agents::ProjectFolders;
use background_save::Awaited;
use line_generators::LineGenerators;
use mcp_switch::McpSwitch;

const STRICT_SERVICES_ENV: &str = "HIKARISUB_STRICT_SERVICES";
const UNIDIC_DIR_ENV: &str = "HIKARI_UNIDIC_DIR";

/// Phase 1b service slots awaiting their L1/L3 provider cards; each card removes its entry when wired.
const PENDING_1B_SERVICES: &[(&str, &str)] = &[
    #[cfg(not(feature = "vcpkg"))]
    ("regex_engine", "B18 #1947 / B6a #1953"),
    #[cfg(not(feature = "vcpkg"))]
    ("morph_analyzer", "B18 #1947"),
];

const AUTOMATION_INCLUDE_ENV: &str = "HIKARISUB_AUTOMATION_INCLUDE";

/// `None` in a debug build without a media helper beside it, which then indexes videos itself.
fn media_helper_path() -> Option<PathBuf> {
    let helper = helper_path("hikari-media-helper");
    (!cfg!(debug_assertions) || helper.is_file()).then_some(helper)
}

fn helper_path(program: &str) -> PathBuf {
    let name = format!("{program}{}", env::consts::EXE_SUFFIX);
    let Ok(exe) = env::current_exe() else {
        return PathBuf::from(name);
    };
    // Cargo puts a test program deeper below the folder with the helpers.
    let reach = if cfg!(test) { usize::MAX } else { 2 };
    let folders = exe.ancestors().skip(1).take(reach);
    let found = folders.map(|dir| dir.join(&name)).find(|it| it.is_file());
    found.unwrap_or_else(|| exe.with_file_name(name))
}

fn automation_include_dir() -> PathBuf {
    if let Some(from_env) = env::var_os(AUTOMATION_INCLUDE_ENV).filter(|v| !v.is_empty()) {
        return PathBuf::from(from_env);
    }
    let exe_dir = env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf));
    if let Some(ref dir) = exe_dir {
        let installed = [
            dir.join("automation/Include"),
            dir.join("share/hikarisub/automation/Include"),
            dir.join("../share/hikarisub/automation/Include"),
            dir.join("Automation/automation/Include"),
        ];
        if let Some(found) = installed.into_iter().find(|p| p.is_dir()) {
            return found;
        }
    }
    let repo_fallback = PathBuf::from("Automation/automation/Include");
    if repo_fallback.is_dir() {
        return repo_fallback;
    }
    let manifest_fallback =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../Automation/automation/Include");
    if manifest_fallback.is_dir() {
        return manifest_fallback;
    }
    exe_dir
        .map(|dir| dir.join("automation/Include"))
        .unwrap_or(repo_fallback)
}

fn default_karaoke_templater() -> Option<PathBuf> {
    let exe_dir = env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf));
    if let Some(ref dir) = exe_dir {
        let installed = [
            dir.join("automation/Autoload/kara-templater.lua"),
            dir.join("share/hikarisub/automation/Autoload/kara-templater.lua"),
            dir.join("../share/hikarisub/automation/Autoload/kara-templater.lua"),
            dir.join("Automation/automation/Autoload/kara-templater.lua"),
        ];
        if let Some(found) = installed.into_iter().find(|p| p.is_file()) {
            return Some(found);
        }
    }
    let fallbacks = [
        PathBuf::from("Automation/automation/Autoload/kara-templater.lua"),
        PathBuf::from("tests/backends/karaoke-corpus/kara-templater-hikari.lua"),
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../Automation/automation/Autoload/kara-templater.lua"),
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/backends/karaoke-corpus/kara-templater-hikari.lua"),
    ];
    fallbacks.into_iter().find(|p| p.is_file())
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum AppMode {
    Help,
    Version,
    UnknownOption(String),
    CheckLibraries,
    ExportDocs(Option<PathBuf>),
    CrashMonitor { socket: PathBuf, dump_dir: PathBuf },
    Mcp(McpSwitch),
    Mux(Vec<String>),
    Compile(Vec<String>),
    Convert(Vec<String>),
    TestPlugin(Vec<String>),
    Desktop(Config),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Config {
    quit_after_first_frame: bool,
    idle_ms: u64,
    trace_path: Option<PathBuf>,
    commands_path: Option<PathBuf>,
    command_out_path: Option<PathBuf>,
    no_single_instance: bool,
    strict_services: bool,
    window_request: WindowRequest,
    pick_folder: bool,
    files: Vec<String>,
    health_file: Option<PathBuf>,
}

impl Config {
    #[allow(clippy::too_many_arguments)]
    fn from_args_and_env<I, S>(
        args: I,
        cwd: &Path,
        trace_env: Option<String>,
        quit_after_env: Option<String>,
        commands_env: Option<String>,
        command_out_env: Option<String>,
        strict_services_env: Option<String>,
    ) -> AppMode
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut collected: Vec<String> = args.into_iter().map(|s| s.as_ref().to_owned()).collect();
        if collected.first().map(String::as_str) == Some(CRASH_MONITOR_FLAG) && collected.len() >= 3
        {
            return AppMode::CrashMonitor {
                socket: PathBuf::from(&collected[1]),
                dump_dir: PathBuf::from(&collected[2]),
            };
        }

        if collected.first().map(String::as_str) == Some("mux") {
            return AppMode::Mux(collected.split_off(1));
        }
        if collected.first().map(String::as_str) == Some("compile") {
            return AppMode::Compile(collected.split_off(1));
        }
        if collected.first().map(String::as_str) == Some("convert") {
            return AppMode::Convert(collected.split_off(1));
        }

        let mut quit_after_first_frame = quit_after_env.as_deref() == Some("first_frame");
        let mut idle_ms = 0;
        let mut no_single_instance = false;
        let mut strict_services = strict_services_env
            .as_deref()
            .is_some_and(|v| matches!(v, "1" | "true" | "TRUE" | "yes"));
        let mut window_request = WindowRequest::Default;
        let mut pick_folder = false;
        let mut health_file = None;
        let mut mcp = McpSwitch::default();
        let mut positional = Vec::new();
        let mut after_double_dash = false;
        let mut idx = 0;

        while idx < collected.len() {
            let arg = collected[idx].as_str();
            if after_double_dash {
                positional.push(collected[idx].clone());
                idx += 1;
                continue;
            }
            match arg {
                "--" => after_double_dash = true,
                "-h" | "--help" => return AppMode::Help,
                "--version" => return AppMode::Version,
                "--check-libraries" => return AppMode::CheckLibraries,
                "--export-docs" => {
                    let target = collected
                        .get(idx + 1)
                        .filter(|v| !v.is_empty() && !v.starts_with('-'))
                        .map(PathBuf::from);
                    return AppMode::ExportDocs(target);
                }
                other if other.starts_with("--export-docs=") => {
                    let target = &other["--export-docs=".len()..];
                    return AppMode::ExportDocs((!target.is_empty()).then(|| target.into()));
                }
                "--test-plugin" => return AppMode::TestPlugin(collected.split_off(idx)),
                "--quit-after-first-frame" => quit_after_first_frame = true,
                "--no-single-instance" => no_single_instance = true,
                "--strict-services" => strict_services = true,
                "-n" | "--new-window" => window_request = WindowRequest::New,
                "-r" | "--reuse-window" => window_request = WindowRequest::Current,
                "--open-folder" => pick_folder = true,
                "--mcp" | "--channel" | "--channel-url" | "--mcp-profile" | "--mcp-groups" => {
                    idx += usize::from(mcp.take(arg, collected.get(idx + 1)));
                }
                "--idle-ms" => {
                    if let Some(v) = collected.get(idx + 1) {
                        idle_ms = v.parse().unwrap_or(0);
                        idx += 1;
                    }
                }
                other if other.starts_with("--hikari-health=") => {
                    health_file = other
                        .strip_prefix("--hikari-health=")
                        .filter(|path| !path.is_empty())
                        .map(PathBuf::from);
                }
                other if other.starts_with("--hikari-updated-from=") => {}
                other if !other.starts_with('-') => positional.push(collected[idx].clone()),
                other => return AppMode::UnknownOption(other.to_owned()),
            }
            idx += 1;
        }

        if mcp.on {
            return AppMode::Mcp(mcp);
        }

        let files = launch_files(
            std::iter::once("--").chain(positional.iter().map(String::as_str)),
            cwd,
        );
        let trace_path = trace_env.filter(|v| !v.is_empty()).map(PathBuf::from);
        let commands_path = commands_env.filter(|v| !v.is_empty()).map(PathBuf::from);
        let command_out_path = command_out_env.filter(|v| !v.is_empty()).map(PathBuf::from);
        AppMode::Desktop(Self {
            quit_after_first_frame,
            idle_ms,
            trace_path,
            commands_path,
            command_out_path,
            no_single_instance,
            strict_services,
            window_request,
            pick_folder,
            files,
            health_file,
        })
    }

    fn from_process() -> AppMode {
        let trace_env = env::var("HIKARISUB_PERF_TRACE").ok();
        let quit_after_env = env::var("HIKARISUB_PERF_QUIT_AFTER").ok();
        let commands_env = env::var(PERF_COMMANDS_ENV).ok();
        let command_out_env = env::var(PERF_COMMAND_OUT_ENV).ok();
        let strict_services_env = env::var(STRICT_SERVICES_ENV).ok();
        let cwd = env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        Self::from_args_and_env(
            env::args().skip(1),
            &cwd,
            trace_env,
            quit_after_env,
            commands_env,
            command_out_env,
            strict_services_env,
        )
    }

    fn to_request(&self) -> SingleInstanceRequest {
        SingleInstanceRequest {
            files: self.files.clone(),
            activation_token: env::var("XDG_ACTIVATION_TOKEN").unwrap_or_default(),
            window: match self.window_request {
                WindowRequest::Default => hikari_os_hooks::WindowRequest::Default,
                WindowRequest::Current => hikari_os_hooks::WindowRequest::Reuse,
                WindowRequest::New => hikari_os_hooks::WindowRequest::New,
            },
            pick_folder: self.pick_folder,
        }
    }
}

struct SeamKeyStore(Arc<dyn CredentialStore>);

fn map_credential_error(err: ServiceError) -> KeyError {
    match err {
        ServiceError::Unsupported(_) => KeyError::Unavailable,
        ServiceError::Denied(_) => KeyError::Denied,
        ServiceError::NotPrivate(_) => KeyError::NotPrivate,
        ServiceError::Failed(_) => KeyError::Other,
    }
}

impl KeyStore for SeamKeyStore {
    fn read(&mut self, id: &str) -> Result<String, KeyError> {
        match self.0.read(APP_KEY_SERVICE, id) {
            Ok(Some(secret)) => Ok(secret),
            Ok(None) => Err(KeyError::NotFound),
            Err(err) => Err(map_credential_error(err)),
        }
    }

    fn write(&mut self, id: &str, key: &str) -> Result<(), KeyError> {
        self.0
            .write(APP_KEY_SERVICE, id, key)
            .map_err(map_credential_error)
    }

    fn remove(&mut self, id: &str) -> Result<(), KeyError> {
        self.0
            .remove(APP_KEY_SERVICE, id)
            .map(|_| ())
            .map_err(map_credential_error)
    }
}

fn install_ai_runtime(
    cx: &mut App,
    user_folder: Option<&Path>,
    credentials: Arc<dyn CredentialStore>,
) {
    if cx.has_global::<AiSettingsBridgeHandle>() {
        return;
    }
    let settings_entity = cx.global::<SettingsHandle>().0.clone();
    let settings = new_ai_settings_store(settings_entity.read(cx));
    let key_store = Arc::new(move || {
        Box::new(SeamKeyStore(Arc::clone(&credentials))) as Box<dyn KeyStore + Send>
    });
    let mut ports = AiFeaturePorts {
        key_store: Some(key_store),
        ..AiFeaturePorts::default()
    };
    let api_host = api_host::install_api_host(user_folder, cx);
    ai_ports::sidecar_ports(user_folder, Some(Arc::clone(&api_host)), &mut ports);
    ai_sign_in::sign_in_port(&mut ports);
    let has_ai_updater = ai_updates::updater_ports(user_folder, &mut ports);
    let turned_on = AiFeatures::settle_off_default(
        &mut settings.lock().unwrap_or_else(|e| e.into_inner()),
        &ports,
    );
    if turned_on {
        settings_entity.update(cx, |settings, cx| {
            let _ = settings.set(hikari_settings::ids::AI_OFF, false, cx);
        });
    }
    let agent_folders = ProjectFolders::default();
    let codex_sign_in = ai_agents::agent_ports(user_folder, &agent_folders, &mut ports);
    let features = AiFeatures::new(Arc::clone(&settings), ports);
    agent_folders.follow(&features, cx);
    cx.set_global(automation_plugins::PluginMcpUser(features.clone()));
    ai_agents::lend_while_running(&features, codex_sign_in, cx);
    let ai_settings_controller = AiSettingsController::new(features.clone());
    if has_ai_updater {
        ai_updates::install(features.clone(), cx);
    }
    let mcp_endpoint = user_folder.map(mcp_endpoint_file);
    let mcp = Arc::new(AiMcp::new(
        Arc::clone(&settings),
        features.clone(),
        mcp_endpoint,
        Some(ai_mcp_project::active_project_folder(cx)),
        false,
    ));
    let mcp_servers = Arc::new(AiMcpServers::new(Arc::clone(&settings), features.clone()));
    let review = Arc::new(ReviewController::new());
    let (agent_host, agent_requests) = agent_host::AppAgentWorkspaceHost::new(
        api_host,
        Arc::clone(&review),
        ai_settings_controller.clone(),
        user_folder,
    );
    let agent_controller = AgentController::new(
        features.clone(),
        Arc::clone(&settings),
        agent_host.clone(),
        user_folder.map(Path::to_path_buf),
    );
    agent_host::bind_agent_host(agent_host, agent_controller.clone(), agent_requests, cx);
    api_host::watch_proposals(agent_controller.clone(), cx);
    ai_follow::install(agent_controller.clone(), cx);
    ai_questions::install(features.clone(), agent_controller.clone(), cx);
    let ai_review = ai_review::install_ai_review(
        features.clone(),
        Arc::clone(&settings),
        review,
        agent_controller.clone(),
        cx,
    );
    let bridge = AiSettingsBridge::attach(
        settings_entity,
        Arc::clone(&settings),
        AiSettingsTargets {
            features: features.clone(),
            mcp: Some(Arc::clone(&mcp)),
            agent: Some(agent_controller.clone()),
            inline: Some(ai_review.inline().clone()),
        },
        cx,
    );
    cx.set_global(AiSettingsBridgeHandle(bridge));
    cx.set_global(presence::PresenceAgent(agent_controller.clone()));
    hikari_ai_ui::install_quick_actions(agent_controller.clone(), cx);

    cx.update_global::<SettingsPageRegistry, _>(|pages, _| {
        pages.register(
            AiSettingsPageRegistration::new(
                ai_settings_controller,
                features.clone(),
                Arc::clone(&settings),
                mcp_servers,
                Some(mcp),
            )
            .with_skills_folder(user_folder.map(|folder| folder.join("ai").join("skills"))),
        );
    });
    let clips_dir = user_folder
        .filter(|folder| !folder.as_os_str().is_empty())
        .map(|folder| folder.join("ai").join("clips"));
    cx.update_global::<PanelRegistrationStore, _>(|panels, _| {
        panels.register(build_agent_panel_registration(
            agent_controller.clone(),
            clips_dir.clone(),
        ));
    });
    project_key_providers::install(&features, cx);
    let features_on = features;
    cx.update_global::<CommandRegistry, _>(|commands, _| {
        register_ai_commands(
            commands,
            Arc::new(move || features_on.on()),
            ai_review.has_last_inline(),
            agent_controller,
        );
    });
}

fn build_agent_panel_registration(
    agent_controller: AgentController,
    clips_dir: Option<PathBuf>,
) -> AgentPanelRegistration {
    let clips_for_action = clips_dir.clone();
    let mut reg = AgentPanelRegistration::new(agent_controller)
        .with_restore_checkpoint(Arc::new(handle_agent_restore_checkpoint))
        .with_timeline_action(Arc::new(move |action, cx| {
            handle_agent_timeline_action(action, clips_for_action.as_deref(), cx)
        }));
    if let Some(dir) = clips_dir {
        reg = reg.with_clip_store(hikari_api::ClipStore::new(dir));
    }
    reg
}

fn handle_agent_restore_checkpoint(
    request: RestoreCheckpointRequest,
    cx: &mut App,
) -> RestoreCheckpointOutcome {
    restore_checkpoint_via_review_hub(request, cx)
}

fn handle_agent_timeline_action(
    action: TimelineAction,
    clips_dir: Option<&Path>,
    cx: &mut App,
) -> bool {
    match action {
        TimelineAction::SeekVideoMs(ms) => {
            let window = window_media::media_window(cx);
            window_media::for_window(window, cx, |cx| {
                if let Some(video) = window_media::window_video_panel(cx) {
                    video.update(cx, |video, cx| video.seek_to_ms(ms, cx));
                }
            });
            true
        }
        TimelineAction::SelectGridLine { line_number } => {
            let active_doc = cx
                .try_global::<WorkspaceHandle>()
                .and_then(|h| h.0.read(cx).active_document());
            if let Some(document) = active_doc {
                lifecycle::session::select_row(
                    document,
                    i64::from(line_number.saturating_sub(1)),
                    cx,
                );
                true
            } else {
                false
            }
        }
        TimelineAction::KeepChange {
            change_id,
            document,
        } => AiReviewHub::global(cx).is_some_and(|hub| {
            hub.update(cx, |hub, cx| {
                hub.keep_change(change_id, document.map(hikari_document::DocumentId), cx)
            })
        }),
        TimelineAction::UndoChange {
            change_id,
            document,
        }
        | TimelineAction::UndoBatchEdit {
            change_id,
            document,
        } => AiReviewHub::global(cx).is_some_and(|hub| {
            hub.update(cx, |hub, cx| {
                hub.undo_change(
                    change_id,
                    document.map(hikari_document::DocumentId),
                    false,
                    cx,
                )
            })
        }),
        TimelineAction::OpenClip {
            clip_id, start_ms, ..
        } => {
            if let Some(ms) = start_ms {
                let window = window_media::media_window(cx);
                window_media::for_window(window, cx, |cx| {
                    if let Some(video) = window_media::window_video_panel(cx) {
                        video.update(cx, |video, cx| video.seek_to_ms(ms, cx));
                    }
                });
            }
            if let Some(dir) = clips_dir {
                let store = hikari_api::ClipStore::new(dir.to_path_buf());
                if let Ok((_, path)) = store.get(&clip_id)
                    && let Ok(url) = url::Url::from_file_path(&path)
                {
                    cx.open_url(url.as_str());
                    return true;
                }
            }
            false
        }
    }
}

pub(crate) fn dictionary_folders(user_folder: Option<&Path>) -> Vec<PathBuf> {
    let mut folders = Vec::new();
    if let Some(root) = user_folder {
        folders.push(root.join("dictionaries"));
    }
    if let Ok(exe) = env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let bundled = dir.join("Dictionary");
        if !folders.contains(&bundled) {
            folders.push(bundled);
        }
    }
    folders
}

fn merge_old_dictionary_folder(user_folder: &Path) {
    let old = user_folder.join("Dictionary");
    let is_bundled = env::current_exe().is_ok_and(|exe| {
        exe.parent()
            .is_some_and(|dir| dir.join("Dictionary") == old)
    });
    if !is_bundled
        && let Err(err) = merge_dictionary_folder(&old, &user_folder.join("dictionaries"))
    {
        eprintln!("cannot merge {}: {err}", old.display());
    }
}

fn harper_program_path() -> PathBuf {
    let binary = if cfg!(windows) {
        "harper-ls.exe"
    } else {
        "harper-ls"
    };
    if let Ok(exe) = env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let sibling = dir.join(binary);
        if sibling.is_file() {
            return sibling;
        }
    }
    PathBuf::from(binary)
}

fn grammar_working_dir(user_folder: Option<&Path>) -> PathBuf {
    match user_folder {
        Some(folder) => folder.join("grammar"),
        None => env::temp_dir().join(format!("hikarisub-grammar-{}", std::process::id())),
    }
}

fn unidic_candidate_dirs(
    env_dir: Option<&Path>,
    user_folder: Option<&Path>,
    exe_dir: Option<&Path>,
) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let mut push_unique = |path: PathBuf| {
        if !path.as_os_str().is_empty() && !dirs.contains(&path) {
            dirs.push(path);
        }
    };
    if let Some(dir) = env_dir {
        push_unique(dir.to_path_buf());
    }
    if let Some(folder) = user_folder {
        push_unique(folder.join("dictionaries").join("unidic"));
    }
    if let Some(dir) = exe_dir {
        push_unique(dir.join("Dictionary").join("unidic-lite"));
        push_unique(dir.join("dictionaries").join("unidic"));
        if let Some(parent) = dir.parent() {
            push_unique(parent.join("share").join("hikarisub").join("unidic"));
        }
    }
    dirs
}

#[cfg(test)]
fn build_service_registry(
    plugin_runtime: &PluginRuntimeGlobal,
    user_folder: Option<&Path>,
) -> ServiceRegistry {
    build_service_registry_with_audio(plugin_runtime, user_folder).0
}

fn build_service_registry_with_audio(
    plugin_runtime: &PluginRuntimeGlobal,
    user_folder: Option<&Path>,
) -> (ServiceRegistry, Arc<SharedAudioPeaks>) {
    let audio_peaks = Arc::new(SharedAudioPeaks::new());
    let font_service = LibassFontService::new();
    let pool = Arc::new(TaskPool::new(1));
    let checker = SpellChecker::new(dictionary_folders(None), Some(hunspell_spelling_loader()));
    let shared = SharedSpellChecker::new(checker, pool);
    let spell_adapter = Arc::new(SpellingServiceAdapter::new(
        shared,
        legacy_spelling_text(true),
        true,
        Arc::new(Mutex::new(false)),
    ));
    let env_dir = env::var_os(UNIDIC_DIR_ENV)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from);
    let exe_dir = env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(Path::to_path_buf));
    let unidic_dirs = unidic_candidate_dirs(env_dir.as_deref(), user_folder, exe_dir.as_deref());
    let registry = ServiceRegistry::new()
        .with_shape_clipper(Arc::new(HikariShapeClipper))
        .with_audio_peaks(Arc::clone(&audio_peaks) as Arc<dyn hikari_seams::AudioPeaksPort>)
        .with_credential_store(app_key_store(user_folder))
        .with_subtitle_renderer(Arc::new(LibassRendererFactory))
        .with_node_plugin_provider(plugin_runtime.node_plugin_provider())
        .with_spell_checker(spell_adapter)
        .with_font_resolver(Arc::new(font_service))
        .with_text_measure(Arc::new(font_service.text_measure_port()))
        .with_glyph_outlines(Arc::new(font_service.glyph_outline_port()))
        .with_lua_node_executor(Arc::new(lua_node_helper()))
        .with_regex_engine(Arc::new(Pcre2Engine::new()))
        .with_morph_analyzer(Arc::new(LazyMecabAnalyzer::new(unidic_dirs)));
    (registry, audio_peaks)
}

fn template_helper() -> LuaHelper {
    LuaHelper {
        path: helper_path("hikari-lua-helper"),
        include: automation_include_dir().to_string_lossy().into_owned(),
    }
}

fn lua_node_helper() -> LuaNodeHelper {
    let helper = helper_path("hikari-lua-helper");
    let sandbox = lua_node_sandbox(&helper);
    LuaNodeHelper::new(LuaNodeHelperOptions::new(helper, sandbox))
}

fn check_service_registry(
    registry: &ServiceRegistry,
    strict: bool,
    fail_on_missing: bool,
) -> Result<(), String> {
    let unexpected = if strict {
        registry.missing()
    } else {
        let pending: Vec<&str> = PENDING_1B_SERVICES.iter().map(|(slot, _)| *slot).collect();
        registry.missing_excluding(&pending)
    };
    if unexpected.is_empty() {
        return Ok(());
    }
    let message = format!(
        "service registry has unbacked Noop slots: {}",
        unexpected.join(", ")
    );
    if strict || fail_on_missing {
        Err(message)
    } else {
        eprintln!("error: {message}");
        Ok(())
    }
}

#[cfg(all(feature = "webview-panel", target_os = "linux"))]
use hikari_webview_addon_sys as _;

fn build_webview_backend() -> Arc<dyn WebViewBackend> {
    #[cfg(feature = "webview-panel")]
    {
        Arc::new(hikari_webview_wry::WryWebViewBackend)
    }
    #[cfg(all(not(feature = "webview-panel"), target_os = "linux"))]
    {
        hikari_webview_addon_sys::DynamicWebViewBackend::load_adjacent_or_disabled()
    }
    #[cfg(all(not(feature = "webview-panel"), not(target_os = "linux")))]
    {
        Arc::new(hikari_webview_core::DisabledWebViewBackend::default())
    }
}

fn webview_ledger_path(user_folder: Option<&Path>) -> PathBuf {
    match user_folder {
        Some(folder) => folder.join("plugin-panels.json"),
        None => env::temp_dir().join(format!(
            "hikarisub-plugin-panels-{}.json",
            std::process::id()
        )),
    }
}

struct SettingsLiveSyncGuard(#[allow(dead_code)] Subscription);

impl Global for SettingsLiveSyncGuard {}

/// Installs the standard shell, seam, and app-wide globals required by every L3 panel.
fn install_standard_globals(
    cx: &mut App,
    user_folder: Option<&Path>,
    services: ServiceRegistry,
    plugin_runtime: PluginRuntimeGlobal,
) {
    install_shell_globals(cx);
    bind_ass_input_keys(cx);
    cx.set_global(ScreenSamplerFactoryGlobal(Box::new(|| {
        Box::new(NativeScreenSampler::from_env())
    })));
    cx.set_global(hikari_editor::WritesWhileTyping(Box::new(
        panels::in_karaoke_layout,
    )));
    cx.update_global::<PanelRegistrationStore, _>(|panels, _| {
        panels.register(GridPanelRegistration);
    });
    register_editor_panel(cx);
    register_video_panel(cx);
    register_video_commands(cx);
    node_mode::install_node_effects(cx, user_folder);
    install_video_template_cover(cx);
    let credentials = Arc::clone(services.credential_store());
    let subtitle_factory = Arc::clone(services.subtitle_renderer());

    if !cx.has_global::<TaskPoolGlobal>() {
        cx.set_global(TaskPoolGlobal(Arc::new(TaskPool::new(default_workers()))));
    }
    background_save::install_threads(cx);
    lifecycle::hss_video::install_store(cx);
    drive::install(cx);
    if !cx.has_global::<SettingsHandle>() {
        let defaults = Defaults::for_build(hikari_updates::is_prerelease_tag(&app_version()));
        let settings = match user_folder {
            Some(folder) => cx.new(|_| settings_start::open(folder, defaults)),
            None => cx.new(|_| SettingsEntity::in_memory(defaults)),
        };
        cx.set_global(SettingsHandle(settings));
        chrome::mark_getting_started_on_first_start(cx);
    }
    if !cx.has_global::<I18nHandle>() {
        let settings = cx.global::<SettingsHandle>().0.clone();
        let i18n = cx.new(|cx| {
            let mut entity = I18nEntity::bundled_from_env();
            entity.bind_settings(&settings, WindowId(0), cx);
            entity
        });
        cx.set_global(I18nHandle(i18n));
    }
    let settings_for_keymap = cx.global::<SettingsHandle>().0.clone();
    cx.global::<KeymapHandle>()
        .0
        .clone()
        .update(cx, |km, cx| km.bind_settings(&settings_for_keymap, cx));
    check_stored_shortcuts(cx);
    let i18n_for_capture = cx.global::<I18nHandle>().0.clone();
    let capture = cx.new(|cx| HotkeyCapturePopup::new(i18n_for_capture, cx));
    cx.set_global(HotkeyCaptureHandle(capture));
    if !cx.has_global::<WorkspaceHandle>() {
        let workspace = cx.new(|_| WorkspaceEntity::new());
        cx.set_global(WorkspaceHandle(workspace));
    }
    let workspace = cx.global::<WorkspaceHandle>().0.clone();
    workspace.update(cx, |workspace, _| {
        workspace.set_opened_file_hook(Rc::new(filter_opened_file));
        workspace.set_generator_version(Some(app_version().into_bytes()));
    });
    if !cx.has_global::<SharedSessionHandle>() {
        let workspace = cx.global::<WorkspaceHandle>().0.clone();
        let shared = cx.new(|cx| {
            let mut entity = SharedSessionEntity::new();
            entity.bind_workspace(&workspace, cx);
            entity
        });
        cx.set_global(SharedSessionHandle(shared));
    }
    if !cx.has_global::<MediaSessionHandle>() {
        let media = cx.new(|_| MediaSessionEntity::new());
        cx.set_global(MediaSessionHandle(media));
    }
    let folders = user_folder.map(|_| UserFolder::current());
    if let Some(folders) = &folders {
        line_generators::install_cache(folders.cache(), cx);
    }
    let index_file = folders
        .as_ref()
        .map(|folders| audio_wiring::index_files_in(folders.cache()));
    let audio_folders = folders.map(|folders| audio_open::AudioFolders {
        cache: folders.audio_cache(),
        indices: folders.indices(),
    });
    let decoders = Arc::new(Ffms2DecoderFactory::new(
        0,
        media_helper_path(),
        index_file.clone(),
    ));
    let exact_decoders = Ffms2DecoderFactory::new(0, media_helper_path(), index_file);
    cx.set_global(api_host::ApiVideoDecoders(Arc::new(exact_decoders)));
    video_wiring::follow_hardware_setting(decoders.hardware_switch(), cx);
    window_media::install(cx);
    video_wiring::install_video_wiring(cx, decoders.clone(), subtitle_factory);
    generated_lines::install(cx);
    picture_click::install(cx);
    slow_lines::install(cx);
    cx.set_global(hikari_tools_ui::hss_export::GeneratorsOf(
        LineGenerators::for_export,
    ));
    cx.set_global(hikari_tools_ui::hss_export::AskAboutLua(
        lifecycle::hss_lua_bar::ask_before_compile,
    ));
    video_dialogs::install(cx);
    motion_wiring::install(decoders, cx);
    typeset_wiring::install(cx);
    video_wiring::register_app_video_commands(cx);
    video_wiring::install_subtitle_providers(cx);
    chapters_wiring::install_chapters_wiring(cx);
    audio_track_menu::install(cx);
    let audio_sources = audio_open::AudioSources {
        helper: helper_path("hikari-media-helper"),
        folders: audio_folders,
    };
    audio_wiring::install_audio_wiring(cx, Arc::new(SharedAudioPeaks::new()), audio_sources);
    audio_wiring::register_app_audio_commands(cx);
    audio_wiring::follow_shown_video(cx);
    media_commands::register_media_commands(cx);
    audio_player::install_audio_player(cx);
    document_commands::register_document_commands(cx);
    mux::register(cx);
    reference_wiring::install(cx);
    if !cx.has_global::<EditorFocusHandle>() {
        let focus = cx.new(|_| EditorFocusEntity::new());
        cx.set_global(EditorFocusHandle(focus));
    }
    if !cx.has_global::<ProblemsHandle>() {
        let problems = cx.new(|_| ProblemsEntity::new());
        cx.set_global(ProblemsHandle(problems));
    }

    let spelling = if let Some(existing) = cx.try_global::<SpellingServiceHandle>() {
        existing.0.clone()
    } else {
        let settings = cx.global::<SettingsHandle>().0.clone();
        let pool = Arc::clone(&cx.global::<TaskPoolGlobal>().0);
        let folders = dictionary_folders(user_folder);
        let entity = cx.new(|cx| {
            SpellingServiceEntity::new(
                settings,
                folders,
                Some(hunspell_spelling_loader()),
                pool,
                cx,
            )
        });
        cx.set_global(SpellingServiceHandle(entity.clone()));
        entity
    };
    let services = services.with_spell_checker(spelling.read(cx).service_adapter());
    cx.set_global(ServiceRegistryGlobal::new(services));

    let grammar = if let Some(existing) = cx.try_global::<GrammarServiceHandle>() {
        existing.0.clone()
    } else {
        let settings = cx.global::<SettingsHandle>().0.clone();
        let grammar_dir = grammar_working_dir(user_folder);
        let backend = Arc::new(HarperGrammarBackend::new(
            harper_program_path(),
            grammar_dir.clone(),
        ));
        let entity = cx.new(|cx| {
            GrammarServiceEntity::new(settings, Some(spelling.clone()), grammar_dir, backend, cx)
        });
        cx.set_global(GrammarServiceHandle(entity.clone()));
        entity
    };
    cx.default_global::<SettingsPageRegistry>();
    register_spelling_ui(spelling, grammar, cx);

    if !cx.has_global::<FontCatalogsHandle>() {
        register_fonts_ui(
            cx,
            Some(Arc::new(LibassFontService::new())),
            user_folder.map(|folder| folder.join("catalogs")),
        );
    }

    let i18n = cx.global::<I18nHandle>().0.clone();
    if !cx.has_global::<ToastHandle>() {
        let toasts = cx.new(|_| ToastHost::new(i18n));
        cx.set_global(ToastHandle(toasts));
    }
    background_open::install_background_open(cx);
    file_io::install_file_io(cx);
    if !cx.has_global::<InlineOverlayHandle>() {
        let inline_overlay = cx.new(|_| InlineOverlayHost::new());
        cx.set_global(InlineOverlayHandle(inline_overlay));
    }
    cx.set_global(UiFontResolver(hikari_font_sys::platform_ui_family));
    if !cx.has_global::<SettingsLiveSyncGuard>() {
        system_appearance::install(user_folder.is_some(), cx);
        let sub = hikari_settings_ui::register_settings_ui(cx);
        cx.set_global(SettingsLiveSyncGuard(sub));
    }
    cx.update_global::<PanelRegistrationStore, _>(|store, _| {
        store.register(LogPanelRegistration);
    });
    hikari_panel_workspace::app_log(cx);
    secondary_panels::install(cx);
    chapters_panel::install(cx);
    if let Some(folder) = user_folder {
        mux::install_queue(folder.join("mux-queue"), cx);
    }
    install_ai_runtime(cx, user_folder, credentials);
    hikari_visual_overlay::register(cx);
    if !cx.has_global::<PluginRuntimeGlobal>() {
        register_plugins_ui(plugin_runtime, cx);
    }
    let style_catalog_dir = user_folder
        .map(|folder| folder.join("catalogs"))
        .unwrap_or_else(|| env::temp_dir().join("hikarisub-catalogs"));
    cx.set_global(hikari_tools_ui::hss_export::AppVersion(app_version()));
    hikari_tools_ui::register_tools_ui(cx, style_catalog_dir);
    assistant_wiring::register_assistant_commands(cx);
    minor_dialogs::install(cx);
    if !cx.has_global::<AutomationCommandsGlobal>() {
        register_automation_commands(
            helper_path("hikari-lua-helper"),
            automation_include_dir(),
            default_karaoke_templater(),
            cx,
        );
        automation_plugins::install(
            helper_path("hikari-lua-helper"),
            &automation_include_dir(),
            user_folder,
            cx,
        );
    }
    if !cx.has_global::<WebViewRuntime>() {
        if let Some(warning) = install_webview_runtime(
            build_webview_backend(),
            automation_plugins::panel_log(cx),
            webview_ledger_path(user_folder),
            UserFolder::current().web_view_data(),
            cx,
        ) {
            eprintln!("warning: {warning}");
        }
        cx.on_app_quit(|cx| {
            if let Some(automation) = cx.try_global::<AutomationCommandsGlobal>() {
                automation.executor.shutdown();
            }
            hikari_plugins_ui::end_all_processes(cx);
            if let Some(rt) = cx.try_global::<WebViewRuntime>() {
                let _ = rt.clear_loaded_on_clean_close();
            }
            if let Some(cats) = cx.try_global::<FontCatalogsHandle>() {
                let entity = cats.0.clone();
                entity.update(cx, |c, _| c.finish_saving());
            }
            async {}
        })
        .detach();
    }
}

fn request_to_forwarded(request: SingleInstanceRequest) -> ForwardedRequest {
    ForwardedRequest {
        files: request.files,
        activation_token: request.activation_token,
        window: match request.window {
            hikari_os_hooks::WindowRequest::Default => WindowRequest::Default,
            hikari_os_hooks::WindowRequest::New => WindowRequest::New,
            hikari_os_hooks::WindowRequest::Reuse => WindowRequest::Current,
        },
        pick_folder: request.pick_folder,
    }
}

fn wall_ns() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

fn write_trace(path: &Option<PathBuf>, line: &str) {
    let Some(path) = path else {
        return;
    };
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(file, "{line}");
    }
}

fn dispatch_perf_command(
    req: &CommandRequest,
    start: Instant,
    trace_path: &Option<PathBuf>,
    window: &mut Window,
    cx: &mut App,
) -> CommandResponse {
    let begin_ns = start.elapsed().as_nanos().min(i64::MAX as u128) as i64;
    write_trace(
        trace_path,
        &format_trace_event(&req.id, "start", begin_ns, None),
    );
    let cmd_start = Instant::now();
    let outcome = CommandRegistry::dispatch_global(&req.id, &req.args, Some(window), cx);
    let elapsed_ns = cmd_start.elapsed().as_nanos().min(u64::MAX as u128) as u64;
    let end_ns = start.elapsed().as_nanos().min(i64::MAX as u128) as i64;
    match outcome {
        Ok(value) => {
            write_trace(
                trace_path,
                &format_trace_event(&req.id, "end", end_ns, Some(true)),
            );
            CommandResponse::ok(req.id.clone(), value, elapsed_ns)
        }
        Err(err) => {
            write_trace(
                trace_path,
                &format_trace_event(&req.id, "end", end_ns, Some(false)),
            );
            CommandResponse::err(req.id.clone(), err.to_string(), elapsed_ns)
        }
    }
}

#[cfg(test)]
fn run_perf_commands(
    requests: &[CommandRequest],
    start: Instant,
    trace_path: &Option<PathBuf>,
    window: &mut Window,
    cx: &mut App,
) -> Vec<CommandResponse> {
    let mut responses = Vec::with_capacity(requests.len());
    for req in requests {
        responses.push(dispatch_perf_command(req, start, trace_path, window, cx));
    }
    responses
}

type PerfDoneCallback = Box<dyn FnOnce(&mut Window, &mut App)>;

struct PerfCommandRunner {
    requests: Vec<CommandRequest>,
    next_index: usize,
    pending_settle: u32,
    responses: Vec<CommandResponse>,
    start: Instant,
    trace_path: Option<PathBuf>,
    command_out_path: Option<PathBuf>,
    on_done: Option<PerfDoneCallback>,
}

impl PerfCommandRunner {
    fn start(
        requests: Vec<CommandRequest>,
        start: Instant,
        trace_path: Option<PathBuf>,
        command_out_path: Option<PathBuf>,
        on_done: PerfDoneCallback,
        window: &mut Window,
        cx: &mut App,
    ) {
        let runner = Self {
            requests,
            next_index: 0,
            pending_settle: 0,
            responses: Vec::new(),
            start,
            trace_path,
            command_out_path,
            on_done: Some(on_done),
        };
        runner.step(window, cx);
    }

    fn step(mut self, window: &mut Window, cx: &mut App) {
        if self.pending_settle > 0 {
            let frame_ns = self.start.elapsed().as_nanos().min(i64::MAX as u128) as i64;
            write_trace(&self.trace_path, &format!("frame {frame_ns}"));
            self.pending_settle -= 1;
            if self.pending_settle > 0 {
                window.refresh();
                window.on_next_frame(move |window, cx| self.step(window, cx));
                return;
            }
        }

        if !background_save::are_over(&Awaited::All, cx) {
            let window = window.window_handle();
            let step = move |cx: &mut App| {
                let saved_ns = self.start.elapsed().as_nanos();
                write_trace(&self.trace_path, &format!("saved {saved_ns}"));
                let _ = window.update(cx, |_, window, cx| self.step(window, cx));
            };
            background_save::after_saves(Awaited::All, step, cx);
            return;
        }

        while self.next_index < self.requests.len() {
            let req = self.requests[self.next_index].clone();
            self.next_index += 1;
            let response = dispatch_perf_command(&req, self.start, &self.trace_path, window, cx);
            self.responses.push(response);
            if req.settle_frames > 0 {
                self.pending_settle = req.settle_frames;
                window.refresh();
                window.on_next_frame(move |window, cx| self.step(window, cx));
                return;
            }
            if !background_save::are_over(&Awaited::All, cx) {
                self.step(window, cx);
                return;
            }
        }

        if let Some(ref out_path) = self.command_out_path
            && let Err(err) = write_responses(out_path, &self.responses)
        {
            eprintln!("failed writing perf command output: {err}");
        }
        if let Some(on_done) = self.on_done.take() {
            on_done(window, cx);
        }
    }
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MemorySample {
    pub(crate) rss_bytes: u64,
    pub(crate) peak_bytes: u64,
    pub(crate) pss_bytes: u64,
    pub(crate) anon_bytes: u64,
}

#[cfg(any(target_os = "linux", test))]
fn parse_proc_memory(status: &str, smaps_rollup: &str) -> MemorySample {
    let parse_kib = |rest: &str| {
        rest.split_whitespace()
            .next()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(0)
            .saturating_mul(1024)
    };
    let mut sample = MemorySample::default();
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            sample.rss_bytes = parse_kib(rest);
        } else if let Some(rest) = line.strip_prefix("VmHWM:") {
            sample.peak_bytes = parse_kib(rest);
        } else if let Some(rest) = line.strip_prefix("RssAnon:") {
            sample.anon_bytes = parse_kib(rest);
        }
    }
    for line in smaps_rollup.lines() {
        if let Some(rest) = line.strip_prefix("Pss:") {
            sample.pss_bytes = parse_kib(rest);
            break;
        }
    }
    sample
}

#[cfg(target_os = "linux")]
pub(crate) fn process_memory() -> MemorySample {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let smaps = std::fs::read_to_string("/proc/self/smaps_rollup").unwrap_or_default();
    parse_proc_memory(&status, &smaps)
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn process_memory() -> MemorySample {
    MemorySample::default()
}

struct ShellWindow {
    shell: WindowId,
    chrome: Entity<chrome::WindowChrome>,
    chrome_ready: bool,
    quick_input: Entity<QuickInputHost>,
    plugin_input: Entity<PluginQuickInput>,
    dock: Entity<DockWorkspace>,
    status_bar: Entity<StatusBarHost>,
    inline_overlay: Entity<InlineOverlayHost>,
    dialogs: Entity<DialogHost>,
    sheets: Entity<SheetHost>,
    toasts: Entity<ToastHost>,
    context_menu: Entity<ContextMenuHost>,
    announcements: Entity<AnnouncementHost>,
    _i18n_sub: Subscription,
    _workspace_sub: Option<Subscription>,
    node_mode: node_mode::NodeModeHost,
}

fn grid_description(window: WindowId, i18n: &Entity<I18nEntity>, cx: &App) -> gpui::SharedString {
    let filename = cx.try_global::<WorkspaceHandle>().and_then(|ws| {
        let ws = ws.0.read(cx);
        let doc_id = ws.active_in(window)?;
        ws.destination(doc_id)
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
    });
    format_grid_panel_description(i18n.read(cx).runtime(), filename.as_deref())
}

impl ShellWindow {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let win_id = window.window_handle().window_id();
        let shell_window = register_shell_window(window, cx);
        window_media::open_window_media(shell_window, cx);
        if shell_window != WindowId(0) {
            projects::open_launch_folders(shell_window, cx);
        }
        cx.observe_window_activation(window, move |_, window, cx| {
            if window.is_window_active()
                && let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|w| w.0.clone())
            {
                workspace.update(cx, |w, cx| w.activate_window(shell_window, cx));
            }
        })
        .detach();
        let i18n = cx.global::<I18nHandle>().0.clone();
        let status_bar = cx.new(|_| StatusBarHost::new(i18n.clone()));
        install_status_bar(shell_window, status_bar.clone(), cx);
        let toasts = cx.global::<ToastHandle>().0.clone();
        let inline_overlay = cx.global::<InlineOverlayHandle>().0.clone();
        inline_overlay.update(cx, |host, _| host.bind_window(win_id));

        let announcements = cx.new(|_| AnnouncementHost::new());
        cx.set_global(AnnouncementHostHandle(announcements.clone()));

        let keymap = Keymap::with_defaults();
        let menu_bar = cx.new(|_| {
            let mut host = MenuBarHost::new(default_menu_bar(), i18n.clone(), keymap.clone());
            host.bind_window(win_id);
            host
        });
        let dialogs = cx.new(|_| {
            let mut host = DialogHost::new(i18n.clone());
            host.bind_window(win_id);
            host
        });
        let sheets = cx.new(|_| {
            let mut host = SheetHost::new(i18n.clone());
            host.bind_window(win_id);
            host
        });
        let context_menu = cx.new(|_| {
            let mut host = ContextMenuHost::new(i18n.clone(), keymap);
            host.bind_window(win_id);
            host
        });

        let dock = panels::build_dock(&i18n, &context_menu, window, cx);
        let initial_grid_desc = grid_description(shell_window, &i18n, cx);
        dock.update(cx, |dock, cx| {
            dock.set_panel_description(PANEL_GRID, initial_grid_desc, cx);
        });
        let resize_sink = Arc::new(DockVideoResizeSink::new(&dock));
        set_window_value(
            shell_window,
            VideoResizeSinkHandle(Arc::clone(&resize_sink) as Arc<dyn VideoResizeSink>),
            cx,
        );
        install_video_resize_sink(resize_sink, cx);
        audio_wiring::bind_audio_dock(&dock, cx);
        lifecycle::telemetry::follow_dock(&dock, cx);
        assistant_wiring::bind_original_sync(shell_window, cx);
        cx.set_global(hikari_tools_ui::ShownLines(
            hikari_panel_grid::grid_action_lines,
        ));
        cx.set_global(hikari_tools_ui::ExportScripts {
            loaded: automation_plugins::export_scripts,
            ask_settings: automation_plugins::ask_export_settings,
        });
        cx.set_global(hikari_tools_ui::ExportVideoFps(media_commands::video_fps));
        cx.set_global(hikari_tools_ui::ExportFrameTimes(
            media_commands::active_frame_times,
        ));
        cx.set_global(hikari_tools_ui::ResampleVideoMatrix(
            video_questions::shown_video_matrix,
        ));
        video_wiring::install_fullscreen_leave(cx);
        hikari_editor::bind_editor_dock(&dock, window, cx);
        let node_mode = node_mode::NodeModeHost::new(dock.clone(), window, cx);
        file_io::open_queued(file_io::Queued::NewWindow, window, cx);
        #[cfg(windows)]
        system_appearance::follow(window).detach();
        let dock_for_i18n = dock.clone();
        let _i18n_sub = cx.subscribe(&i18n, move |_, i18n, event: &LocaleChanged, cx| {
            let labels = DockLabels::from_i18n(i18n.read(cx).runtime());
            let grid_desc = grid_description(shell_window, &i18n, cx);
            let rtl = event.right_to_left;
            dock_for_i18n.update(cx, |dock, cx| {
                dock.set_labels(labels, cx);
                dock.set_panel_description(PANEL_GRID, grid_desc, cx);
                dock.set_rtl(rtl, cx);
            });
            cx.notify();
        });

        let dock_for_ws = dock.clone();
        let i18n_for_ws = i18n.clone();
        let _workspace_sub = cx
            .try_global::<WorkspaceHandle>()
            .map(|ws| ws.0.clone())
            .map(|ws_entity| {
                cx.subscribe(
                    &ws_entity,
                    move |_, _, event: &WindowDocumentChanged, cx| {
                        if event.window != shell_window {
                            return;
                        }
                        let grid_desc = grid_description(shell_window, &i18n_for_ws, cx);
                        dock_for_ws.update(cx, |dock, cx| {
                            dock.set_panel_description(PANEL_GRID, grid_desc, cx);
                        });
                    },
                )
            });

        let chrome = cx.new(|cx| {
            chrome::WindowChrome::new(
                shell_window,
                dock.clone(),
                menu_bar,
                context_menu.clone(),
                app_version(),
                window,
                cx,
            )
        });
        let quick_input =
            cx.new(|cx| QuickInputHost::new(shell_window, chrome::title_height, window, cx));
        let plugin_input =
            cx.new(|cx| PluginQuickInput::new(shell_window, chrome::title_height, window, cx));
        Self {
            shell: shell_window,
            chrome,
            chrome_ready: false,
            quick_input,
            plugin_input,
            dock,
            status_bar,
            inline_overlay,
            dialogs,
            sheets,
            toasts,
            context_menu,
            announcements,
            _i18n_sub,
            _workspace_sub,
            node_mode,
        }
    }
}

impl Render for ShellWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = active_theme(cx);
        let roles = theme.roles;
        let banners_refreshed = banners::refresh_startup_offer(window, cx);
        let cache_chrome = self.chrome_ready
            && !banners_refreshed
            && hikari_shell::inline_bars(self.shell, cx).is_empty();
        self.chrome_ready = true;
        let chrome = if cache_chrome {
            self.chrome
                .clone()
                .cached(
                    gpui::StyleRefinement::default()
                        .flex_none()
                        .w_full()
                        .h(gpui::px(chrome::title_height(window, cx))),
                )
                .into_any_element()
        } else {
            self.chrome.clone().into_any_element()
        };
        let status_bar = self.status_bar.clone().cached(
            gpui::StyleRefinement::default()
                .flex_none()
                .w_full()
                .h(gpui::px(hikari_shell::status_bar::status_bar_height(cx))),
        );
        hikari_shell::accept_file_drops(
            hikari_shell::route_shell_keys(div()),
            window,
            cx,
            file_io::open_dropped,
        )
        .relative()
        .flex()
        .flex_col()
        .size_full()
        .ui_font(cx)
        .bg(colour_to_rgba(roles.background()))
        .text_color(colour_to_rgba(roles.text()))
        .child(chrome)
        .children(self.node_mode.mode_bar(cx))
        .child(div().flex_1().min_h_0().w_full().child(self.dock.clone()))
        .child(status_bar)
        .child(self.inline_overlay.clone())
        .child(self.sheets.clone())
        .child(self.dialogs.clone())
        .children(hikari_shell::question_layer(window, cx))
        .child(self.toasts.clone())
        .child(self.chrome.read(cx).quick_open())
        .child(self.quick_input.clone())
        .child(self.plugin_input.clone())
        .child(self.context_menu.clone())
        .children(hikari_ai_ui::InlineAiLayer::global(cx))
        .child(self.announcements.read(cx).render_regions())
        .children(chrome::window_edges(window, cx))
    }
}

/// Installed and portable copies share one running app; a user folder set by hand stands alone.
fn instance_location(user_folder: &Path) -> Option<SingleInstanceLocation> {
    match UserFolderEnv::current().user_dir_override {
        Some(_) => SingleInstance::for_session_and_folder(user_folder),
        None => SingleInstance::for_session(),
    }
}

fn runtime_ipc_dir(user_folder: &Path) -> PathBuf {
    #[cfg(unix)]
    if let Ok(xdg) = env::var("XDG_RUNTIME_DIR")
        && !xdg.is_empty()
    {
        return PathBuf::from(xdg).join("hikarisub");
    }
    user_folder.join("runtime")
}

fn app_version() -> String {
    format_version(
        env!("CARGO_PKG_VERSION"),
        option_env!("HIKARI_VERSION_SUFFIX"),
    )
}

fn setup_crash_capture(
    user_folder: &Path,
    monitor_failed: oneshot::Sender<CrashError>,
) -> (Option<CrashGuard>, PanicRecord) {
    let crash_dir = user_folder.join("crashes");
    let record = crash_dir.join(CRASH_RECORD_FILE);
    let panic_record = install_panic_record_hook(record.clone(), app_version());
    let ipc_dir = runtime_ipc_dir(user_folder);
    let socket = ipc_dir.join(format!("crash-{}.sock", std::process::id()));
    let (settled, monitor_settled) = mpsc::channel();
    let guard = CrashGuard::start(&socket, &crash_dir, move |outcome| {
        if let Err(err) = outcome {
            eprintln!("crash monitor disabled: {err}");
            let _ = monitor_failed.send(err);
        }
        let _ = settled.send(());
    });
    if let Some(how) = crash_test::requested() {
        let _ = monitor_settled.recv();
        crash_test::crash_for_test(&how, &record);
    }
    (guard, panic_record)
}

fn test_plugin(args: &[String]) -> ExitCode {
    let name = format!("hikari-plugin-host{}", std::env::consts::EXE_SUFFIX);
    let ended = std::env::current_exe()
        .and_then(|own| Command::new(own.with_file_name(name)).args(args).status());
    match ended {
        Ok(status) => {
            let code = status.code().and_then(|code| u8::try_from(code).ok());
            ExitCode::from(code.unwrap_or(2))
        }
        Err(err) => {
            eprintln!("hikarisub --test-plugin: {err}");
            ExitCode::from(2)
        }
    }
}

fn could_not_open_text(error: String, cx: &App) -> String {
    let mut args = FluentArgs::new();
    args.set("error", error);
    let i18n = cx.global::<I18nHandle>().0.read(cx);
    i18n.format("main-window-could-not-open-its-window", &args)
}

const LONGEST_WAIT_FOR_GIT: Duration = Duration::from_secs(30);

fn main() -> ExitCode {
    if let Some(answered) = hikari_vcs::run_as_git_helper(print_to_callers_terminal) {
        return answered;
    }
    let code = run();
    hikari_ffms2::exit_past_drivers(i32::from(code != ExitCode::SUCCESS));
    code
}

fn run() -> ExitCode {
    #[cfg(windows)]
    if let Some(code) = lifecycle::windows_process_mode(&app_version()) {
        return ExitCode::from(code as u8);
    }
    hikari_os_hooks::hold_running_mutex();
    let start = Instant::now();
    let mut config = match Config::from_process() {
        AppMode::Help => {
            print_to_callers_terminal();
            println!("{}", usage::USAGE);
            return ExitCode::SUCCESS;
        }
        AppMode::Version => {
            print_to_callers_terminal();
            let info = detect_current_package_kind();
            println!(
                "{}",
                format_version_line(&app_version(), info.kind, cfg!(windows))
            );
            return ExitCode::SUCCESS;
        }
        AppMode::UnknownOption(flag) => {
            print_to_callers_terminal();
            eprintln!("Unknown option: {flag}");
            eprintln!("Try 'hikarisub --help' for more information.");
            return ExitCode::from(2);
        }
        AppMode::CheckLibraries => {
            print_to_callers_terminal();
            let program = env::current_exe().unwrap_or_default();
            let program_dir = program.parent().unwrap_or(Path::new(""));
            return match library_check::check_libraries(program_dir) {
                true => ExitCode::SUCCESS,
                false => ExitCode::FAILURE,
            };
        }
        AppMode::ExportDocs(output_dir) => {
            print_to_callers_terminal();
            let Some(dir) = output_dir else {
                eprintln!("usage: hikarisub --export-docs <dir>");
                return ExitCode::from(2);
            };
            return match docs_export::export_docs(&dir, &app_version()) {
                Ok(()) => ExitCode::SUCCESS,
                Err(err) => {
                    eprintln!("export-docs failed: {err}");
                    ExitCode::FAILURE
                }
            };
        }
        AppMode::CrashMonitor { socket, dump_dir } => {
            let stop = Arc::new(AtomicBool::new(false));
            return match run_crash_monitor_server(
                &socket,
                &dump_dir,
                &app_version(),
                &stop,
                std::io::stdin(),
            ) {
                Ok(()) => ExitCode::SUCCESS,
                Err(err) => {
                    eprintln!("crash monitor failed: {err}");
                    ExitCode::FAILURE
                }
            };
        }
        AppMode::Mcp(switch) => return switch.run(),
        AppMode::Mux(args) => {
            print_to_callers_terminal();
            return mux::run_cli(&args);
        }
        AppMode::Compile(args) => {
            print_to_callers_terminal();
            return compile_command::run(&args);
        }
        AppMode::Convert(args) => {
            print_to_callers_terminal();
            return convert_command::run(&args);
        }
        AppMode::TestPlugin(args) => {
            print_to_callers_terminal();
            return test_plugin(&args);
        }
        AppMode::Desktop(cfg) => cfg,
    };
    freed_memory::limit_arenas();

    let interactive = !config.quit_after_first_frame;
    if interactive
        && UpdateInstaller::new(UpdateEnvironment::current(), app_version())
            .install_appimage_at_start(&config.files)
    {
        return ExitCode::SUCCESS;
    }
    let located_folder = UserFolder::current();
    let user_folder = located_folder.root().to_path_buf();
    let user_folder_for_app = Some(user_folder.clone());

    let plugin_runtime =
        PluginRuntimeGlobal::with_sandbox(user_folder_for_app.clone(), Some(Arc::new(OsSandbox)));
    let (services, audio_peaks) =
        build_service_registry_with_audio(&plugin_runtime, Some(&user_folder));
    if let Err(err) =
        check_service_registry(&services, config.strict_services, cfg!(debug_assertions))
    {
        eprintln!("{err}");
        return ExitCode::FAILURE;
    }

    write_trace(
        &config.trace_path,
        &format!("process_start 0 wall={}", wall_ns()),
    );

    let mut handover = None;
    let (wake_tx, mut wake_rx) = futures::channel::mpsc::unbounded();
    if interactive
        && !config.no_single_instance
        && let Some(location) = instance_location(&user_folder)
    {
        let own = launch_handover::Handover::new(located_folder.cache(), location);
        own.take_kept(&mut config.files);
        let wake = Arc::new(move || {
            let _ = wake_tx.unbounded_send(());
        });
        if own.forwards(&config.to_request(), config.health_file.is_none(), wake) {
            return ExitCode::SUCCESS;
        }
        handover = Some(own);
    }

    let moved_in = interactive.then(earlier_folders::move_in);
    let automation_reset = if interactive {
        lifecycle::automation_reset::reset(&located_folder, &app_version())
    } else {
        AutomationReset::default()
    };
    let seed_from = interactive.then(hikari_settings_import::program_folder);
    let seeded_automation = seed_from
        .as_deref()
        .map(|program| located_folder.seed_automation(program))
        .unwrap_or_default();
    let (dictionaries_seeded, seeded_dictionaries) = oneshot::channel();
    let running = handover.clone();
    let (monitor_failed, monitor_failure) = oneshot::channel();
    let (_crash_guard, panic_record) = if interactive {
        let (guard, record) = setup_crash_capture(&user_folder, monitor_failed);
        (guard, Some(record))
    } else {
        (None, None)
    };

    let initial_request = request_to_forwarded(config.to_request());
    let trace_path = config.trace_path.clone();
    let commands_path = config.commands_path.clone();
    let command_out_path = config.command_out_path.clone();
    let quit_after_first = config.quit_after_first_frame;
    let health_file = config.health_file.clone();
    let idle_ms = config.idle_ms;
    let failed = Arc::new(OnceLock::new());
    let failed_for_open = Arc::clone(&failed);

    gpui_platform::application()
        .with_assets(HikariAssets)
        .run(move |cx: &mut App| {
            lifecycle::keep_unsaved_first(cx);
            let credentials = Arc::clone(services.credential_store());
            install_standard_globals(cx, user_folder_for_app.as_deref(), services, plugin_runtime);
            if let Some(moved) = &moved_in {
                earlier_folders::report(moved, cx);
            }
            crash_monitor_log::log_failure(monitor_failure, cx);
            bundled_files::log_seeded(seeded_automation, seeded_dictionaries, cx);
            comparison::install(cx);
            freed_memory::return_on_close(cx);
            projects::install(user_folder_for_app.as_deref(), cx);
            accounts::install(user_folder_for_app.as_deref(), &app_version(), cx);
            source_control::install(credentials, user_folder_for_app.as_deref(), cx);
            lifecycle::install(
                lifecycle::LifecycleConfig {
                    user_folder: user_folder_for_app.clone(),
                    version: app_version(),
                    interactive,
                    health_launch: health_file.is_some(),
                    started_with_paths: !initial_request.files.is_empty(),
                    automation_reset,
                },
                cx,
            );
            audio_wiring::replace_audio_peaks(cx, audio_peaks);
            if interactive {
                presence::install(cx);
            }
            if !quit_after_first && commands_path.is_none() {
                background_open::set_async_launch(true, cx);
            }
            if !initial_request.files.is_empty() || initial_request.pick_folder {
                cx.update_global::<ForwardedLaunchQueue, _>(|queue, _| {
                    queue.take_request(initial_request);
                });
            }

            if let Some(handover) = running {
                handover.install(cx);
                cx.spawn(async move |cx: &mut AsyncApp| {
                    while wake_rx.next().await.is_some() {
                        let incoming = handover.received();
                        if incoming.is_empty() {
                            continue;
                        }
                        cx.update(|cx| {
                            windows::take_forwarded(
                                incoming.into_iter().map(request_to_forwarded).collect(),
                                cx,
                            );
                        });
                    }
                })
                .detach();
            }

            if cfg!(windows) || cx.compositor_name() == "X11" {
                hikari_dock::set_front_window_finder(hikari_os_hooks::front_window_at, cx);
            }
            let bounds =
                lifecycle::main_window_bounds(cx).or_else(|| panels::layout_main_window_bounds(cx));
            let trace_for_frame = trace_path.clone();
            let old_dictionaries_in = user_folder_for_app.clone();
            let opened = windows::open(bounds, cx, move |window: &mut Window, cx: &mut App| {
                projects::open_launch_folders(WindowId(0), cx);
                lifecycle::attach_main_window(window, cx);
                window.on_next_frame(move |window: &mut Window, cx: &mut App| {
                    lifecycle::telemetry::app_started(window, start.elapsed(), cx);
                    lifecycle::first_frame(cx);
                    launch_handover::tell_given_up(cx);
                    load_dictionaries(
                        move || {
                            if let Some(folder) = &old_dictionaries_in {
                                merge_old_dictionary_folder(folder);
                            }
                            if let Some(program) = &seed_from {
                                let seeded = located_folder.seed_dictionaries(program);
                                let _ = dictionaries_seeded.send(seeded);
                            }
                        },
                        cx,
                    );
                    if let Some(health) = &health_file {
                        UpdateInstaller::new(UpdateEnvironment::current(), app_version())
                            .report_healthy(&health.to_string_lossy());
                    }
                    let ns = start.elapsed().as_nanos();
                    let mem = process_memory();
                    write_trace(
                        &trace_for_frame,
                        &format!("first_frame {ns} wall={}", wall_ns()),
                    );
                    write_trace(
                        &trace_for_frame,
                        &format!(
                            "memory.first_frame {ns} rss={} peak={} pss={} anon={}",
                            mem.rss_bytes, mem.peak_bytes, mem.pss_bytes, mem.anon_bytes
                        ),
                    );
                    match window.gpu_specs() {
                        Some(specs) => println!(
                            "gpu_specs: device={:?} driver={:?} info={:?} software={}",
                            specs.device_name,
                            specs.driver_name,
                            specs.driver_info,
                            specs.is_software_emulated
                        ),
                        None => println!("gpu_specs: none"),
                    }
                    println!("first_frame_ms: {:.3}", ns as f64 / 1_000_000.0);
                    println!(
                        "memory_first_frame: rss={} peak={} pss={} anon={}",
                        mem.rss_bytes, mem.peak_bytes, mem.pss_bytes, mem.anon_bytes
                    );
                    let webview_backend = cx
                        .try_global::<WebViewRuntime>()
                        .map_or("none", |rt| rt.backend.name());
                    println!("webview_backend: {webview_backend}");

                    let finish_after_commands = {
                        let trace_for_idle = trace_for_frame.clone();
                        Box::new(move |_window: &mut Window, cx: &mut App| {
                            if !quit_after_first {
                                let_plugins_start(cx);
                                start_marketplace(cx);
                                source_control::follow_files(cx);
                            }

                            if quit_after_first && idle_ms == 0 {
                                background_save::quit_after_saves(cx);
                            } else if idle_ms > 0 {
                                let trace_for_idle = trace_for_idle.clone();
                                cx.spawn(async move |cx: &mut AsyncApp| {
                                    cx.background_executor()
                                        .timer(Duration::from_millis(idle_ms))
                                        .await;
                                    let idle_ns = start.elapsed().as_nanos();
                                    let idle_mem = process_memory();
                                    write_trace(
                                        &trace_for_idle,
                                        &format!("idle {idle_ns} wall={}", wall_ns()),
                                    );
                                    write_trace(
                                        &trace_for_idle,
                                        &format!(
                                            "memory.idle {idle_ns} rss={} peak={} pss={} anon={}",
                                            idle_mem.rss_bytes,
                                            idle_mem.peak_bytes,
                                            idle_mem.pss_bytes,
                                            idle_mem.anon_bytes
                                        ),
                                    );
                                    println!(
                                        "memory_idle: rss={} peak={} pss={} anon={}",
                                        idle_mem.rss_bytes,
                                        idle_mem.peak_bytes,
                                        idle_mem.pss_bytes,
                                        idle_mem.anon_bytes
                                    );
                                    cx.update(|cx| {
                                        video_wiring::emit_video_playback_trace(
                                            &trace_for_idle,
                                            idle_mem.rss_bytes,
                                            idle_mem.peak_bytes,
                                            idle_mem.pss_bytes,
                                            cx,
                                        );
                                        background_save::quit_after_saves(cx);
                                    });
                                })
                                .detach();
                            }
                        })
                    };

                    if let Some(ref cmd_path) = commands_path {
                        match read_requests(cmd_path) {
                            Ok(requests) => {
                                PerfCommandRunner::start(
                                    requests,
                                    start,
                                    trace_for_frame.clone(),
                                    command_out_path.clone(),
                                    finish_after_commands,
                                    window,
                                    cx,
                                );
                            }
                            Err(err) => {
                                eprintln!("failed reading perf commands: {err}");
                                finish_after_commands(window, cx);
                            }
                        }
                    } else {
                        if !quit_after_first && idle_ms == 0 {
                            chrome::open_getting_started_if_due(window, cx);
                        }
                        finish_after_commands(window, cx);
                    }
                });
                cx.new(|cx| ShellWindow::new(window, cx))
            });
            cx.spawn(async move |cx: &mut AsyncApp| {
                if let Err(err) = opened.await {
                    eprintln!("open_window failed: {err:#}");
                    cx.update(|cx| {
                        let _ = failed_for_open.set(could_not_open_text(format!("{err:#}"), cx));
                        cx.quit();
                    });
                }
            })
            .detach();
            cx.activate(true);
        });

    if interactive && let Some(text) = failed.get() {
        show_error_box(windows::APP_NAME, text);
    }
    hikari_vcs::wait_for_running_writes(LONGEST_WAIT_FOR_GIT);
    background_writes::finish();
    drop(panic_record);
    lifecycle::exec_exit_action(handover.and_then(|h| h.close()));
    if failed.get().is_some() {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hikari_panel_video::VideoFrameSourceHandle;
    use serde_json::json;

    #[test]
    fn parses_cli_flags_and_perf_env() {
        let cwd = Path::new("/work");
        let AppMode::Desktop(cfg) = Config::from_args_and_env(
            [
                "--quit-after-first-frame",
                "--idle-ms",
                "250",
                "--strict-services",
                "--new-window",
                "--hikari-updated-from=0.1.0-beta.6",
                "ep01.ass",
                "--hikari-health=/c/health-0.1.0-beta.8",
                "hikarisub://settings/theme",
            ],
            cwd,
            Some("/tmp/trace.log".to_owned()),
            None,
            Some("/tmp/cmds.jsonl".to_owned()),
            Some("/tmp/out.jsonl".to_owned()),
            None,
        ) else {
            panic!("expected desktop mode");
        };
        assert!(cfg.quit_after_first_frame);
        assert_eq!(cfg.idle_ms, 250);
        assert!(cfg.strict_services);
        assert_eq!(cfg.window_request, WindowRequest::New);
        assert_eq!(cfg.trace_path, Some(PathBuf::from("/tmp/trace.log")));
        assert_eq!(cfg.commands_path, Some(PathBuf::from("/tmp/cmds.jsonl")));
        assert_eq!(cfg.command_out_path, Some(PathBuf::from("/tmp/out.jsonl")));
        assert_eq!(cfg.files.len(), 2);
        assert_eq!(cfg.files[1], "hikarisub://settings/theme");
        assert_eq!(
            cfg.health_file,
            Some(PathBuf::from("/c/health-0.1.0-beta.8"))
        );

        let AppMode::Desktop(env_quit) = Config::from_args_and_env(
            Vec::<&str>::new(),
            cwd,
            Some(String::new()),
            Some("first_frame".to_owned()),
            None,
            None,
            Some("1".to_owned()),
        ) else {
            panic!("expected desktop mode");
        };
        assert!(env_quit.quit_after_first_frame);
        assert!(env_quit.strict_services);
        assert_eq!(env_quit.idle_ms, 0);
        assert_eq!(env_quit.trace_path, None);

        let mode = Config::from_args_and_env(
            [CRASH_MONITOR_FLAG, "/tmp/c.sock", "/tmp/dumps"],
            cwd,
            None,
            None,
            None,
            None,
            None,
        );
        assert_eq!(
            mode,
            AppMode::CrashMonitor {
                socket: PathBuf::from("/tmp/c.sock"),
                dump_dir: PathBuf::from("/tmp/dumps"),
            }
        );
    }

    #[test]
    fn service_registry_startup_check_enforces_pending_and_strict_modes() {
        let plugin_runtime = PluginRuntimeGlobal::new(None);
        let wired = build_service_registry(&plugin_runtime, None);
        assert!(!wired.audio_peaks().is_noop());
        assert_eq!(
            wired.audio_peaks().peaks(0, 1000, 4),
            Err(hikari_seams::AudioPeaksError::NoAudio)
        );
        assert!(!wired.missing().contains(&"audio_peaks"));
        assert!(!wired.missing().contains(&"lua_node_executor"));
        assert!(check_service_registry(&wired, false, true).is_ok());
        let missing = wired.missing();
        for b7_slot in [
            "spell_checker",
            "font_resolver",
            "text_measure",
            "glyph_outlines",
        ] {
            assert!(
                !missing.contains(&b7_slot),
                "B7 slot `{b7_slot}` must be wired in build_service_registry"
            );
        }
        use hikari_seams::{MorphAnalyzer, RegexEngine};
        let expected_regex_noop = Pcre2Engine::new().is_noop();
        let expected_morph_noop = LazyMecabAnalyzer::new(Vec::new()).is_noop();
        assert_eq!(wired.regex_engine().is_noop(), expected_regex_noop);
        assert_eq!(wired.morph_analyzer().is_noop(), expected_morph_noop);
        assert_eq!(missing.contains(&"regex_engine"), expected_regex_noop);
        assert_eq!(missing.contains(&"morph_analyzer"), expected_morph_noop);
        assert_eq!(
            check_service_registry(&wired, true, false).is_ok(),
            !expected_regex_noop && !expected_morph_noop
        );
        if cfg!(feature = "vcpkg") {
            assert!(!expected_regex_noop);
            assert!(!expected_morph_noop);
        }
        let empty = ServiceRegistry::new();
        assert!(check_service_registry(&empty, false, true).is_err());
        assert!(check_service_registry(&empty, true, false).is_err());

        for &(slot, card) in PENDING_1B_SERVICES {
            assert!(
                hikari_seams::SERVICE_SLOTS.contains(&slot),
                "stale pending slot `{slot}` ({card})"
            );
            assert!(!card.is_empty());
        }

        let dirs = unidic_candidate_dirs(
            Some(Path::new("/opt/unidic")),
            Some(Path::new("/home/user/.hikari")),
            Some(Path::new("/usr/bin")),
        );
        assert_eq!(
            dirs,
            vec![
                PathBuf::from("/opt/unidic"),
                PathBuf::from("/home/user/.hikari/dictionaries/unidic"),
                PathBuf::from("/usr/bin/Dictionary/unidic-lite"),
                PathBuf::from("/usr/bin/dictionaries/unidic"),
                PathBuf::from("/usr/share/hikarisub/unidic"),
            ]
        );
    }

    #[test]
    fn parses_linux_proc_memory_fields() {
        let status =
            "Name:\thikarisub\nVmHWM:\t  128000 kB\nVmRSS:\t   96000 kB\nRssAnon:\t32000 kB\n";
        let smaps = "00400000-7fff00000000 ---p 00000000 00:00 0 [rollup]\nPss:\t   64000 kB\n";
        assert_eq!(
            parse_proc_memory(status, smaps),
            MemorySample {
                rss_bytes: 96_000 * 1024,
                peak_bytes: 128_000 * 1024,
                pss_bytes: 64_000 * 1024,
                anon_bytes: 32_000 * 1024,
            }
        );
    }

    #[test]
    fn shell_window_installs_standard_globals_and_runs_perf_commands() {
        let result = hikari_test_support::run_headless(|session| async move {
            let expected = session.update(|cx| {
                let plugin_runtime = PluginRuntimeGlobal::new(None);
                let services = build_service_registry(&plugin_runtime, None);
                install_standard_globals(cx, None, services, plugin_runtime);
                assert!(cx.has_global::<TaskPoolGlobal>());
                assert!(cx.has_global::<PluginRuntimeGlobal>());
                assert!(cx.has_global::<SettingsHandle>());
                assert!(cx.has_global::<I18nHandle>());
                assert!(cx.has_global::<WorkspaceHandle>());
                assert!(cx.has_global::<SharedSessionHandle>());
                assert!(cx.has_global::<MediaSessionHandle>());
                assert!(cx.has_global::<EditorFocusHandle>());
                assert!(cx.has_global::<ProblemsHandle>());
                assert!(cx.has_global::<ServiceRegistryGlobal>());
                assert!(cx.has_global::<SpellingServiceHandle>());
                assert!(cx.has_global::<GrammarServiceHandle>());
                assert!(hikari_spelling_ui::is_spelling_ui_registered(cx));
                assert!(cx.has_global::<FontCatalogsHandle>());
                assert!(cx.has_global::<hikari_fonts_ui::FontCollectorHandle>());
                assert!(cx.has_global::<ToastHandle>());
                assert!(cx.has_global::<InlineOverlayHandle>());
                assert!(cx.has_global::<hikari_shell::OverlayOcclusionHandle>());
                assert!(cx.has_global::<hikari_shell::VideoOverlayRegistry>());
                assert!(
                    cx.global::<SettingsPageRegistry>()
                        .has_section("lineEditor.tagButtons")
                );
                assert!(cx.has_global::<AiSettingsBridgeHandle>());
                assert!(
                    cx.global::<SettingsPageRegistry>()
                        .get(&hikari_shell::SettingsPageId::new(
                            hikari_ai_ui::AI_SETTINGS_PAGE_ID,
                        ))
                        .is_some()
                );
                assert!(
                    cx.global::<PanelRegistrationStore>()
                        .descriptor(hikari_ai_ui::PANEL_AGENT)
                        .is_some()
                );
                assert!(
                    cx.global::<PanelRegistrationStore>()
                        .get(hikari_panel_video::PANEL_VIDEO)
                        .is_some()
                );
                assert!(cx.has_global::<AutomationCommandsGlobal>());
                assert!(cx.has_global::<WebViewRuntime>());
                assert!(
                    cx.global::<CommandRegistry>()
                        .has_handler(hikari_automation_ui::COMMAND_AUTOMATION_RUN_MACRO)
                );
                assert!(
                    cx.global::<CommandRegistry>()
                        .has_handler(hikari_automation_ui::COMMAND_KARAOKE_APPLY_TEMPLATE)
                );
                cx.global::<AutomationCommandsGlobal>().executor.shutdown();
                assert!(
                    cx.global::<WebViewRuntime>()
                        .clear_loaded_on_clean_close()
                        .is_ok()
                );

                cx.update_global::<CommandRegistry, _>(|reg, _| {
                    reg.register_handler("GLOBAL_OPEN_SUBS", |args, window, _cx| {
                        assert!(window.is_some());
                        Ok(json!({ "arg": args }))
                    });
                });

                let bg = active_theme(cx).roles.background();
                [bg.r(), bg.g(), bg.b(), bg.a()]
            });
            session.update(|cx| {
                let settings = cx.global::<SettingsHandle>().0.clone();
                settings.update(cx, |s, cx| {
                    s.set(hikari_settings::ids::AI_OFF, false, cx).unwrap();
                });
            });
            session.update(|cx| {
                assert!(
                    cx.global::<CommandRegistry>()
                        .availability(hikari_ai_ui::CMD_SHOW_AI_AGENT, cx)
                        .is_enabled()
                );
                let settings = cx.global::<SettingsHandle>().0.clone();
                settings.update(cx, |s, cx| {
                    s.set(hikari_settings::ids::AI_OFF, true, cx).unwrap();
                });
            });
            session.update(|cx| {
                assert!(
                    !cx.global::<CommandRegistry>()
                        .availability(hikari_ai_ui::CMD_SHOW_AI_AGENT, cx)
                        .is_enabled()
                );
            });
            let win = session
                .open_window(hikari_test_support::viewport(1280, 800), |window, cx| {
                    cx.new(|cx| ShellWindow::new(window, cx))
                })
                .await?;
            let frame = session.capture_frame(win)?;
            assert_eq!((frame.width, frame.height), (1280, 800));
            let _ = expected;
            assert!(frame.rgba.iter().any(|&b| b != 0));

            let responses = session.update_window(win, |_, window, cx| {
                struct TestPage;
                impl hikari_shell::SettingsPageRegistration for TestPage {
                    fn meta(&self) -> hikari_shell::SettingsPageMeta {
                        hikari_shell::SettingsPageMeta {
                            id: hikari_shell::SettingsPageId::new("test.page"),
                            title_ftl: std::borrow::Cow::Borrowed("settings-title"),
                            icon: None,
                            order: 10,
                            supports_project_tab: false,
                            sections: Vec::new(),
                        }
                    }

                    fn build(
                        &self,
                        _state: Entity<hikari_shell::SettingsPageState>,
                        _window: &mut Window,
                        cx: &mut App,
                    ) -> gpui::AnyView {
                        struct EmptyPage;
                        impl Render for EmptyPage {
                            fn render(
                                &mut self,
                                _window: &mut Window,
                                _cx: &mut Context<Self>,
                            ) -> impl IntoElement {
                                div()
                            }
                        }
                        assert!(cx.has_global::<hikari_shell::SettingsPageRegistry>());
                        assert!(cx.has_global::<ScreenSamplerFactoryGlobal>());
                        let backend = (cx.global::<ScreenSamplerFactoryGlobal>().0)();
                        assert!(!backend.platform_name().is_empty());
                        cx.new(|_| EmptyPage).into()
                    }
                }
                cx.update_global::<hikari_shell::SettingsPageRegistry, _>(|reg, _| {
                    reg.register(TestPage);
                });
                let state = cx.new(|_| hikari_shell::SettingsPageState::default());
                assert!(
                    hikari_shell::SettingsPageRegistry::build_global(
                        &hikari_shell::SettingsPageId::new("test.page"),
                        state,
                        window,
                        cx,
                    )
                    .is_some()
                );

                assert!(cx.has_global::<hikari_panel_video::VideoResizeSinkHandle>());
                assert!(hikari_panel_video::active_video_panel(cx).is_some());

                let reqs = vec![
                    CommandRequest::new("GLOBAL_OPEN_SUBS").with_args(json!({"file": "a.ass"})),
                    CommandRequest::new("GLOBAL_NEXT_FRAME"),
                    CommandRequest::new("GLOBAL_VIDEO_ZOOM_200"),
                    CommandRequest::new("GLOBAL_RESET_VIDEO_ZOOM"),
                    CommandRequest::new("VIDEO_FULL_SCREEN"),
                    CommandRequest::new("VIDEO_FULL_SCREEN"),
                    CommandRequest::new("NO_SUCH_COMMAND"),
                ];
                run_perf_commands(&reqs, Instant::now(), &None, window, cx)
            })?;
            assert_eq!(responses.len(), 7);
            assert!(responses[0].ok);
            assert_eq!(responses[0].result, json!({ "arg": { "file": "a.ass" } }));
            assert!(responses[1..6].iter().all(|r| !r.ok && r.error.is_some()));
            assert!(!responses[6].ok);
            assert!(responses[6].error.is_some());
            Ok(())
        });
        result.expect("shell window renders offscreen and runs perf commands");
    }

    #[test]
    fn switches_that_only_print_open_no_window_unless_after_double_dash() {
        let mode = |args: &[&str]| {
            Config::from_args_and_env(args, Path::new("/tmp"), None, None, None, None, None)
        };
        assert_eq!(mode(&["--version"]), AppMode::Version);
        for args in [&["--help"][..], &["-h"], &["ep.hss", "-n", "--help"]] {
            assert_eq!(mode(args), AppMode::Help, "{args:?}");
        }
        for print in ["--version", "--help"] {
            assert!(matches!(mode(&["--", print]), AppMode::Desktop(_)));
        }
        let own_help = AppMode::Compile(vec!["--help".to_owned()]);
        assert_eq!(mode(&["compile", "--help"]), own_help);
        let compile = ["compile", "in.hss", "-o", "out.ass"];
        let compile =
            Config::from_args_and_env(compile, Path::new("/tmp"), None, None, None, None, None);
        let args = ["in.hss", "-o", "out.ass"].map(String::from);
        assert_eq!(compile, AppMode::Compile(args.to_vec()));

        assert_eq!(
            mode(&["convert", "--help"]),
            AppMode::Convert(vec!["--help".to_owned()])
        );
        let convert = ["convert", "in.ass", "-o", "out.hss", "--strip-fx", "--json"];
        assert_eq!(
            mode(&convert),
            AppMode::Convert(
                ["in.ass", "-o", "out.hss", "--strip-fx", "--json"]
                    .map(String::from)
                    .to_vec()
            )
        );

        assert_eq!(
            mode(&["--definitely-not-a-flag"]),
            AppMode::UnknownOption("--definitely-not-a-flag".to_owned())
        );
        assert_eq!(mode(&["-z"]), AppMode::UnknownOption("-z".to_owned()));
        assert_eq!(
            mode(&["ep.ass", "--bogus"]),
            AppMode::UnknownOption("--bogus".to_owned())
        );
        let AppMode::Desktop(weird) = mode(&["--", "-weird.ass"]) else {
            panic!("expected desktop mode for -- -weird.ass");
        };
        assert_eq!(weird.files, vec!["/tmp/-weird.ass"]);
        assert_eq!(
            mode(&["--export-docs", "/tmp/out"]),
            AppMode::ExportDocs(Some(PathBuf::from("/tmp/out")))
        );
        assert_eq!(
            mode(&["mux", "in.hss", "-o", "out.mkv"]),
            AppMode::Mux(["in.hss", "-o", "out.mkv"].map(String::from).to_vec())
        );
    }

    #[gpui::test]
    fn agent_panel_registration_wires_restore_checkpoint_and_reverts_subtitles_atomically(
        cx: &mut gpui::TestAppContext,
    ) {
        use hikari_shell::PanelRegistration as _;

        cx.update(|cx| {
            hikari_dock::init(cx);
            hikari_shell::ensure_theme_initialized(cx);
        });

        let workspace = cx.new(|_| hikari_shell::WorkspaceEntity::new());
        let doc_id = workspace.update(cx, |ws, cx| {
            let loaded = hikari_ass::load_ass(
                b"[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,,Original dialogue\nDialogue: 0,0:00:03.00,0:00:05.00,Default,,0,0,0,,Second original\n",
            );
            ws.create_unsaved(hikari_document::SubtitleDocument::new(loaded.document), cx)
        });
        cx.update(|cx| cx.set_global(WorkspaceHandle(workspace.clone())));

        let review = Arc::new(ReviewController::new());
        let turn_id = review.with_review_mut(|r| r.begin_turn("ai:agent", "Rewrite line 1", 0));
        let session = workspace
            .read_with(cx, |ws, _| ws.session_entity(doc_id))
            .expect("session");
        session.update(cx, |entity, cx| {
            entity
                .update_session(cx, |s| {
                    let ids: Vec<_> = s.document().lines().map(|l| l.id).collect();
                    let before1 = s.document().clone();
                    let prev1 = s.content_id();
                    let line1_id = ids[0];
                    let cmd1 = hikari_document::Command::new(
                        b"AI edit 1".to_vec(),
                        s.revision(),
                        std::collections::BTreeSet::new(),
                        false,
                        move |doc| {
                            let mut line = (**doc.line(line1_id).expect("line")).clone();
                            line.text = b"AI rewritten dialogue".to_vec();
                            doc.replace_line(hikari_subtitle::SharedLine::new(line))
                        },
                    );
                    s.run(cmd1)?;
                    review.with_review_mut(|r| {
                        r.record(
                            doc_id,
                            "ai:agent",
                            "AI",
                            "Rewrite line 1",
                            &before1,
                            prev1,
                            s,
                        );
                    });

                    let before2 = s.document().clone();
                    let prev2 = s.content_id();
                    let line2_id = ids[1];
                    let cmd2 = hikari_document::Command::new(
                        b"AI edit 2".to_vec(),
                        s.revision(),
                        std::collections::BTreeSet::new(),
                        false,
                        move |doc| {
                            let mut line = (**doc.line(line2_id).expect("line")).clone();
                            line.text = b"Second rewritten".to_vec();
                            doc.replace_line(hikari_subtitle::SharedLine::new(line))
                        },
                    );
                    s.run(cmd2)?;
                    review.with_review_mut(|r| {
                        r.record(
                            doc_id,
                            "ai:agent",
                            "AI",
                            "Rewrite line 2",
                            &before2,
                            prev2,
                            s,
                        );
                    });
                    Ok::<(), hikari_document::CommandRefusal>(())
                })
                .expect("ai edits applied");
        });
        let change_ids: Vec<u64> =
            review.with_review(|r| r.changes(doc_id).iter().map(|c| c.id).collect());
        assert_eq!(change_ids.len(), 2);

        let settings = cx
            .new(|_| hikari_shell::SettingsEntity::in_memory(hikari_settings::Defaults::default()));
        let store = cx.read(|cx| new_ai_settings_store(settings.read(cx)));
        store
            .lock()
            .expect("settings")
            .set(hikari_settings::ids::AI_OFF, false)
            .expect("ai on");
        let features = AiFeatures::new(Arc::clone(&store), AiFeaturePorts::default());
        let _hub = cx.update(|cx| AiReviewHub::install(Arc::clone(&review), features.clone(), cx));

        struct EmptyHost;
        impl hikari_ai::agent_controller::AgentWorkspaceHost for EmptyHost {}
        let controller = AgentController::new(features, store, Arc::new(EmptyHost), None);

        let reg = build_agent_panel_registration(controller, None);
        let i18n = cx.new(|_| hikari_shell::I18nEntity::new(hikari_i18n::I18n::bundled()));
        struct PanelHost(Entity<hikari_ai_ui::AgentPanelView>);
        impl Render for PanelHost {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div().size_full().child(self.0.clone())
            }
        }
        let mut agent_panel: Option<Entity<hikari_ai_ui::AgentPanelView>> = None;
        let window = cx.add_window(|window, cx| {
            let entry = reg.build_entry(&i18n, window, cx);
            let panel = entry
                .any_view()
                .downcast::<hikari_ai_ui::AgentPanelView>()
                .expect("AgentPanelView");
            agent_panel = Some(panel.clone());
            PanelHost(panel)
        });
        let _vcx = gpui::VisualTestContext::from_window(window.into(), cx);
        let panel = agent_panel.expect("panel built");
        assert!(
            cx.read(|cx| panel.read(cx).has_restore_checkpoint()),
            "hikari-app must wire AgentPanelView::set_restore_checkpoint"
        );

        let wrong_doc_undo = cx.update(|cx| {
            handle_agent_timeline_action(
                TimelineAction::UndoChange {
                    change_id: change_ids[1],
                    document: Some(doc_id.0 + 999),
                },
                None,
                cx,
            )
        });
        assert!(!wrong_doc_undo);
        let missing_undo = cx.update(|cx| {
            handle_agent_timeline_action(
                TimelineAction::UndoBatchEdit {
                    change_id: 999_999,
                    document: Some(doc_id.0),
                },
                None,
                cx,
            )
        });
        assert!(!missing_undo);

        let scoped_undo = cx.update(|cx| {
            handle_agent_timeline_action(
                TimelineAction::UndoChange {
                    change_id: change_ids[1],
                    document: Some(doc_id.0),
                },
                None,
                cx,
            )
        });
        assert!(scoped_undo);
        let lines_after_scoped = cx.read(|cx| {
            let ws = workspace.read(cx);
            let s = ws.session(doc_id, cx).expect("session");
            s.document()
                .lines()
                .map(|l| String::from_utf8_lossy(&l.text).into_owned())
                .collect::<Vec<_>>()
        });
        assert_eq!(
            lines_after_scoped,
            vec!["AI rewritten dialogue", "Second original"]
        );

        let outcome = cx.update(|cx| {
            handle_agent_restore_checkpoint(
                RestoreCheckpointRequest {
                    turn: turn_id,
                    include_my_edits: false,
                    include_changed_files: false,
                },
                cx,
            )
        });
        assert_eq!(outcome, RestoreCheckpointOutcome::Restored);
        let restored_lines = cx.read(|cx| {
            let ws = workspace.read(cx);
            let s = ws.session(doc_id, cx).expect("session");
            s.document()
                .lines()
                .map(|l| String::from_utf8_lossy(&l.text).into_owned())
                .collect::<Vec<_>>()
        });
        assert_eq!(restored_lines, vec!["Original dialogue", "Second original"]);
    }

    #[test]
    fn webview_backend_matches_feature_gate() {
        let backend = build_webview_backend();
        #[cfg(feature = "webview-panel")]
        {
            assert_eq!(backend.uses_https_scheme(), cfg!(windows));
            assert_eq!(backend.name(), "wry");
        }
        #[cfg(not(feature = "webview-panel"))]
        {
            assert!(!backend.uses_https_scheme());
            assert_eq!(backend.name(), "disabled");
        }

        assert_eq!(
            webview_ledger_path(Some(Path::new("/tmp/hikari-user"))),
            PathBuf::from("/tmp/hikari-user/plugin-panels.json")
        );
    }

    #[test]
    fn subtitle_renderer_and_video_frame_source_are_wired_in_app() {
        let plugin_runtime = PluginRuntimeGlobal::new(None);
        let services = build_service_registry(&plugin_runtime, None);
        assert!(!services.missing().contains(&"subtitle_renderer"));
        assert!(!services.subtitle_renderer().is_noop());
        assert!(check_service_registry(&services, false, true).is_ok());

        let result = hikari_test_support::run_headless(|session| async move {
            session.update(|cx| {
                let runtime = PluginRuntimeGlobal::new(None);
                let wired = build_service_registry(&runtime, None);
                install_standard_globals(cx, None, wired, runtime);
                assert!(cx.has_global::<VideoFrameSourceHandle>());
                let source = Arc::clone(&cx.global::<VideoFrameSourceHandle>().0);
                assert!(source.metadata().is_none());
                assert!(source.current_video_frame().is_none());
                assert!(source.current_subtitle_overlay().is_none());
            });
            Ok(())
        });
        result.expect("install_standard_globals installs VideoFrameSourceHandle");
    }
}
