use gpui::{
    AnyView, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, Global,
    InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent, ParentElement as _, Render,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, px,
    size, svg,
};
use hikari_dock::{
    BasePanel, DockPanelEntry, DockPlacement, Panel, PanelEvent, PanelInfo, PanelState,
};
use hikari_i18n::{FluentArgs, FluentValue};
use hikari_settings::{SettingValue, WindowId};
use hikari_shell::{
    CommandAvailability, CommandRegistry, DocumentSessionEntity, I18nEntity, LocaleChanged,
    PanelDescriptor, PanelRegistration, SettingsHandle, WorkspaceHandle, active_theme,
    colour_to_rgba, document_settings_window, empty_state_icon_asset_path,
};
use hikari_subtitle::SubtitleFormat;
use hikari_theme::ThemeMetrics;
use hikari_tools::translation_mode::{turn_off_translation_mode, turn_on_translation_mode_step};
use serde_json::{Value, json};

use crate::timing_assistant::TooltipText;

pub const ORIGINAL_PANEL_NAME: &str = "Original";
pub const TRANSLATION_MODE_COMMAND_ID: &str = "GLOBAL_TRANSLATION_MODE";
const MOVE_TAGS_SETTING: &str = "translation.autoMoveTagsFromOriginal";

fn active_session(cx: &App) -> Option<Entity<DocumentSessionEntity>> {
    cx.try_global::<WorkspaceHandle>()?
        .0
        .read(cx)
        .active_session_entity()
}

pub fn translation_mode_on(cx: &App) -> bool {
    active_session(cx).is_some_and(|s| s.read(cx).document().script_info(b"TLMode") == Some(b"Yes"))
}

/// Translation mode needs a saved ASS file, as in Qt's `translatorModeAvailable`.
pub fn translation_mode_available(cx: &App) -> bool {
    let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.read(cx)) else {
        return false;
    };
    let Some(id) = ws.active_document() else {
        return false;
    };
    let Some(session) = ws.session_entity(id) else {
        return false;
    };
    session.read(cx).document().parts().format == SubtitleFormat::Ass
        && ws
            .destination(id)
            .is_some_and(|p| !p.as_os_str().is_empty())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TranslationModeChange {
    TurnedOn,
    TurnedOff,
    Pasted,
}

/// Tells the app that the user switched the active document's Translation mode; an undo doesn't.
pub struct TranslationModeHook(pub fn(TranslationModeChange, &mut App));

impl Global for TranslationModeHook {}

pub(crate) fn translation_mode_changed(change: TranslationModeChange, cx: &mut App) {
    if let Some(hook) = cx.try_global::<TranslationModeHook>().map(|h| h.0) {
        hook(change, cx);
    }
}

pub fn turn_on_translation_mode(cx: &mut App) -> bool {
    if !translation_mode_available(cx) {
        return false;
    }
    let Some(session) = active_session(cx) else {
        return false;
    };
    let done = session.update(cx, |doc, cx| {
        doc.update_session(cx, |s| turn_on_translation_mode_step(s).is_ok())
    });
    if done {
        translation_mode_changed(TranslationModeChange::TurnedOn, cx);
    }
    done
}

pub fn turn_off_translation_mode_now(cx: &mut App) -> bool {
    let Some(session) = active_session(cx) else {
        return false;
    };
    let done = session.update(cx, |doc, cx| {
        doc.update_session(cx, |s| turn_off_translation_mode(s).is_ok())
    });
    if done {
        translation_mode_changed(TranslationModeChange::TurnedOff, cx);
    }
    done
}

/// Availability and checked state for `GLOBAL_TRANSLATION_MODE`; the app adds the handler,
/// which needs the dialog host for the turn-off confirmation.
pub fn register_translation_mode_state(reg: &mut CommandRegistry) {
    reg.set_availability(TRANSLATION_MODE_COMMAND_ID, |cx| {
        if active_session(cx).is_some()
            && (translation_mode_on(cx) || translation_mode_available(cx))
        {
            CommandAvailability::Enabled
        } else {
            CommandAvailability::Disabled(None)
        }
    });
    reg.set_checked(TRANSLATION_MODE_COMMAND_ID, translation_mode_on);
}

fn move_tags_on(cx: &App) -> bool {
    let window = cx
        .try_global::<WorkspaceHandle>()
        .and_then(|ws| ws.0.read(cx).active_document())
        .map_or(WindowId(0), |id| document_settings_window(id, cx));
    cx.try_global::<SettingsHandle>()
        .is_some_and(|h| h.0.read(cx).boolean(MOVE_TAGS_SETTING, window))
}

