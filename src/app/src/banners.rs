use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use gpui::{
    AnyElement, App, BorrowAppContext as _, ClickEvent, Context, Global, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Subscription, WeakEntity, Window, div,
    px,
};
use hikari_document::DocumentId;
use hikari_i18n::FluentArgs;
use hikari_panel_home::{ContinueAction, ContinueShows, HomeContinue};
use hikari_settings::WindowId;
use hikari_shell::controls::ProgressBar;
use hikari_shell::{
    BarCommand, CommandRegistry, I18nHandle, InlineBarAction, InlineBarParts, InlineBarSeverity,
    InlineBarSpec, LocaleChanged, OnBarClose, PushButtonKind, WorkspaceHandle, active_theme,
    colour_to_rgba, inline_bar, inline_bar_order, inline_bars, register_inline_bar_source,
    shell_window_of,
};
use serde_json::Value;

const STARTUP_OFFER: &str = "app.startup_offer";
/// Only the first window offers the restore, as in qt-final.
const OFFERS_THE_RESTORE: WindowId = WindowId(0);
const LAST_SESSION: &str = "app.last_session";
const PROJECT_LAST_TABS: &str = "project.last_tabs";
const LOAD_LAST_SESSION: &str = "GLOBAL_LOAD_LAST_SESSION";
const REOPEN_PROJECT_TABS: &str = "project.reopen_tabs";
const BARS_CHANGED: &str = "app.inline_bars.changed";
const SYNC_CONFLICT_BAR_ORDER: u32 = inline_bar_order::UPDATE_READY + 5;
/// Bars other workers own, read as JSON:
/// `[{key?, severity, icon_role?, text, close_command?, actions: [{icon_role?, kind?, label, command, args?}]}]`
/// (or one object, or null).
const QUERY_BARS: [(u32, &str); 2] = [
    (inline_bar_order::UPDATE_READY, "app.update_bar"),
    (
        inline_bar_order::UNRESOLVED_RESTORES,
        "app.unresolved_restores",
    ),
];

/// What each window's bars and Home card show.
struct WindowBars {
    windows: HashMap<WindowId, Shown>,
    changes: Arc<AtomicU64>,
}

#[derive(Default)]
struct Shown {
    offer: Option<Value>,
    session_names: Vec<String>,
    project: Option<(String, Vec<String>)>,
    query_bars: HashMap<&'static str, Vec<InlineBarSpec>>,
    active_document: Option<DocumentId>,
    changes: u64,
}

fn is_query(id: &str) -> bool {
    [STARTUP_OFFER, LAST_SESSION, PROJECT_LAST_TABS].contains(&id)
        || QUERY_BARS.iter().any(|(_, query)| *query == id)
}

impl Global for WindowBars {}

pub fn install(cx: &mut App) {
    if cx.has_global::<WindowBars>() {
        return;
    }
    let changes = Arc::new(AtomicU64::new(1));
    let count = Arc::clone(&changes);
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        reg.add_observer(move |id, _, _| {
            if !is_query(id) {
                count.fetch_add(1, Ordering::Relaxed);
            }
        });
        reg.register_handler(BARS_CHANGED, |_, _, cx| {
            changed(cx);
            Ok(Value::Null)
        });
    });
    if let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.clone()) {
        cx.subscribe(&i18n, |_, _: &LocaleChanged, cx| changed(cx))
            .detach();
    }
    cx.set_global(WindowBars {
        windows: HashMap::new(),
        changes,
    });
    register_inline_bar_source(inline_bar_order::STARTUP_OFFER, startup_bar, cx);
    register_inline_bar_source(
        SYNC_CONFLICT_BAR_ORDER,
        hikari_accounts_ui::sync_conflict_banner_specs,
        cx,
    );
    for (order, query) in QUERY_BARS {
        register_inline_bar_source(
            order,
            move |window, cx| {
                shown(window, cx)
                    .and_then(|shown| shown.query_bars.get(query).cloned())
                    .unwrap_or_default()
            },
            cx,
        );
    }
}

