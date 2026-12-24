use gpui::{App, AppContext, Context, Entity, EventEmitter, Global};
use hikari_document::DocumentId;
use hikari_hss::{HssId, format_hss_number};
use hikari_hss_session::{GeneratedView, HssBinding, QuickerChange, QuickerWay, SlowSource};
use hikari_i18n::{FluentArgs, I18n};
use hikari_subtitle::LineId;
use serde_json::json;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use crate::{I18nHandle, LiteralMenuItem, MenuItem, WorkspaceHandle};

/// Shows a quicker way for a slow source in the picture, before anything is changed. Arguments:
/// `line`, the source's id in the Document, and `way`, its place in [`SlowSource::ways`].
pub const TRY_QUICKER_LINES: &str = "hss.slow_lines.try";
/// Takes the warning off a source for good. Argument: `line`.
pub const IGNORE_SLOW_LINES: &str = "hss.slow_lines.ignore";

pub type SlowSources = BTreeMap<HssId, SlowSource>;

/// Other sources of `document` are slow to play, or there are other ways to make one quicker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SlowLinesChanged {
    pub document: DocumentId,
}

/// The picture of `document` starts or ends to show a change that isn't made yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TriedLinesChanged {
    pub document: DocumentId,
}

#[derive(Default)]
pub struct SlowLinesStore {
    slow: HashMap<DocumentId, Arc<SlowSources>>,
    tried: HashMap<DocumentId, GeneratedView>,
}

struct SlowLinesGlobal(Entity<SlowLinesStore>);

impl Global for SlowLinesGlobal {}

impl EventEmitter<SlowLinesChanged> for SlowLinesStore {}

impl EventEmitter<TriedLinesChanged> for SlowLinesStore {}

impl SlowLinesStore {
    pub fn global(cx: &mut App) -> Entity<Self> {
        if let Some(store) = cx.try_global::<SlowLinesGlobal>() {
            return store.0.clone();
        }
        let store = cx.new(|_| Self::default());
        cx.set_global(SlowLinesGlobal(store.clone()));
        store
    }

    pub fn set(&mut self, document: DocumentId, slow: SlowSources, cx: &mut Context<Self>) {
        let before = self.slow.get(&document);
        if before.map_or(slow.is_empty(), |before| **before == slow) {
            return;
        }
        if slow.is_empty() {
            self.slow.remove(&document);
        } else {
            self.slow.insert(document, Arc::new(slow));
        }
        cx.emit(SlowLinesChanged { document });
        cx.notify();
    }

    /// Shows `view` in the picture instead of the document's generated Lines, until `None`.
    pub fn try_lines(
        &mut self,
        document: DocumentId,
        view: Option<GeneratedView>,
        cx: &mut Context<Self>,
    ) {
        let is_shown = view.is_some();
        let before = match view {
            Some(view) => self.tried.insert(document, view),
            None => self.tried.remove(&document),
        };
        if is_shown || before.is_some() {
            cx.emit(TriedLinesChanged { document });
            cx.notify();
        }
    }
}

/// The sources that alone make the video miss frames, as measured, without those the user told to
/// leave out. They stay while Lines are being made again. Cheap to clone and keep.
pub fn slow_sources(document: DocumentId, cx: &App) -> Arc<SlowSources> {
    let store = cx.try_global::<SlowLinesGlobal>();
    let slow = store.and_then(|store| store.0.read(cx).slow.get(&document));
    slow.cloned().unwrap_or_default()
}

/// The generated Lines of a change that is only shown in the picture so far.
pub fn tried_lines(document: DocumentId, cx: &App) -> Option<GeneratedView> {
    let store = cx.try_global::<SlowLinesGlobal>()?;
    store.0.read(cx).tried.get(&document).cloned()
}

/// What the source `line` is slow with, if it is. Ways that were tried before the last edit aren't
/// in it: they are being tried again.
pub fn slow_line(document: DocumentId, line: LineId, cx: &App) -> Option<SlowSource> {
    let slow = slow_sources(document, cx);
    if slow.is_empty() {
        return None;
    }
    let workspace = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
    let session = workspace.session(document, cx)?;
    let binding = HssBinding::of(session.document())?;
    let mut slow = slow.get(&binding.hss_id(line)?)?.clone();
    let tried = slow.ways.len();
    slow.ways.retain(|way| way.made_from == session.revision());
    slow.is_trying |= slow.ways.len() < tried;
    Some(slow)
}

/// "Slow to play: 2,400 lines"
pub fn slow_line_label(slow: &SlowSource, cx: &App) -> String {
    with_i18n(cx, |i18n| {
        let mut args = FluentArgs::new();
        args.set("count", slow.lines);
        i18n.format("hss-slow-to-play", &args)
    })
}