fn set_move_tags(on: bool, cx: &mut App) {
    if let Some(store) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
        store.update(cx, |s, cx| {
            let _ = s.set(MOVE_TAGS_SETTING, SettingValue::Bool(on), cx);
        });
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OriginalTool {
    PasteAll,
    PasteSelection,
    CommentOut,
    Unconfirmed,
    MovingTags,
}

impl OriginalTool {
    const ALL: [OriginalTool; 5] = [
        Self::PasteAll,
        Self::PasteSelection,
        Self::CommentOut,
        Self::Unconfirmed,
        Self::MovingTags,
    ];

    fn command(self) -> Option<&'static str> {
        match self {
            Self::PasteAll => Some("EDITBOX_PASTE_ALL_TO_TRANSLATION"),
            Self::PasteSelection => Some("EDITBOX_PASTE_SELECTION_TO_TRANSLATION"),
            Self::CommentOut => Some("EDITBOX_HIDE_ORIGINAL"),
            Self::Unconfirmed => Some("EDITBOX_SET_DOUBTFUL"),
            Self::MovingTags => None,
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Self::PasteAll => "paste-translation",
            Self::PasteSelection => "paste-selection-translation",
            Self::CommentOut => "comment-original",
            Self::Unconfirmed => "unconfirmed",
            Self::MovingTags => "moving-tags",
        }
    }

    fn tip_ftl(self) -> &'static str {
        match self {
            Self::PasteAll => "editor-paste-all",
            Self::PasteSelection => "editor-paste-the-selected-text",
            Self::CommentOut => "editor-comment-out-original",
            Self::Unconfirmed => "translation-unconfirmed-marks-the-selected-lines",
            Self::MovingTags => "translation-tags-from-original-the-translation",
        }
    }

    fn id(self) -> &'static str {
        match self {
            Self::PasteAll => "original-paste-all",
            Self::PasteSelection => "original-paste-selection",
            Self::CommentOut => "original-comment-out",
            Self::Unconfirmed => "original-not-confirmed",
            Self::MovingTags => "original-moving-tags",
        }
    }
}

/// The active line's Original text above the Line editor in Translation mode; hosts the editor's own
/// original field once one is given with [`OriginalTextPanelView::set_original_input`].
pub struct OriginalTextPanelView {
    focus_handle: FocusHandle,
    i18n: Entity<I18nEntity>,
    original_input: Option<AnyView>,
    session_sub: Option<(gpui::EntityId, Subscription)>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<PanelEvent> for OriginalTextPanelView {}

impl Focusable for OriginalTextPanelView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl OriginalTextPanelView {
    pub fn new(i18n: Entity<I18nEntity>, cx: &mut Context<Self>) -> Self {
        let mut subs = vec![cx.subscribe(&i18n, |_, _, _: &LocaleChanged, cx| cx.notify())];
        if let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
            subs.push(cx.observe(&ws, |this, _, cx| this.watch_session(cx)));
        }
        if let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
            subs.push(cx.observe(&settings, |_, _, cx| cx.notify()));
        }
        let mut view = Self {
            focus_handle: cx.focus_handle(),
            i18n,
            original_input: None,
            session_sub: None,
            _subs: subs,
        };
        view.watch_session(cx);
        view
    }

    fn watch_session(&mut self, cx: &mut Context<Self>) {
        let session = active_session(cx);
        let watched = self.session_sub.as_ref().map(|(id, _)| *id);
        if session.as_ref().map(Entity::entity_id) != watched {
            self.session_sub = session.map(|entity| {
                (
                    entity.entity_id(),
                    cx.observe(&entity, |_, _, cx| cx.notify()),
                )
            });
        }
        cx.notify();
    }

    pub fn set_original_input(&mut self, input: Option<AnyView>, cx: &mut Context<Self>) {
        self.original_input = input;
        cx.notify();
    }

    /// The active line's Original text and its Unconfirmed mark.
    pub fn active_original(&self, cx: &App) -> Option<(String, bool)> {
        let session = active_session(cx)?;
        let session = session.read(cx);
        let active = session.selection().active?;
        let line = session.document().line(active)?;
        Some((
            String::from_utf8_lossy(&line.text).into_owned(),
            line.unconfirmed,
        ))
    }

    fn run_tool(&mut self, tool: OriginalTool, window: &mut Window, cx: &mut Context<Self>) {
        match tool.command() {
            Some(id) => {
                let _ = CommandRegistry::dispatch_global(id, &Value::Null, Some(window), cx);
            }
            None => set_move_tags(!move_tags_on(cx), cx),
        }
        cx.notify();
    }

    fn title_text(&self, cx: &App) -> String {
        let i18n = self.i18n.read(cx).runtime();
        let file = cx.try_global::<WorkspaceHandle>().and_then(|ws| {
            let ws = ws.0.read(cx);
            let id = ws.active_document()?;
            ws.tab_label(id, cx).or_else(|| {
                ws.destination(id)
                    .and_then(|p| p.file_name())
                    .map(|n| n.to_string_lossy().into_owned())
            })
        });
        match file.filter(|f| !f.is_empty()) {
            Some(file) => {
                let mut args = FluentArgs::new();
                args.set("arg1", FluentValue::from(file));
                i18n.format("translation-original-text-dc043f59", &args)
            }
            None => i18n.get("translation-original-text-5067599a").into_owned(),
        }
    }
}