fn shown(window: WindowId, cx: &App) -> Option<&Shown> {
    cx.try_global::<WindowBars>()?.windows.get(&window)
}

fn has_tabs(window: WindowId, cx: &App) -> bool {
    cx.try_global::<WorkspaceHandle>()
        .is_some_and(|ws| ws.0.read(cx).tabs_in(window).next().is_some())
}

/// Draws the bars and the Home card of every window again.
pub(crate) fn changed(cx: &mut App) {
    if let Some(bars) = cx.try_global::<WindowBars>() {
        bars.changes.fetch_add(1, Ordering::Relaxed);
    }
    cx.refresh_windows();
}

/// Asks for the startup offer again after any command ran, since restoring, dismissing or
/// opening documents can end it. On Home it also reads the last session and project tabs.
/// Returns `true` when `window`'s cached banner/continue state was refreshed.
pub fn refresh_startup_offer(window: &mut Window, cx: &mut App) -> bool {
    let (Some(shell), Some(bars)) = (
        shell_window_of(window.window_handle().window_id(), cx),
        cx.try_global::<WindowBars>(),
    ) else {
        return false;
    };
    let changes = bars.changes.load(Ordering::Relaxed);
    let active_document = cx
        .try_global::<WorkspaceHandle>()
        .and_then(|ws| ws.0.read(cx).active_document());
    let is_current =
        |shown: &Shown| shown.changes == changes && shown.active_document == active_document;
    if bars.windows.get(&shell).is_some_and(is_current) {
        return false;
    }
    let on_home = !has_tabs(shell, cx);
    let mut ask = |query: &str| {
        CommandRegistry::dispatch_global(query, &Value::Null, Some(&mut *window), cx)
            .unwrap_or_default()
    };
    let mut shown = Shown {
        active_document,
        changes,
        ..Shown::default()
    };
    for (_, query) in QUERY_BARS {
        let bars = query_bar_specs(query, &ask(query));
        shown.query_bars.insert(query, bars);
    }
    if shell == OFFERS_THE_RESTORE {
        shown.offer = Some(ask(STARTUP_OFFER)).filter(|offer| !offer.is_null());
    }
    if on_home {
        shown.session_names = strings(&ask(LAST_SESSION)["names"]);
        let project = ask(PROJECT_LAST_TABS);
        shown.project = Some((text(&project, "project"), strings(&project["names"])))
            .filter(|(name, tabs)| !name.is_empty() && !tabs.is_empty());
    }
    let windows = &mut cx.global_mut::<WindowBars>().windows;
    windows.insert(shell, shown);
    true
}

fn query_bar_specs(query: &str, value: &Value) -> Vec<InlineBarSpec> {
    let bars = match value {
        Value::Array(bars) => bars.as_slice(),
        Value::Object(_) => std::slice::from_ref(value),
        _ => &[],
    };
    bars.iter()
        .enumerate()
        .map(|(i, bar)| InlineBarSpec {
            key: bar["key"]
                .as_str()
                .map_or_else(|| format!("{query}-{i}"), str::to_owned),
            severity: match bar["severity"].as_str() {
                Some("warning") => InlineBarSeverity::Warning,
                Some("error") => InlineBarSeverity::Error,
                Some("plain") => InlineBarSeverity::Plain,
                _ => InlineBarSeverity::Info,
            },
            icon_role: bar["icon_role"].as_str().map(str::to_owned),
            text: text(bar, "text"),
            progress: None,
            actions: bar["actions"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|action| {
                    Some(InlineBarAction {
                        icon_role: action["icon_role"].as_str().map(str::to_owned),
                        label: text(action, "label"),
                        kind: match action["kind"].as_str() {
                            Some("flat") => PushButtonKind::Flat,
                            Some("primary") => PushButtonKind::Primary,
                            _ => PushButtonKind::Normal,
                        },
                        enabled: action["enabled"] != false,
                        command: bar_command(action)?,
                    })
                })
                .collect(),
            close: bar["close_command"]
                .as_str()
                .filter(|_| bar["closable"] != false)
                .map(BarCommand::new),
        })
        .collect()
}

