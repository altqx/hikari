use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement,
    ParentElement as _, Render, ScrollHandle, SharedString, Styled as _, Subscription, Window, div,
    px, size,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_document::DocumentId;
use hikari_i18n::{FluentArgs, FluentValue, I18n};
use hikari_settings::WindowId;
use hikari_shell::controls::{Button, CheckBox, ComboBox, SpinBox, SpinBoxEvent, TextField};
use hikari_shell::{
    ActiveDocumentChanged, CommandError, DocumentSessionEntity, I18nHandle, LocaleChanged,
    LocaleDirectionExt as _, LogSeverity, MediaSessionHandle, SettingsEntity, SettingsHandle,
    WorkspaceEntity, WorkspaceHandle, log_notice, program_direction, window_project,
};
use hikari_tools::reading_limits::{ReadingLimits, script_reading_limits};
use hikari_tools::script_properties::{
    ScriptProperties, ScriptPropertiesEdits, apply_script_properties, matrix_names,
    script_properties,
};

use crate::dialog_window::{DialogLayout, DialogWindowSpec, open_dialog_window};
use crate::file_data_form::{FileDataForm, NotChanged};
use crate::qt_controls::{FormSection, form_row, form_row_no_label, label};
use crate::{refused_edit_key, with_app_i18n};

pub const SCRIPT_PROPERTIES_COMMAND_ID: &str = "GLOBAL_OPEN_ASS_PROPERTIES";
const DIALOG_ID: &str = "scriptProperties";
const CHANGE_STEP: &str = "Changing the subtitle header";
const WIDTH: f32 = 521.0;
const COLLAPSED_HEIGHT: f32 = 844.0;

fn t(key: &str, cx: &App) -> String {
    with_app_i18n(cx, |i| i.get(key).into_owned())
}

/// Returns the four localized ASS `WrapStyle` labels (`0..=3`) using `script-properties.ftl`.
pub fn wrap_style_labels(i18n: &I18n) -> [String; 4] {
    let mut one_args = FluentArgs::new();
    one_args.set("arg1", FluentValue::from("\\N"));
    let mut two_args = FluentArgs::new();
    two_args.set("arg1", FluentValue::from("\\n"));
    two_args.set("arg2", FluentValue::from("\\N"));
    [
        i18n.get("script-properties-0-auto-top-line-wider")
            .into_owned(),
        i18n.format("script-properties-1-end-of-line-wrapping", &one_args),
        i18n.format("script-properties-2-no-wrapping-both-and", &two_args),
        i18n.get("script-properties-3-auto-bottom-line-wider")
            .into_owned(),
    ]
}

#[derive(Clone, Debug)]
pub enum ScriptPropertiesEvent {
    Accepted,
    Rejected,
}

#[derive(Clone, Copy)]
enum Text {
    Title,
    Author,
    Translator,
    Proofreading,
    Timer,
    Editing,
    SynchPoint,
    UpdateDetails,
}

#[derive(Clone, Copy)]
enum Number {
    PlayResX,
    PlayResY,
    LayoutResX,
    LayoutResY,
    CpsWarning,
    CpsError,
    LineLength,
    MaxLines,
}

#[derive(Default, Clone, Copy)]
struct ChoiceEdits {
    matrix: bool,
    wrap_style: bool,
    reverse_collisions: bool,
    scaled_border: bool,
}

struct Widgets {
    texts: [Entity<InputState>; 8],
    numbers: [Entity<SpinBox>; 8],
}

/// Script Properties dialog matching qt-final `ScriptPropertiesDialog.qml`: tracks per-field edits,
/// per-file reading limits, the collapsible More section, and closes when the tab changes.
pub struct ScriptPropertiesDialogView {
    focus_handle: FocusHandle,
    workspace: Entity<WorkspaceEntity>,
    settings: Entity<SettingsEntity>,
    visible: bool,
    document_id: Option<DocumentId>,
    values: ScriptProperties,
    edits: ScriptPropertiesEdits,
    choice_edits: ChoiceEdits,
    use_my_limits: bool,
    limits_draft: ReadingLimits,
    more_expanded: bool,
    link_resolutions: bool,
    video_size: Option<(i32, i32)>,
    widgets: Option<Widgets>,
    file_data: Option<Entity<FileDataForm>>,
    scroll: ScrollHandle,
    widget_subs: Vec<Subscription>,
    widgets_dirty: bool,
    loading: bool,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ScriptPropertiesEvent> for ScriptPropertiesDialogView {}

impl Focusable for ScriptPropertiesDialogView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        if self.visible
            && let Some(widgets) = self.widgets.as_ref()
        {
            widgets.texts[0].focus_handle(cx)
        } else {
            self.focus_handle.clone()
        }
    }
}

