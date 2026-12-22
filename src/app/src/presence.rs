//! What HikariSub's Discord status shows, read from the active window while the status is on.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;
use std::time::Duration;

use gpui::{AnyWindowHandle, App, AsyncApp, Global, Pixels, Point, SharedString};
use hikari_ai::agent_controller::AgentController;
use hikari_automation_ui::PANEL_TEMPLATE_EDITOR;
use hikari_document::DocumentId;
use hikari_fonts_ui::{CollectorStage, FontCollectorHandle};
use hikari_node_panel::NodeEffectsHandle;
use hikari_panel_video::active_video_panel;
use hikari_plugins_ui::PluginRuntimeGlobal;
use hikari_presence::{
    Activity, DiscordPresence, LocalSocketTransport, PresenceConfig, PresenceOptions,
    PresenceTexts, ProjectChoice, TabState, WorkspaceState,
};
use hikari_settings::WindowId;
use hikari_settings_ui::{DiscordPreview, DiscordSettingsHost};
use hikari_shell::{
    I18nHandle, ProjectsHandle, SettingsChanged, SettingsHandle, WorkspaceHandle, window_project,
};
use hikari_tools::qc_notes::document_qc_notes;
use hikari_tools_ui::{PROBLEMS_PANEL_NAME, STYLE_MANAGER_PANEL_NAME};
use serde_json::Value;

use crate::panels::{PRESET_TYPESETTING, base_preset};

const REFRESH: Duration = Duration::from_secs(1);
const REVIEWING_AFTER_NOTE_MS: i64 = 5 * 60 * 1000;

/// The agent whose turns count as "With the AI agent".
pub(crate) struct PresenceAgent(pub AgentController);

impl Global for PresenceAgent {}

struct Presence {
    discord: DiscordPresence<LocalSocketTransport>,
    refreshing: bool,
    key_pressed: bool,
    pointers: HashMap<gpui::WindowId, Point<Pixels>>,
    notes: Option<(DocumentId, usize)>,
}

impl Global for Presence {}

pub(crate) fn install(cx: &mut App) {
    let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) else {
        return;
    };
    cx.set_global(Presence {
        discord: DiscordPresence::new(PresenceConfig::default(), LocalSocketTransport),
        refreshing: false,
        key_pressed: false,
        pointers: HashMap::new(),
        notes: None,
    });
    cx.set_global(DiscordSettingsHost {
        preview: Rc::new(preview),
        plugins: Rc::new(plugins),
    });
    cx.subscribe(&settings, |_, event: &SettingsChanged, cx| {
        if event.full_reload
            || event
                .changed_ids
                .iter()
                .any(|id| id.starts_with("privacy.discord"))
        {
            keep_refreshing(cx);
        }
    })
    .detach();
    cx.intercept_keystrokes(|_, _, cx| {
        if cx.has_global::<Presence>() {
            cx.global_mut::<Presence>().key_pressed = true;
        }
    })
    .detach();
    cx.on_app_quit(|cx| {
        if cx.has_global::<Presence>() {
            cx.remove_global::<Presence>();
        }
        async {}
    })
    .detach();
    keep_refreshing(cx);
}

fn preview(cx: &App) -> DiscordPreview {
    let Some(shown) = cx.try_global::<Presence>().map(|p| p.discord.preview()) else {
        return DiscordPreview::default();
    };
    let text = |value: Option<&Value>| {
        value
            .and_then(Value::as_str)
            .map(str::to_owned)
            .unwrap_or_default()
    };
    DiscordPreview {
        details: text(shown.get("details")),
        state: text(shown.get("state")),
        elapsed: shown.contains_key("timestamps"),
        mode: text(shown.get("assets").and_then(|a| a.get("small_image"))),
        buttons: shown
            .get("buttons")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|button| text(button.get("label")))
            .collect(),
    }
}

fn plugins(cx: &App) -> Vec<(String, SharedString)> {
    cx.try_global::<PluginRuntimeGlobal>()
        .map(|runtime| {
            runtime.with_state(|state| {
                let plugins = state.plugins.values();
                plugins
                    .filter(|p| p.enabled && p.manifest.permissions.presence.is_some())
                    .map(|p| (p.id.clone(), p.name.clone().into()))
                    .collect()
            })
        })
        .unwrap_or_default()
}