/// The change in the user's words: "Strips 10 wide instead of 5".
pub fn quicker_change_text(change: &QuickerChange, cx: &App) -> String {
    let mut args = FluentArgs::new();
    let id = match change {
        QuickerChange::StripWidth { from, to } | QuickerChange::MaskSpacing { from, to } => {
            args.set("from", format_hss_number(*from));
            args.set("to", format_hss_number(*to));
            match change {
                QuickerChange::StripWidth { .. } => "hss-quicker-strips",
                _ => "hss-quicker-spacing",
            }
        }
        QuickerChange::Glows { from, to } => {
            args.set("from", *from);
            args.set("to", *to);
            "hss-quicker-glows"
        }
        QuickerChange::ShadowSteps { from, to } => {
            args.set("to", *to);
            match from {
                Some(from) => {
                    args.set("from", *from);
                    "hss-quicker-shadow"
                }
                None => "hss-quicker-shadow-steps",
            }
        }
        QuickerChange::Loops { name, from, to } => {
            args.set("from", *from);
            args.set("to", *to);
            match name {
                Some(name) => {
                    args.set("name", name.clone());
                    "hss-quicker-named-loop"
                }
                None => "hss-quicker-loop",
            }
        }
        QuickerChange::Copies { node, from, to } => {
            args.set("node", node.clone());
            args.set("from", *from);
            args.set("to", *to);
            "hss-quicker-copies"
        }
    };
    with_i18n(cx, |i18n| i18n.format(id, &args))
}

fn way_text(slow: &SlowSource, way: &QuickerWay, cx: &App) -> String {
    let mut args = FluentArgs::new();
    args.set("change", quicker_change_text(&way.change, cx));
    args.set("ms", (slow.frame_ms - way.frame_ms).round().max(1.0));
    with_i18n(cx, |i18n| i18n.format("hss-quicker-way", &args))
}

/// The rows for a slow source, or none: each change with the time it saves, and a way to be rid
/// of the warning. For the Grid's menu.
pub fn slow_line_menu(document: DocumentId, line: LineId, cx: &App) -> Vec<MenuItem> {
    let Some(slow) = slow_line(document, line, cx) else {
        return Vec::new();
    };
    let menu = MenuItem::submenu("hss-slow-lines", "hss-slow-menu", choices(&slow, line, cx));
    vec![
        menu.submenu_detail(slow_line_detail(&slow, cx)),
        MenuItem::Separator,
    ]
}

/// The rows of that submenu as a menu of their own, below the measured time.
pub fn slow_line_choices(document: DocumentId, line: LineId, cx: &App) -> Vec<MenuItem> {
    let Some(slow) = slow_line(document, line, cx) else {
        return Vec::new();
    };
    let time = LiteralMenuItem::new(TRY_QUICKER_LINES, slow_line_detail(&slow, cx));
    let mut rows = vec![time.enabled(false).into(), MenuItem::Separator];
    rows.extend(choices(&slow, line, cx));
    rows
}

fn choices(slow: &SlowSource, line: LineId, cx: &App) -> Vec<MenuItem> {
    let text = |id: &str| with_i18n(cx, |i18n| i18n.get(id).into_owned());
    let mut rows: Vec<MenuItem> = Vec::new();
    for (at, way) in slow.ways.iter().enumerate() {
        let row = LiteralMenuItem::new(TRY_QUICKER_LINES, way_text(slow, way, cx));
        let args = json!({ "line": line.0, "way": at });
        rows.push(row.args(args).enabled(true).into());
    }
    let note = match (slow.is_trying, slow.ways.is_empty()) {
        (true, _) => Some("hss-slow-looking"),
        (false, true) => Some("hss-slow-nothing-quicker"),
        (false, false) => None,
    };
    rows.extend(note.map(|id| {
        let row = LiteralMenuItem::new(TRY_QUICKER_LINES, text(id));
        row.enabled(false).into()
    }));
    let ignore = LiteralMenuItem::new(IGNORE_SLOW_LINES, text("hss-slow-ignore"));
    rows.push(MenuItem::Separator);
    rows.push(ignore.args(json!({ "line": line.0 })).enabled(true).into());
    rows
}

fn slow_line_detail(slow: &SlowSource, cx: &App) -> String {
    let mut args = FluentArgs::new();
    args.set("ms", slow.frame_ms.round());
    args.set("budget", slow.budget_ms.round());
    with_i18n(cx, |i18n| i18n.format("hss-slow-detail", &args))
}

fn with_i18n<R>(cx: &App, read: impl FnOnce(&I18n) -> R) -> R {
    match cx.try_global::<I18nHandle>() {
        Some(i18n) => read(i18n.0.read(cx).runtime()),
        None => read(&I18n::bundled()),
    }
}
