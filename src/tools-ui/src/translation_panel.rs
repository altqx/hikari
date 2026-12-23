use gpui::{
    AnyView, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, Global,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, px, size,
};
use hikari_dock::{
    BasePanel, DockPanelEntry, DockPlacement, DockToolbarRoom, Panel, PanelEvent, PanelInfo,
    PanelState,
};
use hikari_document::DocumentId;
use hikari_i18n::{FluentArgs, FluentValue};
use hikari_settings::{SettingValue, WindowId};
use hikari_shell::{
    CommandAvailability, CommandRegistry, DocumentSessionEntity, I18nEntity, InlineAiHandle,
    KeymapChanged, KeymapHandle, LocaleChanged, PanelDescriptor, PanelRegistration, SettingsHandle,
    WorkspaceHandle, active_theme, colour_to_rgba, document_settings_window,
};
use hikari_subtitle::SubtitleFormat;
use hikari_theme::ThemeMetrics;
use hikari_tools::translation_mode::{turn_off_translation_mode, turn_on_translation_mode_step};
use serde_json::json;

use crate::original_text_tools::OriginalTextTools;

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
    let active = cx
        .try_global::<WorkspaceHandle>()
        .and_then(|ws| ws.0.read(cx).active_document());
    active.is_some_and(|document| translation_mode_available_for(document, cx))
}

/// [`translation_mode_available`] for `id` instead of the active document.
pub fn translation_mode_available_for(id: DocumentId, cx: &App) -> bool {
    let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.read(cx)) else {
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
    active_session(cx).is_some_and(|session| turn_off(&session, cx))
}

pub fn turn_off_translation_mode_of(document: DocumentId, cx: &mut App) -> bool {
    let session = cx
        .try_global::<WorkspaceHandle>()
        .and_then(|ws| ws.0.read(cx).session_entity(document));
    session.is_some_and(|session| turn_off(&session, cx))
}

fn turn_off(session: &Entity<DocumentSessionEntity>, cx: &mut App) -> bool {
    let done = session.update(cx, |doc, cx| {
        doc.commit_pending_edits(cx);
        doc.update_session(cx, |s| turn_off_translation_mode(s).is_ok())
    });
    if done && active_session(cx).as_ref() == Some(session) {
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

pub(crate) fn move_tags_on(cx: &App) -> bool {
    let window = cx
        .try_global::<WorkspaceHandle>()
        .and_then(|ws| ws.0.read(cx).active_document())
        .map_or(WindowId(0), |id| document_settings_window(id, cx));
    cx.try_global::<SettingsHandle>()
        .is_some_and(|h| h.0.read(cx).boolean(MOVE_TAGS_SETTING, window))
}

pub(crate) fn set_move_tags(on: bool, cx: &mut App) {
    if let Some(store) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
        store.update(cx, |s, cx| {
            let _ = s.set(MOVE_TAGS_SETTING, SettingValue::Bool(on), cx);
        });
    }
}

/// The active line's Original text and its Unconfirmed mark.
pub(crate) fn active_original(cx: &App) -> Option<(String, bool)> {
    let session = active_session(cx)?;
    let session = session.read(cx);
    let active = session.selection().active?;
    let line = session.document().line(active)?;
    Some((
        String::from_utf8_lossy(&line.text).into_owned(),
        line.unconfirmed,
    ))
}

/// The active line's Original text above the Line editor in Translation mode; hosts the editor's own
/// original field once one is given with [`OriginalTextPanelView::set_original_input`].
pub struct OriginalTextPanelView {
    focus_handle: FocusHandle,
    i18n: Entity<I18nEntity>,
    original_input: Option<AnyView>,
    tools: OriginalTextTools,
    ai_run: Option<AnyView>,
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
        if let Some(keymap) = cx.try_global::<KeymapHandle>().map(|h| h.0.clone()) {
            subs.push(cx.subscribe(&keymap, |_, _, _: &KeymapChanged, cx| cx.notify()));
        }
        let mut view = Self {
            focus_handle: cx.focus_handle(),
            i18n,
            original_input: None,
            tools: OriginalTextTools::default(),
            ai_run: None,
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

    pub fn original_input(&self) -> Option<&AnyView> {
        self.original_input.as_ref()
    }

    pub fn set_original_input(&mut self, input: Option<AnyView>, cx: &mut Context<Self>) {
        let id = |input: &Option<AnyView>| input.as_ref().map(AnyView::entity_id);
        if id(&self.original_input) != id(&input) {
            self.original_input = input;
            cx.notify();
        }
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

    fn title_suffix(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let room = cx.try_global::<DockToolbarRoom>().map(|room| room.0);
        Some(self.tools.element(&self.i18n, room, cx))
    }
}

impl Render for OriginalTextPanelView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.ai_run.is_none() {
            self.ai_run = InlineAiHandle::when_on(cx).map(|ai| ai.translation_run(cx));
        }
        let roles = active_theme(cx).roles;
        let content = div().flex().flex_col().flex_grow(1.0).flex_shrink_0();
        let content = match self.original_input.clone() {
            Some(input) => content.child(input),
            None => content
                .px(px(8.0))
                .py(px(6.0))
                .children(active_original(cx).map(|(text, _)| text)),
        };
        div()
            .id("original-panel")
            .track_focus(&self.focus_handle)
            .flex()
            .flex_col()
            .size_full()
            .text_color(colour_to_rgba(roles.text()))
            .children(self.ai_run.clone())
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .bg(colour_to_rgba(roles.background()))
                            .border_1()
                            .border_color(colour_to_rgba(roles.line()))
                            .rounded(px(ThemeMetrics::RADIUS)),
                    )
                    .child(
                        div()
                            .id("original-slot")
                            .size_full()
                            .flex()
                            .flex_col()
                            .overflow_y_scroll()
                            .child(content),
                    ),
            )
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