pub(crate) fn is_installed(cx: &App) -> bool {
    cx.has_global::<Presence>()
}

pub(crate) fn set_plugin_text(plugin: &str, text: &str, cx: &mut App) {
    if is_installed(cx) {
        cx.global_mut::<Presence>()
            .discord
            .set_plugin_text(plugin, text);
    }
}

fn enabled_plugins(cx: &App) -> BTreeSet<String> {
    cx.try_global::<PluginRuntimeGlobal>()
        .map(|runtime| {
            runtime.with_state(|state| {
                let plugins = state.plugins.values();
                plugins
                    .filter(|p| p.enabled)
                    .map(|p| p.id.clone())
                    .collect()
            })
        })
        .unwrap_or_default()
}

fn keep_refreshing(cx: &mut App) {
    if !refresh(cx) || std::mem::replace(&mut cx.global_mut::<Presence>().refreshing, true) {
        return;
    }
    cx.spawn(async move |cx: &mut AsyncApp| {
        loop {
            cx.background_executor().timer(REFRESH).await;
            let on = cx.update(|cx| {
                let on = refresh(cx);
                if !on && cx.has_global::<Presence>() {
                    cx.global_mut::<Presence>().refreshing = false;
                }
                on
            });
            if !on {
                return;
            }
        }
    })
    .detach();
}

fn refresh(cx: &mut App) -> bool {
    let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) else {
        return false;
    };
    if !cx.has_global::<Presence>() {
        return false;
    }
    let options = PresenceOptions::from_hub(settings.read(cx).hub(), texts(cx));
    if !options.enabled {
        cx.global_mut::<Presence>().discord.set_options(options);
        return false;
    }
    let shell = crate::windows::last_used(cx);
    let state = workspace_state(shell, cx);
    let notes = active_notes(cx);
    let pointers = pointers(cx);
    let background = cx.active_window().is_none();
    let plugins = enabled_plugins(cx);

    let presence = cx.global_mut::<Presence>();
    let note_added = matches!(
        (presence.notes, notes),
        (Some((was_in, before)), Some((is_in, now))) if was_in == is_in && now > before
    );
    presence.notes = notes;
    let moved = std::mem::replace(&mut presence.pointers, pointers);
    let input = std::mem::take(&mut presence.key_pressed)
        || presence
            .pointers
            .iter()
            .any(|(window, at)| moved.get(window).is_some_and(|before| before != at));
    let discord = &mut presence.discord;
    discord.set_options(options);
    discord.set_workspace(state);
    discord.set_in_background(background);
    discord.keep_plugin_texts(&plugins);
    if input {
        discord.note_input();
    }
    if note_added {
        discord.hold_going(Activity::Reviewing, REVIEWING_AFTER_NOTE_MS);
    }
    discord.tick();
    true
}

fn pointers(cx: &mut App) -> HashMap<gpui::WindowId, Point<Pixels>> {
    cx.windows()
        .into_iter()
        .filter_map(|window| {
            let at = window
                .update(cx, |_, window, _| window.mouse_position())
                .ok()?;
            Some((window.window_id(), at))
        })
        .collect()
}

fn active_notes(cx: &App) -> Option<(DocumentId, usize)> {
    let workspace = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
    let id = workspace.active_document()?;
    let session = workspace.session(id, cx)?;
    Some((id, document_qc_notes(session.document()).len()))
}

fn workspace_state(shell: Option<AnyWindowHandle>, cx: &mut App) -> WorkspaceState {
    let window = shell
        .zip(cx.try_global::<ProjectsHandle>())
        .map_or(WindowId(0), |(shell, projects)| {
            projects.0.read(cx).settings_window(shell.window_id())
        });
    let video = active_video_panel(cx);
    let video = video.as_ref().map(|video| video.read(cx));
    let typesetting = video.is_some_and(|video| video.is_typesetting_fullscreen());
    let watching = !typesetting && video.is_some_and(|video| video.is_fullscreen());
    let mut going = activities(shell, cx);
    if watching {
        going.insert(Activity::Watching);
    }
    WorkspaceState {
        mode: if typesetting {
            PRESET_TYPESETTING.to_owned()
        } else {
            base_preset(cx)
        },
        going,
        tab: tab(window, cx),
        project: cx
            .try_global::<SettingsHandle>()
            .map(|settings| ProjectChoice::from_hub(settings.0.read(cx).hub(), window))
            .unwrap_or_default(),
    }
}