fn video_size(cx: &App) -> Option<(i32, i32)> {
    let media = cx.try_global::<MediaSessionHandle>()?;
    let video = media.0.read(cx).timeline().video()?;
    (video.width > 0 && video.height > 0).then_some((video.width, video.height))
}

impl ScriptPropertiesDialogView {
    pub fn new(
        workspace: Entity<WorkspaceEntity>,
        settings: Entity<SettingsEntity>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut subscriptions =
            vec![
                cx.subscribe(&workspace, |this, _, event: &ActiveDocumentChanged, cx| {
                    if this.visible && this.document_id != event.current {
                        this.visible = false;
                        this.document_id = None;
                        cx.emit(ScriptPropertiesEvent::Rejected);
                        cx.notify();
                    }
                }),
            ];
        if let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.clone()) {
            subscriptions.push(cx.subscribe(&i18n, |_, _, _: &LocaleChanged, cx| cx.notify()));
        }
        Self {
            focus_handle: cx.focus_handle(),
            workspace,
            settings,
            visible: false,
            document_id: None,
            values: ScriptProperties::default(),
            edits: ScriptPropertiesEdits::default(),
            choice_edits: ChoiceEdits::default(),
            use_my_limits: true,
            limits_draft: ReadingLimits::default(),
            more_expanded: false,
            link_resolutions: false,
            video_size: None,
            widgets: None,
            file_data: None,
            scroll: ScrollHandle::new(),
            widget_subs: Vec::new(),
            widgets_dirty: true,
            loading: false,
            _subscriptions: subscriptions,
        }
    }

    fn ensure_widgets(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.widgets.is_none() {
            let mut subs = Vec::new();
            let texts = [
                Text::Title,
                Text::Author,
                Text::Translator,
                Text::Proofreading,
                Text::Timer,
                Text::Editing,
                Text::SynchPoint,
                Text::UpdateDetails,
            ]
            .map(|which| {
                let field = cx.new(|cx| InputState::new(window, cx));
                subs.push(cx.subscribe_in(
                    &field,
                    window,
                    move |this, field, event: &InputEvent, _window, cx| {
                        if !this.loading && matches!(event, InputEvent::Change) {
                            let text = field.read(cx).value().as_bytes().to_vec();
                            this.set_text(which, text, cx);
                        }
                    },
                ));
                field
            });
            let numbers = [
                (
                    Number::PlayResX,
                    "script-properties-video-width",
                    0,
                    100_000,
                ),
                (
                    Number::PlayResY,
                    "script-properties-video-height",
                    0,
                    100_000,
                ),
                (
                    Number::LayoutResX,
                    "script-properties-layout-width",
                    0,
                    100_000,
                ),
                (
                    Number::LayoutResY,
                    "script-properties-layout-height",
                    0,
                    100_000,
                ),
                (Number::CpsWarning, "script-properties-cps-warning", 1, 100),
                (Number::CpsError, "script-properties-cps-error", 1, 100),
                (
                    Number::LineLength,
                    "script-properties-characters-per-line",
                    1,
                    1000,
                ),
                (Number::MaxLines, "script-properties-lines", 1, 20),
            ]
            .map(|(which, name, min, max)| {
                let name = t(name, cx);
                let spin = cx.new(|cx| {
                    let mut spin = SpinBox::new(0, min, max, window, cx);
                    spin.set_aria_label(name, cx);
                    spin
                });
                subs.push(cx.subscribe_in(
                    &spin,
                    window,
                    move |this, _, event: &SpinBoxEvent, _window, cx| {
                        if this.loading {
                            return;
                        }
                        let SpinBoxEvent::Changed(value) = *event;
                        this.set_number(which, value as i32, cx);
                    },
                ));
                spin
            });
            self.widget_subs = subs;
            self.widgets = Some(Widgets { texts, numbers });
            self.widgets_dirty = true;
            self.file_data = self.file_data_form(window, cx);
            if let Some(form) = &self.file_data {
                self.widget_subs
                    .push(cx.observe(form, |_, _, cx| cx.notify()));
            }
        }
        if self.widgets_dirty {
            self.load_widgets(window, cx);
            self.widgets_dirty = false;
        }
    }

    fn file_data_form(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<FileDataForm>> {
        let session = self.target_session(cx)?;
        let workspace = self.workspace.read(cx);
        let shell = workspace.active_window();
        let file = self.document_id.and_then(|id| workspace.destination(id));
        let file = file.map(std::path::Path::to_path_buf);
        let project = window_project(shell, cx).map(|project| project.root);
        FileDataForm::new(session, file, project, shell, window, cx)
    }

    fn can_save(&self, cx: &App) -> bool {
        let form = self.file_data.as_ref();
        form.is_none_or(|form| form.read(cx).can_save(cx))
    }

    pub fn wrap_style_label(&self, index: usize, cx: &App) -> Option<String> {
        let labels = cx
            .try_global::<I18nHandle>()
            .map(|h| wrap_style_labels(h.0.read(cx).runtime()))
            .unwrap_or_else(|| wrap_style_labels(&I18n::bundled()));
        labels.get(index).cloned()
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn values(&self) -> &ScriptProperties {
        &self.values
    }

    pub fn edits(&self) -> ScriptPropertiesEdits {
        self.edits
    }

    pub fn use_my_limits(&self) -> bool {
        self.use_my_limits
    }

    pub fn limits_enabled(&self) -> bool {
        !self.use_my_limits
    }

    pub fn limits_draft(&self) -> ReadingLimits {
        self.limits_draft
    }

    pub fn more_expanded(&self) -> bool {
        self.more_expanded
    }

    pub fn title_text(&self) -> String {
        String::from_utf8_lossy(&self.values.title).into_owned()
    }

    pub fn synch_point_text(&self) -> String {
        String::from_utf8_lossy(&self.values.synch_point).into_owned()
    }

    pub fn update_details_text(&self) -> String {
        String::from_utf8_lossy(&self.values.update_details).into_owned()
    }

    fn profile_limits(&self, cx: &App) -> ReadingLimits {
        let s = self.settings.read(cx);
        ReadingLimits {
            cps_warning: s.integer("grid.cpsWarning", WindowId(0)).clamp(1, 1000) as i32,
            cps_error: s.integer("grid.cpsError", WindowId(0)).clamp(1, 1000) as i32,
            line_length: s.integer("grid.lineLength", WindowId(0)).clamp(1, 1000) as i32,
            max_lines: s.integer("grid.maxLines", WindowId(0)).clamp(1, 1000) as i32,
        }
    }

    pub fn open_for_active_document(&mut self, cx: &mut Context<Self>) -> bool {
        let ws = self.workspace.read(cx);
        let Some(doc_id) = ws.active_document() else {
            return false;
        };
        let Some(session_entity) = ws.active_session_entity() else {
            return false;
        };
        let doc = session_entity.read(cx).document().clone();
        let mut props = script_properties(&doc);
        let profile = self.profile_limits(cx);
        let file_limits = script_reading_limits(&doc);
        self.use_my_limits = file_limits.is_empty();
        self.limits_draft = file_limits.over(profile);
        props.reading_limits = (!self.use_my_limits).then_some(self.limits_draft);
        self.more_expanded = !props.synch_point.is_empty() || !props.update_details.is_empty();
        self.link_resolutions = self
            .settings
            .read(cx)
            .boolean("scriptProperties.linkResolutions", WindowId(0));
        self.video_size = video_size(cx);
        self.values = props;
        self.edits = ScriptPropertiesEdits::default();
        self.choice_edits = ChoiceEdits::default();
        self.document_id = Some(doc_id);
        self.visible = true;
        self.widgets_dirty = true;
        cx.notify();
        true
    }

    fn load_widgets(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(w) = self.widgets.as_ref() else {
            return;
        };
        let text_fields = w.texts.clone();
        let number_fields = w.numbers.clone();
        let v = &self.values;
        let texts = [
            &v.title,
            &v.original_script,
            &v.original_translation,
            &v.original_editing,
            &v.original_timing,
            &v.updated_by,
            &v.synch_point,
            &v.update_details,
        ]
        .map(|b| String::from_utf8_lossy(b).into_owned());
        let limits = self.limits_draft;
        let numbers = [
            v.play_res_x,
            v.play_res_y,
            v.layout_res_x,
            v.layout_res_y,
            limits.cps_warning,
            limits.cps_error,
            limits.line_length,
            limits.max_lines,
        ];
        self.loading = true;
        for (field, text) in text_fields.iter().zip(texts) {
            field.update(cx, |f, cx| f.set_value(text, window, cx));
        }
        for (spin, value) in number_fields.iter().zip(numbers) {
            spin.update(cx, |s, cx| s.set_value(i64::from(value), window, cx));
        }
        self.loading = false;
        self.sync_enabled(cx);
    }

    fn sync_enabled(&mut self, cx: &mut Context<Self>) {
        let Some(w) = self.widgets.as_ref() else {
            return;
        };
        let layout = !self.link_resolutions;
        let limits = !self.use_my_limits;
        for (i, spin) in w.numbers.iter().enumerate() {
            let enabled = match i {
                2 | 3 => layout,
                4..=7 => limits,
                _ => true,
            };
            spin.update(cx, |s, cx| s.set_disabled(!enabled, cx));
        }
    }

    fn set_text(&mut self, which: Text, text: Vec<u8>, cx: &mut Context<Self>) {
        let (slot, flag) = match which {
            Text::Title => (&mut self.values.title, &mut self.edits.title),
            Text::Author => (
                &mut self.values.original_script,
                &mut self.edits.original_script,
            ),
            Text::Translator => (
                &mut self.values.original_translation,
                &mut self.edits.original_translation,
            ),
            Text::Proofreading => (
                &mut self.values.original_editing,
                &mut self.edits.original_editing,
            ),
            Text::Timer => (
                &mut self.values.original_timing,
                &mut self.edits.original_timing,
            ),
            Text::Editing => (&mut self.values.updated_by, &mut self.edits.updated_by),
            Text::SynchPoint => (&mut self.values.synch_point, &mut self.edits.synch_point),
            Text::UpdateDetails => (
                &mut self.values.update_details,
                &mut self.edits.update_details,
            ),
        };
        *slot = text;
        *flag = true;
        cx.notify();
    }

    fn set_number(&mut self, which: Number, value: i32, cx: &mut Context<Self>) {
        match which {
            Number::PlayResX => {
                self.values.play_res_x = value;
                self.edits.play_res_x = true;
            }
            Number::PlayResY => {
                self.values.play_res_y = value;
                self.edits.play_res_y = true;
            }
            Number::LayoutResX => {
                self.values.layout_res_x = value;
                self.edits.layout_res_x = true;
            }
            Number::LayoutResY => {
                self.values.layout_res_y = value;
                self.edits.layout_res_y = true;
            }
            Number::CpsWarning => self.set_limit(|l| l.cps_warning = value),
            Number::CpsError => self.set_limit(|l| l.cps_error = value),
            Number::LineLength => self.set_limit(|l| l.line_length = value),
            Number::MaxLines => self.set_limit(|l| l.max_lines = value),
        }
        cx.notify();
    }

    fn set_limit(&mut self, f: impl FnOnce(&mut ReadingLimits)) {
        f(&mut self.limits_draft);
        self.edits.reading_limits = true;
        if !self.use_my_limits {
            self.values.reading_limits = Some(self.limits_draft);
        }
    }

    pub fn set_title(&mut self, title: &str, cx: &mut Context<Self>) {
        self.set_text(Text::Title, title.as_bytes().to_vec(), cx);
    }

    pub fn set_translator(&mut self, translator: &str, cx: &mut Context<Self>) {
        self.set_text(Text::Translator, translator.as_bytes().to_vec(), cx);
    }

    pub fn set_synch_point(&mut self, synch_point: &str, cx: &mut Context<Self>) {
        self.set_text(Text::SynchPoint, synch_point.as_bytes().to_vec(), cx);
    }

    pub fn set_update_details(&mut self, details: &str, cx: &mut Context<Self>) {
        self.set_text(Text::UpdateDetails, details.as_bytes().to_vec(), cx);
    }

    pub fn set_play_res_x(&mut self, width: i32, cx: &mut Context<Self>) {
        self.set_number(Number::PlayResX, width, cx);
    }

    pub fn set_play_res_y(&mut self, height: i32, cx: &mut Context<Self>) {
        self.set_number(Number::PlayResY, height, cx);
    }

    pub fn toggle_use_my_limits(&mut self, cx: &mut Context<Self>) {
        self.use_my_limits = !self.use_my_limits;
        self.values.reading_limits = (!self.use_my_limits).then_some(self.limits_draft);
        self.edits.reading_limits = true;
        self.sync_enabled(cx);
        cx.notify();
    }

    pub fn set_cps_warning(&mut self, value: i32, cx: &mut Context<Self>) {
        self.set_number(Number::CpsWarning, value, cx);
    }

    pub fn set_cps_error(&mut self, value: i32, cx: &mut Context<Self>) {
        self.set_number(Number::CpsError, value, cx);
    }

    pub fn set_line_length(&mut self, value: i32, cx: &mut Context<Self>) {
        self.set_number(Number::LineLength, value, cx);
    }

    pub fn set_max_lines(&mut self, value: i32, cx: &mut Context<Self>) {
        self.set_number(Number::MaxLines, value, cx);
    }

    fn use_video_size(&mut self, layout: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some((w, h)) = video_size(cx).or(self.video_size) else {
            return;
        };
        let (wi, hi, wn, hn) = if layout {
            (2, 3, Number::LayoutResX, Number::LayoutResY)
        } else {
            (0, 1, Number::PlayResX, Number::PlayResY)
        };
        if let Some(widgets) = self.widgets.as_ref() {
            let (sw, sh) = (widgets.numbers[wi].clone(), widgets.numbers[hi].clone());
            self.loading = true;
            sw.update(cx, |s, cx| s.set_value(i64::from(w), window, cx));
            sh.update(cx, |s, cx| s.set_value(i64::from(h), window, cx));
            self.loading = false;
        }
        self.set_number(wn, w, cx);
        self.set_number(hn, h, cx);
    }

    fn target_session(&self, cx: &App) -> Option<Entity<DocumentSessionEntity>> {
        let ws = self.workspace.read(cx);
        self.document_id
            .and_then(|id| ws.session_entity(id))
            .or_else(|| ws.active_session_entity())
    }

    /// Commits only the edited fields in one undo step (`"Changing the subtitle header"`),
    /// preserving any external edits made to untouched header keys while the dialog was open.
    pub fn accept(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.can_save(cx) {
            return false;
        }
        let link = self.link_resolutions;
        self.settings.update(cx, |s, cx| {
            let _ = s.set("scriptProperties.linkResolutions", link, cx);
        });
        let Some(session_entity) = self.target_session(cx) else {
            self.visible = false;
            cx.notify();
            return false;
        };
        let now = script_properties(session_entity.read(cx).document());
        let mut merged = self.values.clone();
        if !self.choice_edits.matrix {
            merged.matrix = now.matrix;
        }
        if !self.choice_edits.wrap_style {
            merged.wrap_style = now.wrap_style;
        }
        if !self.choice_edits.reverse_collisions {
            merged.reverse_collisions = now.reverse_collisions;
        }
        if !self.choice_edits.scaled_border {
            merged.scaled_border_and_shadow = now.scaled_border_and_shadow;
        }
        merged.reading_limits = (!self.use_my_limits).then_some(self.limits_draft);
        let edits = self.edits;
        let changes = self.file_data.as_ref().map(|form| {
            let document = session_entity.read(cx).document();
            form.read(cx).changes(document, cx)
        });
        let mut not_changed = None;
        let ok = session_entity.update(cx, |ent, cx| {
            ent.update_session(cx, |session| {
                let Some(changes) = changes else {
                    return apply_script_properties(session, &merged, edits, link).is_ok();
                };
                if !session.begin_transaction(CHANGE_STEP) {
                    return false;
                }
                not_changed = changes.apply(session, CHANGE_STEP).err();
                let ok = not_changed.is_none()
                    && apply_script_properties(session, &merged, edits, link).is_ok();
                if ok {
                    session.commit_transaction();
                } else {
                    session.rollback_transaction();
                }
                ok
            })
        });
        if !ok {
            let unread = not_changed.and_then(|NotChanged(error)| error);
            if let Some((form, error)) = self.file_data.as_ref().zip(unread) {
                form.update(cx, |form, cx| form.refuse(&error, cx));
            } else {
                let refused = refused_edit_key(session_entity.read(cx).session());
                let title = t("script-properties-script-properties", cx);
                let reason = t(refused.unwrap_or("script-properties-not-saved"), cx);
                log_notice(cx, LogSeverity::Error, title, reason);
            }
            cx.notify();
            return false;
        }
        self.visible = false;
        cx.emit(ScriptPropertiesEvent::Accepted);
        cx.notify();
        true
    }

    /// The window stays open while the document refuses the changes.
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.accept(cx);
        if !self.visible {
            window.remove_window();
        }
    }

    pub fn reject(&mut self, cx: &mut Context<Self>) {
        self.visible = false;
        cx.emit(ScriptPropertiesEvent::Rejected);
        cx.notify();
    }

    fn choice_box(
        &self,
        id: &'static str,
        items: Vec<SharedString>,
        current: usize,
        pick: fn(&mut Self, usize),
        cx: &mut Context<Self>,
    ) -> ComboBox {
        let weak = cx.entity().downgrade();
        ComboBox::new(id, items, Some(current)).on_select(move |index, _, cx| {
            let _ = weak.update(cx, |this, cx| {
                pick(this, index);
                cx.notify();
            });
        })
    }

    fn matrix_box(&self, cx: &mut Context<Self>) -> ComboBox {
        let items = matrix_names()
            .iter()
            .map(|n| SharedString::from(String::from_utf8_lossy(n).into_owned()))
            .collect();
        let current = usize::try_from(self.values.matrix).unwrap_or(0);
        self.choice_box(
            "propMatrix",
            items,
            current,
            |this, index| {
                this.values.matrix = index as i32;
                this.choice_edits.matrix = true;
            },
            cx,
        )
        .aria_label(t("script-properties-ycbcr-matrix", cx))
    }

    fn wrap_box(&self, cx: &mut Context<Self>) -> ComboBox {
        let items = with_app_i18n(cx, wrap_style_labels)
            .into_iter()
            .map(SharedString::from)
            .collect();
        let current = self.values.wrap_style.clamp(0, 3) as usize;
        self.choice_box(
            "propWrapStyle",
            items,
            current,
            |this, index| {
                this.values.wrap_style = index as i32;
                this.choice_edits.wrap_style = true;
            },
            cx,
        )
        .aria_label(t("script-properties-wrap-style", cx))
    }

    fn collisions_box(&self, cx: &mut Context<Self>) -> ComboBox {
        let items = vec![
            t("script-properties-normal", cx).into(),
            t("script-properties-reversed", cx).into(),
        ];
        let current = usize::from(self.values.reverse_collisions);
        self.choice_box(
            "propCollisions",
            items,
            current,
            |this, index| {
                this.values.reverse_collisions = index == 1;
                this.choice_edits.reverse_collisions = true;
            },
            cx,
        )
        .aria_label(t("script-properties-colliding-lines", cx))
    }

    fn size_row(
        &self,
        first: usize,
        layout: bool,
        from_video: String,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let enabled = (!layout || !self.link_resolutions) && self.video_size.is_some();
        let dir = program_direction(cx);
        let numbers = &self.widgets.as_ref().expect("widgets built").numbers;
        div()
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(6.0))
            .child(div().w(px(110.0)).child(numbers[first].clone()))
            .child(label("×"))
            .child(div().w(px(110.0)).child(numbers[first + 1].clone()))
            .child(
                Button::new(
                    if layout {
                        "propLayoutFromVideo"
                    } else {
                        "propFromVideo"
                    },
                    from_video,
                )
                .icon("resolution-from-video")
                .disabled(!enabled)
                .on_click(
                    cx.listener(move |this, _, window, cx| this.use_video_size(layout, window, cx)),
                ),
            )
    }
}