impl BasePanel for OriginalTextPanelView {
    fn panel_name(&self) -> &'static str {
        ORIGINAL_PANEL_NAME
    }

    fn dump(&self, _: &App) -> PanelState {
        let mut state = PanelState::new(ORIGINAL_PANEL_NAME);
        state.info = PanelInfo::panel(json!({}));
        state
    }
}

impl Panel for OriginalTextPanelView {
    fn title(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        SharedString::from(self.title_text(cx))
    }
}

impl Render for OriginalTextPanelView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = active_theme(cx).roles;
        let original = self.active_original(cx);
        let editable = original.is_some();
        let unconfirmed = original.as_ref().is_some_and(|(_, u)| *u);
        let moving = move_tags_on(cx);
        let mut tools = div()
            .id("original-text-buttons")
            .flex()
            .flex_row()
            .justify_end()
            .gap(px(4.0))
            .pr(px(4.0));
        for tool in OriginalTool::ALL {
            let checked = match tool {
                OriginalTool::Unconfirmed => unconfirmed,
                OriginalTool::MovingTags => moving,
                _ => false,
            };
            let enabled = editable || tool == OriginalTool::MovingTags;
            let tip = SharedString::from(self.i18n.read(cx).get(tool.tip_ftl()).into_owned());
            let icon_colour = if enabled {
                roles.accent()
            } else {
                roles.disabled()
            };
            let mut button = div()
                .id(tool.id())
                .size(px(ThemeMetrics::CONTROL_HEIGHT))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(ThemeMetrics::RADIUS))
                .when_checked(checked, colour_to_rgba(roles.pressed()))
                .tooltip(move |_, cx| cx.new(|_| TooltipText(tip.clone())).into());
            if tool == OriginalTool::Unconfirmed {
                button = button.ml(px(4.0));
            }
            if enabled {
                button = button
                    .cursor_pointer()
                    .hover(move |s| s.bg(colour_to_rgba(roles.hover())))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                            this.run_tool(tool, window, cx);
                            cx.stop_propagation();
                        }),
                    );
            }
            if let Some(path) = empty_state_icon_asset_path(tool.icon()) {
                button = button.child(
                    svg()
                        .path(path)
                        .size(px(16.0))
                        .text_color(colour_to_rgba(icon_colour)),
                );
            }
            tools = tools.child(button);
        }
        div()
            .id("original-panel")
            .track_focus(&self.focus_handle)
            .flex()
            .flex_col()
            .size_full()
            .gap(px(4.0))
            .p(px(4.0))
            .bg(colour_to_rgba(roles.panel()))
            .text_color(colour_to_rgba(roles.text()))
            .child(tools)
            .child(
                div()
                    .id("original-slot")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p(px(6.0))
                    .bg(colour_to_rgba(roles.background()))
                    .border_1()
                    .border_color(colour_to_rgba(roles.line()))
                    .rounded(px(ThemeMetrics::RADIUS))
                    .child(match self.original_input.clone() {
                        Some(input) => input.into_any_element(),
                        None => original
                            .map(|(t, _)| t)
                            .unwrap_or_default()
                            .into_any_element(),
                    }),
            )
    }
}

trait CheckedBg {
    fn when_checked(self, checked: bool, bg: gpui::Rgba) -> Self;
}

impl<E: gpui::Styled> CheckedBg for E {
    fn when_checked(self, checked: bool, bg: gpui::Rgba) -> Self {
        if checked { self.bg(bg) } else { self }
    }
}

pub struct OriginalTextPanelRegistration;

impl PanelRegistration for OriginalTextPanelRegistration {
    fn descriptor(&self) -> PanelDescriptor {
        PanelDescriptor {
            icon: Some("comment-original".into()),
            preferred_placement: DockPlacement::Bottom,
            minimum_body_hint: size(px(160.0), px(60.0)),
            allowed_in_sidebar: true,
            show_in_view_menu: false,
            ..PanelDescriptor::new(ORIGINAL_PANEL_NAME, "translation-original-text-5067599a")
        }
    }

    fn build_entry(
        &self,
        i18n: &Entity<I18nEntity>,
        _window: &mut Window,
        cx: &mut App,
    ) -> DockPanelEntry {
        let meta = self.descriptor().to_dock_meta(i18n.read(cx).runtime());
        let entity = cx.new(|cx| OriginalTextPanelView::new(i18n.clone(), cx));
        DockPanelEntry::new(meta, entity)
    }
}