fn tab(window: WindowId, cx: &App) -> TabState {
    let name = |path: &std::path::Path| {
        path.file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    let mut tab = TabState {
        project_name: window_project(window, cx)
            .map(|project| name(&project.root))
            .unwrap_or_default(),
        ..TabState::default()
    };
    let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.read(cx)) else {
        return tab;
    };
    let Some(id) = workspace.active_document() else {
        return tab;
    };
    tab.open = true;
    tab.id = id.0;
    tab.file_name = workspace.destination(id).map(name).unwrap_or_default();
    tab.title = workspace
        .session(id, cx)
        .and_then(|session| session.document().script_info(b"Title"))
        .map(|title| String::from_utf8_lossy(title).into_owned())
        .unwrap_or_default();
    tab
}

fn activities(shell: Option<AnyWindowHandle>, cx: &mut App) -> BTreeSet<Activity> {
    let mut going = BTreeSet::new();
    let dock = shell.and_then(|shell| hikari_dock::workspace_for_window(shell.window_id(), cx));
    let shown = |panel: &str| {
        dock.as_ref()
            .is_some_and(|dock| dock.read(cx).is_panel_shown(panel, cx))
    };
    let effects = cx
        .try_global::<NodeEffectsHandle>()
        .is_some_and(|effects| effects.0.read(cx).mode_on());
    if effects || shown(PANEL_TEMPLATE_EDITOR) {
        going.insert(Activity::Effects);
    }
    if shown(STYLE_MANAGER_PANEL_NAME) {
        going.insert(Activity::Styling);
    }
    if hikari_spelling_ui::spellchecker_is_checking(cx) {
        going.insert(Activity::Spelling);
    }
    if cx
        .try_global::<FontCollectorHandle>()
        .is_some_and(|fonts| fonts.0.read(cx).stage() == CollectorStage::Running)
    {
        going.insert(Activity::Exporting);
    }
    if cx
        .try_global::<PresenceAgent>()
        .is_some_and(|agent| agent.0.running())
    {
        going.insert(Activity::Agent);
    }
    let notes = dock.and_then(|dock| {
        let entry = dock.read(cx).catalog().get(PROBLEMS_PANEL_NAME)?;
        Some(entry.focus_handle(cx))
    });
    if let Some((shell, notes)) = shell.zip(notes)
        && shell
            .update(cx, |_, window, cx| notes.contains_focused(window, cx))
            .unwrap_or(false)
    {
        going.insert(Activity::Reviewing);
    }
    going
}

fn texts(cx: &App) -> PresenceTexts {
    let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.read(cx)) else {
        return PresenceTexts::default();
    };
    let tr = |id: &str| i18n.get(id).into_owned();
    PresenceTexts {
        idle: tr("discord-idle"),
        in_app: tr("discord-in-hikarisub"),
        home: tr("discord-home"),
        editing_subtitles: tr("discord-editing-subtitles"),
        get_app: tr("discord-get-hikarisub"),
        modes: BTreeMap::from([
            ("editing", tr("workspace-editing")),
            ("timing", tr("workspace-timing")),
            ("translation", tr("workspace-translation")),
            ("typesetting", tr("workspace-typesetting")),
            ("karaoke", tr("workspace-karaoke")),
            ("watching", tr("discord-watching")),
            ("effects", tr("discord-effects")),
            ("styling", tr("discord-styling")),
            ("spelling", tr("discord-spell-checking")),
            ("reviewing", tr("discord-reviewing")),
            ("exporting", tr("discord-exporting")),
            ("agent", tr("discord-with-the-ai-agent")),
        ]),
    }
}