impl Render for ScriptPropertiesDialogView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.visible {
            window.defer(cx, |window, _| window.remove_window());
        }
        self.ensure_widgets(window, cx);
        let title = t("script-properties-script-properties", cx);
        let w = self.widgets.as_ref().expect("widgets built");
        let texts = w.texts.clone();
        let numbers = w.numbers.clone();
        let text_row = |id: &'static str, key: &str, input: &Entity<InputState>, cx: &App| {
            let lbl: SharedString = t(key, cx).into();
            form_row(
                lbl.clone(),
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .child(TextField::new(id, input).aria_label(lbl)),
                cx,
            )
        };
        let credits = FormSection::new("propCreditsHeader", t("script-properties-credits", cx))
            .unruled()
            .child(text_row(
                "propTitle",
                "script-properties-title",
                &texts[0],
                cx,
            ))
            .child(text_row(
                "propAuthor",
                "script-properties-author",
                &texts[1],
                cx,
            ))
            .child(text_row(
                "propTranslator",
                "script-properties-translator",
                &texts[2],
                cx,
            ))
            .child(text_row(
                "propProofreading",
                "script-properties-proofreading",
                &texts[3],
                cx,
            ))
            .child(text_row(
                "propTimer",
                "script-properties-timer",
                &texts[4],
                cx,
            ))
            .child(text_row(
                "propEditing",
                "script-properties-editing",
                &texts[5],
                cx,
            ))
            .render(cx);
        let more = FormSection::new("propMoreHeader", t("script-properties-more", cx))
            .expanded(self.more_expanded)
            .on_toggle({
                let this = cx.entity().downgrade();
                move |on, _, cx| {
                    let _ = this.update(cx, |this, cx| {
                        this.more_expanded = on;
                        cx.notify();
                    });
                }
            })
            .child(text_row(
                "propSynchPoint",
                "script-properties-synch-point",
                &texts[6],
                cx,
            ))
            .child(text_row(
                "propUpdateDetails",
                "script-properties-update-details",
                &texts[7],
                cx,
            ))
            .render(cx);
        let from_video = t("script-properties-from-video", cx);
        let subtitles_row = self.size_row(0, false, from_video.clone(), cx);
        let layout_row = self.size_row(2, true, from_video, cx);
        let weak = cx.entity().downgrade();
        let link_box = CheckBox::new(
            "propLinkResolutions",
            t("script-properties-same-as-the-subtitles", cx),
        )
        .checked(self.link_resolutions)
        .on_toggle({
            let weak = weak.clone();
            move |on, _, cx| {
                let _ = weak.update(cx, |this, cx| {
                    this.link_resolutions = on;
                    this.sync_enabled(cx);
                    cx.notify();
                });
            }
        });
        let resolution = FormSection::new(
            "propResolutionHeader",
            t("script-properties-resolution", cx),
        )
        .child(form_row(
            t("script-properties-subtitles", cx),
            subtitles_row,
            cx,
        ))
        .child(form_row(t("script-properties-layout", cx), layout_row, cx))
        .child(form_row_no_label(link_box, cx))
        .child(form_row(
            t("script-properties-ycbcr-matrix", cx),
            div().w(px(200.0)).child(self.matrix_box(cx)),
            cx,
        ))
        .render(cx);
        let border_box = CheckBox::new(
            "propScaleBorder",
            t("script-properties-scale-border-and-shadow", cx),
        )
        .checked(self.values.scaled_border_and_shadow)
        .on_toggle({
            let weak = weak.clone();
            move |on, _, cx| {
                let _ = weak.update(cx, |this, cx| {
                    this.values.scaled_border_and_shadow = on;
                    this.choice_edits.scaled_border = true;
                    cx.notify();
                });
            }
        });
        let rendering =
            FormSection::new("propRenderingHeader", t("script-properties-rendering", cx))
                .child(form_row(
                    t("script-properties-wrap-style", cx),
                    div().flex_1().child(self.wrap_box(cx)),
                    cx,
                ))
                .child(form_row(
                    t("script-properties-colliding-lines", cx),
                    div().w(px(200.0)).child(self.collisions_box(cx)),
                    cx,
                ))
                .child(form_row_no_label(border_box, cx))
                .render(cx);
        let use_mine = CheckBox::new(
            "propUseMyLimits",
            t("script-properties-use-my-settings", cx),
        )
        .checked(self.use_my_limits)
        .on_toggle(move |_, _, cx| {
            let _ = weak.update(cx, |this, cx| this.toggle_use_my_limits(cx));
        });
        let limit = |i: usize| div().w(px(110.0)).child(numbers[i].clone());
        let limits = FormSection::new(
            "propReadingLimitsHeader",
            t("script-properties-reading-limits", cx),
        )
        .child(form_row_no_label(use_mine, cx))
        .child(form_row(
            t("script-properties-cps-warning", cx),
            limit(4),
            cx,
        ))
        .child(form_row(t("script-properties-cps-error", cx), limit(5), cx))
        .child(form_row(
            t("script-properties-characters-per-line", cx),
            limit(6),
            cx,
        ))
        .child(form_row(t("script-properties-lines", cx), limit(7), cx))
        .render(cx);

        let save = Button::new("scriptPropertiesSave", t("script-properties-save", cx))
            .primary()
            .disabled(!self.can_save(cx))
            .on_click(cx.listener(|this, _, window, cx| this.save(window, cx)));
        let cancel = Button::new("scriptPropertiesCancel", t("script-properties-cancel", cx))
            .on_click(cx.listener(|this, _, window, cx| {
                this.reject(cx);
                window.remove_window();
            }));
        let file_data = self.file_data.clone().map(|form| {
            form.update(cx, |form, cx| {
                [
                    form.episode_section(cx).into_any_element(),
                    form.includes_section(cx).into_any_element(),
                    form.generated_lines_section(cx).into_any_element(),
                ]
            })
        });
        DialogLayout::new(WIDTH)
            .fit_width()
            .scrolls(&self.scroll)
            .child(credits)
            .child(more)
            .children(file_data.into_iter().flatten())
            .child(resolution)
            .child(rendering)
            .child(limits)
            .button(save)
            .button(cancel)
            .render(
                title.into(),
                window,
                cx,
                |this, window, cx| {
                    this.reject(cx);
                    window.remove_window();
                },
                |this, window, cx| this.save(window, cx),
            )
    }
}

