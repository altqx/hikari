use std::fs;
use std::path::{Path, PathBuf};

use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, KeyDownEvent, Render,
    SharedString, Window, div, prelude::*, px,
};
use hikari_ass::{SaveOptions, encode_subtitle, load_subtitle, with_generator_comment};
use hikari_document::{
    ACTIVE_LINE_KEY, Document, DocumentId, DocumentSession, DocumentStore, LoadError, PermitId,
    SaveCompletion, SaveRefusal, Selection, StagedOpen, SubtitleFormat, WriteOutcome, atomic_write,
    document_files::HIKARI_LAYOUT_KEY,
};
use hikari_i18n::I18n;
use hikari_settings::{WindowId, ids};
use hikari_shell::{I18nEntity, SettingsHandle, active_theme, colour_to_rgba, panel_padding_px};
use hikari_tools::translation_mode::{
    toggle_unconfirmed, turn_off_translation_mode, turn_on_translation_mode_step,
};

const GENERATOR_URL: &[u8] = b"https://hikarisub.org/";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TranslatorConfirmChoice {
    KeepOn,
    TurnOff,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PasteTranslationActionState {
    pub text: String,
    pub enabled: bool,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranslatorActionState {
    pub enabled: bool,
    pub checked: bool,
    pub help: String,
    pub has_standalone_button: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TranslatorEditorVisibility {
    pub translation_text_visible: bool,
    pub unconfirmed_visible: bool,
    pub moving_tags_visible: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TranslatorConfirmEvent {
    KeepOn,
    TurnOff,
}

pub struct TranslatorModeOffConfirmView {
    focus_handle: FocusHandle,
    i18n: Entity<I18nEntity>,
    opened: bool,
    default_choice: TranslatorConfirmChoice,
    focused_choice: TranslatorConfirmChoice,
}

impl EventEmitter<TranslatorConfirmEvent> for TranslatorModeOffConfirmView {}

impl TranslatorModeOffConfirmView {
    pub fn new(i18n: Entity<I18nEntity>, cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            i18n,
            opened: false,
            default_choice: TranslatorConfirmChoice::KeepOn,
            focused_choice: TranslatorConfirmChoice::KeepOn,
        }
    }

    pub fn open(&mut self, window: Option<&mut Window>, cx: &mut Context<Self>) {
        self.opened = true;
        self.default_choice = TranslatorConfirmChoice::KeepOn;
        self.focused_choice = TranslatorConfirmChoice::KeepOn;
        if let Some(window) = window {
            window.focus(&self.focus_handle, cx);
        }
        cx.notify();
    }

    pub fn is_open(&self) -> bool {
        self.opened
    }

    pub fn default_choice(&self) -> TranslatorConfirmChoice {
        self.default_choice
    }

    pub fn focused_choice(&self) -> TranslatorConfirmChoice {
        self.focused_choice
    }

    pub fn prompt_text(&self, cx: &App) -> String {
        self.i18n
            .read(cx)
            .get("translation-turn-off-translation-mode")
            .into_owned()
    }

    pub fn keep_on(&mut self, cx: &mut Context<Self>) {
        if !self.opened {
            return;
        }
        self.opened = false;
        cx.emit(TranslatorConfirmEvent::KeepOn);
        cx.notify();
    }

    pub fn accept(&mut self, cx: &mut Context<Self>) {
        if !self.opened {
            return;
        }
        self.opened = false;
        cx.emit(TranslatorConfirmEvent::TurnOff);
        cx.notify();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if !self.opened {
            return;
        }
        match event.keystroke.key.as_str() {
            "space" | "enter" => match self.focused_choice {
                TranslatorConfirmChoice::KeepOn => self.keep_on(cx),
                TranslatorConfirmChoice::TurnOff => self.accept(cx),
            },
            "escape" => self.keep_on(cx),
            "left" | "right" | "tab" => {
                self.focused_choice = match self.focused_choice {
                    TranslatorConfirmChoice::KeepOn => TranslatorConfirmChoice::TurnOff,
                    TranslatorConfirmChoice::TurnOff => TranslatorConfirmChoice::KeepOn,
                };
                cx.notify();
            }
            _ => {}
        }
    }
}

impl Focusable for TranslatorModeOffConfirmView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for TranslatorModeOffConfirmView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = active_theme(cx).roles;
        let i18n = self.i18n.read(cx);
        let question = i18n
            .get("translation-turn-off-translation-mode")
            .into_owned();
        let detail = i18n
            .get("translation-each-translated-line-keeps-its")
            .into_owned();
        let keep_label = i18n.get("translation-keep-it-on").into_owned();
        let off_label = i18n.get("translation-turn-off").into_owned();
        div()
            .id("translator-mode-off-confirm")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .p(panel_padding_px())
            .bg(colour_to_rgba(roles.panel()))
            .child(
                div()
                    .text_color(colour_to_rgba(roles.text()))
                    .child(SharedString::from(question)),
            )
            .child(
                div()
                    .text_color(colour_to_rgba(roles.muted()))
                    .child(SharedString::from(detail)),
            )
            .child(
                div()
                    .flex()
                    .gap(px(8.0))
                    .child(
                        div()
                            .id("message-box-choice-keep-on")
                            .child(SharedString::from(keep_label)),
                    )
                    .child(
                        div()
                            .id("message-box-choice-turn-off")
                            .child(SharedString::from(off_label)),
                    ),
            )
    }
}

pub struct TranslatorModeController {
    store: DocumentStore,
    tabs: Vec<DocumentId>,
    active_tab: Option<usize>,
    confirm: Entity<TranslatorModeOffConfirmView>,
    _confirm_subscription: gpui::Subscription,
    generator_version: Vec<u8>,
    layout_payload: Option<Vec<u8>>,
}

impl TranslatorModeController {
    pub fn new(i18n: Entity<I18nEntity>, cx: &mut Context<Self>) -> Self {
        let confirm = cx.new(|cx| TranslatorModeOffConfirmView::new(i18n, cx));
        let subscription = cx.subscribe(&confirm, |this, _confirm, event, cx| {
            if *event == TranslatorConfirmEvent::TurnOff {
                this.turn_off_translation_mode();
                cx.notify();
            }
        });
        Self {
            store: DocumentStore::new(),
            tabs: Vec::new(),
            active_tab: None,
            confirm,
            _confirm_subscription: subscription,
            generator_version: b"0.1.0".to_vec(),
            layout_payload: Some(b"SGVsbG8=".to_vec()),
        }
    }

    pub fn confirm_view(&self) -> &Entity<TranslatorModeOffConfirmView> {
        &self.confirm
    }

    pub fn add_page(&mut self) -> DocumentId {
        let id = self.store.create_new();
        self.tabs.push(id);
        self.active_tab = Some(self.tabs.len() - 1);
        id
    }

    pub fn open_file(&mut self, path: &Path) -> Result<DocumentId, LoadError> {
        let bytes = fs::read(path).map_err(|e| LoadError::Io(e.to_string()))?;
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default();
        let loaded = load_subtitle(&bytes, ext).ok_or(LoadError::InvalidFormat)?;
        let id = self.store.activate(StagedOpen {
            path: path.to_path_buf(),
            loaded,
            file_bytes: bytes,
            replaces: None,
        })?;
        if let Some(session) = self.store.session_mut(id) {
            let first = session.document().lines().next().map(|l| l.id);
            if let Some(first) = first {
                session.set_selection(Selection::single(first));
            }
        }
        if let Some(idx) = self.active_tab {
            let cur = self.tabs[idx];
            if self.store.destination(cur).is_none()
                && self
                    .store
                    .session(cur)
                    .is_some_and(|s| !s.is_dirty() && s.history_size() <= 1)
            {
                self.store.close(cur);
                self.tabs[idx] = id;
                return Ok(id);
            }
        }
        self.tabs.push(id);
        self.active_tab = Some(self.tabs.len() - 1);
        Ok(id)
    }

    pub fn active_document(&self) -> Option<DocumentId> {
        self.active_tab.and_then(|idx| self.tabs.get(idx).copied())
    }

    pub fn active_session(&self) -> Option<&DocumentSession> {
        self.active_document().and_then(|id| self.store.session(id))
    }

    pub fn active_session_mut(&mut self) -> Option<&mut DocumentSession> {
        self.active_document()
            .and_then(|id| self.store.session_mut(id))
    }

    pub fn active_destination(&self) -> Option<&Path> {
        self.active_document()
            .and_then(|id| self.store.destination(id))
    }

    pub fn translation_mode(&self) -> bool {
        self.active_session()
            .is_some_and(|s| s.document().script_info(b"TLMode") == Some(b"Yes"))
    }

    pub fn translator_mode_available(&self) -> bool {
        let Some(doc_id) = self.active_document() else {
            return false;
        };
        if self.store.destination(doc_id).is_none() {
            return false;
        }
        self.store
            .session(doc_id)
            .is_some_and(|s| s.document().parts().format == SubtitleFormat::Ass)
    }

    pub fn can_paste_translation(&self) -> bool {
        self.active_session()
            .is_some_and(|s| s.document().parts().format == SubtitleFormat::Ass)
    }

    pub fn translation_hint(&self, i18n: &I18n) -> String {
        let Some(session) = self.active_session() else {
            return String::new();
        };
        if session.document().parts().format == SubtitleFormat::PlainText {
            return i18n
                .get("translation-translation-needs-an-ass-file")
                .into_owned();
        }
        String::new()
    }

    pub fn action_state(&self, i18n: &I18n) -> TranslatorActionState {
        let hint = self.translation_hint(i18n);
        let help = if hint.is_empty() {
            i18n.get("translation-shows-and-saves-the-original")
                .into_owned()
        } else {
            hint
        };
        TranslatorActionState {
            enabled: self.translator_mode_available(),
            checked: self.translation_mode(),
            help,
            has_standalone_button: false,
        }
    }

    pub fn paste_translation_action(&self, i18n: &I18n) -> PasteTranslationActionState {
        PasteTranslationActionState {
            text: i18n.get("grid-paste-translation-from-a-file").into_owned(),
            enabled: self.can_paste_translation(),
            reason: self.translation_hint(i18n),
        }
    }

    pub fn editor_visibility(&self) -> TranslatorEditorVisibility {
        let on = self.translation_mode();
        TranslatorEditorVisibility {
            translation_text_visible: on,
            unconfirmed_visible: on,
            moving_tags_visible: on,
        }
    }

    pub fn turn_on_translation_mode(&mut self) -> bool {
        if !self.translator_mode_available() {
            return false;
        }
        let Some(session) = self.active_session_mut() else {
            return false;
        };
        turn_on_translation_mode_step(session).is_ok()
    }

    pub fn turn_off_translation_mode(&mut self) -> bool {
        let Some(session) = self.active_session_mut() else {
            return false;
        };
        turn_off_translation_mode(session).is_ok()
    }

    pub fn trigger_action(&mut self, window: Option<&mut Window>, cx: &mut Context<Self>) -> bool {
        if !self.translator_mode_available() {
            return false;
        }
        if self.translation_mode() {
            self.confirm.update(cx, |dlg, cx| dlg.open(window, cx));
            cx.notify();
            return true;
        }
        let ok = self.turn_on_translation_mode();
        if ok {
            cx.notify();
        }
        ok
    }

    pub fn toggle_active_unconfirmed(&mut self) -> bool {
        let Some(session) = self.active_session_mut() else {
            return false;
        };
        toggle_unconfirmed(session).is_ok()
    }

    pub fn undo(&mut self) -> bool {
        self.active_session_mut().is_some_and(|s| s.undo())
    }

    pub fn save_active(&mut self, cx: &App) -> Result<WriteOutcome, SaveRefusal> {
        let doc_id = self.active_document().ok_or(SaveRefusal::UnknownDocument)?;
        let hide_original_on_video = cx.try_global::<SettingsHandle>().is_some_and(|h| {
            h.0.read(cx)
                .boolean(ids::TRANSLATION_HIDE_ORIGINAL_ON_VIDEO, WindowId(0))
        });
        self.store.set_save_options(SaveOptions {
            hide_original_on_video,
            renderer: false,
        });
        self.store
            .set_generator_version(Some(self.generator_version.clone()));
        let plan = self
            .store
            .prepare_save(doc_id, None, self.layout_payload.clone())?;
        if fs::symlink_metadata(&plan.destination).is_ok_and(|meta| meta.file_type().is_symlink()) {
            return Err(SaveRefusal::NoDestination);
        }
        let bytes = encode_plan_bytes(&plan);
        let outcome = atomic_write(&plan.destination, &bytes, None)
            .map_err(|_| SaveRefusal::NoDestination)?;
        self.store.apply_save_completion(SaveCompletion {
            permit: PermitId(1),
            document: plan.document,
            generation: plan.generation,
            content: plan.snapshot.content,
            destination: plan.destination,
            save_as: plan.save_as,
            outcome,
            written_bytes: Some(bytes),
            previous_bytes: None,
            active_line: plan.active_line,
            layout: plan.layout,
            error: None,
        });
        Ok(outcome)
    }

    pub fn destination_path(&self) -> Option<PathBuf> {
        self.active_destination().map(Path::to_path_buf)
    }
}

fn encode_plan_bytes(plan: &hikari_document::SavePlan) -> Vec<u8> {
    let mut doc = Document::new(plan.snapshot.parts.clone());
    if doc.parts().format == SubtitleFormat::Ass {
        if let Some(ref row) = plan.active_line {
            doc.set_script_info(ACTIVE_LINE_KEY, row.clone());
            doc.set_project_garbage(ACTIVE_LINE_KEY, row.clone());
        }
        if let Some(ref layout) = plan.layout {
            doc.set_hikari_property(HIKARI_LAYOUT_KEY, layout.clone());
        }
    }
    let mut bytes = encode_subtitle(doc.parts(), plan.options);
    if doc.parts().format == SubtitleFormat::Ass
        && let Some(ref version) = plan.generator_version
        && !version.is_empty()
    {
        let mut generator =
            Vec::with_capacity(b"Script generated by HikariSub v".len() + version.len());
        generator.extend_from_slice(b"Script generated by HikariSub v");
        generator.extend_from_slice(version);
        bytes = with_generator_comment(bytes, &generator, GENERATOR_URL);
    }
    bytes
}