fn bar_command(action: &Value) -> Option<BarCommand> {
    let id = action["command"].as_str()?;
    Some(match &action["args"] {
        Value::Null => BarCommand::new(id),
        args => BarCommand::with_args(id, args.clone()),
    })
}

fn strings(list: &Value) -> Vec<String> {
    list.as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|n| n.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

fn text(offer: &Value, key: &str) -> String {
    offer[key].as_str().unwrap_or_default().to_owned()
}

fn command(offer: &Value, key: &str) -> Option<BarCommand> {
    offer[key].as_str().map(BarCommand::new)
}

fn is_crash(offer: &Value) -> bool {
    offer["kind"] == "crash"
}

fn is_left_work(offer: &Value) -> bool {
    is_crash(offer) || offer["kind"] == "copies"
}

fn autosave_count(offer: &Value) -> u64 {
    offer["autosave_count"].as_u64().unwrap_or(0)
}

fn startup_bar(window: WindowId, cx: &App) -> Vec<InlineBarSpec> {
    let Some(offer) = shown(window, cx).and_then(|shown| shown.offer.as_ref()) else {
        return Vec::new();
    };
    if !has_tabs(window, cx) {
        return Vec::new();
    }
    let crash = is_crash(offer);
    let mut actions = Vec::new();
    if offer["restorable"] == true
        && let Some(restore) = command(offer, "restore_command")
    {
        actions.push(InlineBarAction {
            icon_role: Some("last-session".into()),
            label: text(offer, "restore_label"),
            kind: PushButtonKind::Normal,
            enabled: true,
            command: restore,
        });
    }
    if is_left_work(offer)
        && autosave_count(offer) > 0
        && let Some(autosaves) = command(offer, "autosaves_command")
    {
        actions.push(InlineBarAction {
            icon_role: Some("autosave".into()),
            label: text(offer, "autosaves_label"),
            kind: PushButtonKind::Normal,
            enabled: true,
            command: autosaves,
        });
    }
    vec![InlineBarSpec {
        key: "startup-bar".into(),
        severity: if crash {
            InlineBarSeverity::Warning
        } else {
            InlineBarSeverity::Info
        },
        icon_role: None,
        text: text(offer, "bar_text"),
        progress: None,
        actions,
        close: command(offer, "dismiss_command"),
    }]
}

fn names_text(names: &[String], cx: &App) -> String {
    let shown = names.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
    if names.len() <= 3 {
        return shown;
    }
    let mut args = FluentArgs::new();
    args.set("count", (names.len() - 3) as i64);
    let more = cx
        .global::<I18nHandle>()
        .0
        .read(cx)
        .format("home-and-more", &args);
    format!("{shown} {more}")
}

fn documents_text(names: &[String], cx: &App) -> String {
    let i18n = cx.global::<I18nHandle>().0.read(cx);
    let count = if names.len() == 1 {
        i18n.get("home-1-document").into_owned()
    } else {
        let mut args = FluentArgs::new();
        args.set("count", names.len() as i64);
        i18n.format("home-documents", &args)
    };
    format!("{count} · {}", names_text(names, cx))
}

/// qt-final's `HomeContinueCard` for a crash or "ask" startup offer.
pub fn home_continue(window: &Window, cx: &App) -> Option<HomeContinue> {
    let shell = shell_window_of(window.window_handle().window_id(), cx)?;
    let shown = shown(shell, cx)?;
    let Some(offer) = &shown.offer else {
        return resume_continue(shown, cx);
    };
    let tr = |id: &str| cx.global::<I18nHandle>().0.read(cx).get(id).into_owned();
    let crash = is_crash(offer);
    let is_left_work = is_left_work(offer);
    let mut actions = Vec::new();
    if is_left_work {
        if let Some(dismiss) = command(offer, "dismiss_command") {
            actions.push(ContinueAction::Button(InlineBarAction {
                icon_role: None,
                label: tr("home-dismiss"),
                kind: PushButtonKind::Flat,
                enabled: true,
                command: dismiss,
            }));
        }
        if autosave_count(offer) > 0
            && let Some(autosaves) = command(offer, "autosaves_command")
        {
            actions.push(ContinueAction::Button(InlineBarAction {
                icon_role: Some("autosave".into()),
                label: tr("home-autosaves"),
                kind: PushButtonKind::Flat,
                enabled: true,
                command: autosaves,
            }));
        }
    } else if let Some(always) = command(offer, "always_command") {
        actions.push(ContinueAction::Always {
            label: tr("home-restore-it-at-every-start"),
            command: always,
        });
    }
    if offer["restorable"] == true
        && let Some(restore) = command(offer, "restore_command")
    {
        actions.push(ContinueAction::Button(InlineBarAction {
            icon_role: None,
            label: tr(if is_left_work {
                "home-restore-session"
            } else {
                "home-restore"
            }),
            kind: PushButtonKind::Primary,
            enabled: true,
            command: restore,
        }));
    }
    let names = strings(&offer["names"]);
    Some(HomeContinue {
        shows: if crash {
            ContinueShows::Crash
        } else if is_left_work {
            ContinueShows::Copies
        } else {
            ContinueShows::Ask
        },
        title: text(offer, "title"),
        line: if is_left_work {
            text(offer, "detail")
        } else {
            documents_text(&names, cx)
        },
        actions,
    })
}

/// qt-final's `HomeContinueCard` without an offer: the project's last tabs, else the last session.
fn resume_continue(state: &Shown, cx: &App) -> Option<HomeContinue> {
    let i18n = cx.global::<I18nHandle>().0.read(cx);
    let restore_session = |label: &str, kind| {
        ContinueAction::Button(InlineBarAction {
            icon_role: None,
            label: i18n.get(label).into_owned(),
            kind,
            enabled: true,
            command: BarCommand::new(LOAD_LAST_SESSION),
        })
    };
    if let Some((project, tabs)) = &state.project {
        let mut line = FluentArgs::new();
        line.set("arg1", names_text(tabs, cx));
        let mut reopen = FluentArgs::new();
        reopen.set("arg1", tabs.len() as i64);
        let mut actions = Vec::new();
        if !state.session_names.is_empty() {
            actions.push(restore_session("home-last-session", PushButtonKind::Flat));
        }
        actions.push(ContinueAction::Button(InlineBarAction {
            icon_role: None,
            label: i18n.format("home-reopen-last-tabs", &reopen),
            kind: PushButtonKind::Primary,
            enabled: true,
            command: BarCommand::new(REOPEN_PROJECT_TABS),
        }));
        return Some(HomeContinue {
            shows: ContinueShows::Project,
            title: project.clone(),
            line: i18n.format("home-last-tabs", &line),
            actions,
        });
    }
    if state.session_names.is_empty() {
        return None;
    }
    Some(HomeContinue {
        shows: ContinueShows::Session,
        title: i18n.get("home-continue-where-you-left-off").into_owned(),
        line: documents_text(&state.session_names, cx),
        actions: vec![restore_session("home-restore", PushButtonKind::Primary)],
    })
}

/// qt-final's `Main.qml` header: every registered inline bar, stacked under the title row.
pub struct BannerStrip {
    _language: Option<Subscription>,
}

impl BannerStrip {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let i18n = cx.try_global::<I18nHandle>().map(|h| h.0.clone());
        Self {
            _language: i18n
                .map(|i18n| cx.subscribe(&i18n, |_, _, _: &LocaleChanged, cx| cx.notify())),
        }
    }
}