pub fn open_script_properties_window(
    opener: Option<&mut Window>,
    cx: &mut App,
) -> Result<(), CommandError> {
    let workspace = cx
        .try_global::<WorkspaceHandle>()
        .map(|h| h.0.clone())
        .ok_or_else(|| CommandError::Execution("workspace unavailable".into()))?;
    let settings = cx
        .try_global::<SettingsHandle>()
        .map(|h| h.0.clone())
        .ok_or_else(|| CommandError::Execution("settings unavailable".into()))?;
    let title = with_app_i18n(cx, |i| {
        i.get("script-properties-script-properties").into_owned()
    });
    let spec = DialogWindowSpec {
        id: DIALOG_ID,
        title: title.into(),
        size: size(px(WIDTH), px(COLLAPSED_HEIGHT)),
        modal: true,
        resizable: false,
        flush: false,
        plain_initial_focus: false,
    };
    open_dialog_window(spec, opener, cx, move |window, cx| {
        let mut view = ScriptPropertiesDialogView::new(workspace, settings, cx);
        view.open_for_active_document(cx);
        view.ensure_widgets(window, cx);
        view
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use hikari_document::{DocumentSession, SubtitleDocument};
    use hikari_hss_session::{HssBinding, open_hss};

    use super::*;

    #[test]
    fn a_hss_file_gets_only_the_properties_that_were_changed() {
        const FILE: &str = "HikariSub Source 1
seed: q4m7d2xa

[style Default]
font: 48 Arial

@k3m5x2qa 1 2
style: Default
> Hello
";
        let document = SubtitleDocument::new(open_hss(FILE.as_bytes(), None).document);
        let mut session = DocumentSession::new(document, false);
        let written = |session: &DocumentSession| {
            let document = session.document();
            let saved = HssBinding::of(document).unwrap().encode(document).unwrap();
            String::from_utf8(saved.bytes).unwrap()
        };
        let mut values = script_properties(session.document());
        let untouched = ScriptPropertiesEdits::default();
        apply_script_properties(&mut session, &values, untouched, false).unwrap();
        assert_eq!(written(&session), FILE);

        values.play_res_x = 1920;
        let edits = ScriptPropertiesEdits {
            play_res_x: true,
            ..untouched
        };
        apply_script_properties(&mut session, &values, edits, false).unwrap();
        let file = written(&session);
        assert_eq!(file.replace("playres: 1920 1080\n", ""), FILE);
    }
}