impl Render for BannerStrip {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let strip = cx.entity().downgrade();
        let shell = shell_window_of(window.window_handle().window_id(), cx);
        let bars: Vec<AnyElement> = shell
            .map_or_else(Vec::new, |shell| inline_bars(shell, cx))
            .into_iter()
            .map(|spec| render_bar(spec, &strip, window, cx))
            .collect();
        div().flex().flex_col().flex_none().w_full().children(bars)
    }
}

fn run(command: &BarCommand, strip: &WeakEntity<BannerStrip>, window: &mut Window, cx: &mut App) {
    if let Err(err) = CommandRegistry::dispatch_global(&command.id, &command.args, Some(window), cx)
    {
        eprintln!("{}: {err}", command.id);
    }
    refresh_startup_offer(window, cx);
    let _ = strip.update(cx, |_, cx| cx.notify());
}

fn render_bar(
    spec: InlineBarSpec,
    strip: &WeakEntity<BannerStrip>,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let progress = spec.progress.iter().flat_map(|progress| {
        let bar = ProgressBar::new("inline-bar-progress", Some(progress.fraction));
        let muted = colour_to_rgba(active_theme(cx).roles.muted());
        [
            div().w(px(180.0)).child(bar).into_any_element(),
            div()
                .text_color(muted)
                .child(progress.note.clone())
                .into_any_element(),
        ]
    });
    let buttons = spec.actions.iter().enumerate().map(|(i, action)| {
        let id = SharedString::from(format!("{}-action-{i}", spec.key));
        let command = action.command.clone();
        let strip = strip.clone();
        action
            .button(id)
            .on_click(move |_, window, cx| run(&command, &strip, window, cx))
            .into_any_element()
    });
    let actions = progress.chain(buttons).collect();
    let on_close = spec.close.map(|command| {
        let strip = strip.clone();
        Box::new(move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
            run(&command, &strip, window, cx)
        }) as OnBarClose
    });
    inline_bar(
        SharedString::from(spec.key),
        InlineBarParts {
            severity: spec.severity,
            icon_role: spec.icon_role.as_deref(),
            text: spec.text.into(),
            actions,
            on_close,
        },
        window,
        cx,
    )
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::windows::tests::shell_window;
    use gpui::{AppContext as _, TestAppContext};
    use hikari_shell::{WorkspaceEntity, install_shell_globals};
    use serde_json::json;

    #[gpui::test]
    fn a_second_window_adds_no_bar_and_only_the_first_offers_the_restore(cx: &mut TestAppContext) {
        cx.update(|cx| {
            install_shell_globals(cx);
            let ws = cx.new(|_| WorkspaceEntity::new());
            ws.update(cx, |ws, cx| ws.create_new(cx));
            cx.set_global(WorkspaceHandle(ws));
            cx.update_global::<CommandRegistry, _>(|reg, _| {
                reg.register_handler(STARTUP_OFFER, |_, _, _| Ok(json!({ "kind": "crash" })));
            });
        });
        let windows = [shell_window(cx), shell_window(cx)];
        let bars = windows.map(|window| {
            let bars = window.update(cx, |_, window, cx| {
                install(cx);
                assert!(refresh_startup_offer(window, cx));
                assert!(!refresh_startup_offer(window, cx));
                let shell = shell_window_of(window.window_handle().window_id(), cx);
                inline_bars(shell.expect("a shell window"), cx)
            });
            bars.expect("open").len()
        });
        assert_eq!(bars, [1, 0]);
        cx.update(|cx| {
            cx.update_global::<CommandRegistry, _>(|reg, _| {
                reg.register_handler("test.bump", |_, _, _| Ok(Value::Null));
            });
            CommandRegistry::dispatch_global("test.bump", &Value::Null, None, cx).expect("runs");
        });
        assert!(
            windows[0]
                .update(cx, |_, window, cx| refresh_startup_offer(window, cx))
                .expect("open")
        );
        assert!(
            !windows[0]
                .update(cx, |_, window, cx| refresh_startup_offer(window, cx))
                .expect("open")
        );
    }
}
