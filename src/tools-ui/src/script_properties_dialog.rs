use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Subscription, Window, div, px, size,
};
use hikari_document::DocumentId;
use hikari_i18n::{FluentArgs, FluentValue, I18n};
use hikari_settings::WindowId;
use hikari_shell::controls::{Button, CheckBox};
use hikari_shell::{
    ActiveDocumentChanged, CommandError, DocumentSessionEntity, I18nHandle, LocaleChanged,
    MediaSessionHandle, SettingsEntity, SettingsHandle, WorkspaceEntity, WorkspaceHandle,
};
use hikari_tools::reading_limits::{ReadingLimits, script_reading_limits};
use hikari_tools::script_properties::{
    ScriptProperties, ScriptPropertiesEdits, apply_script_properties, matrix_names,
    script_properties,
};

use crate::dialog_window::{DialogLayout, DialogWindowSpec, open_dialog_window};
use crate::qt_controls::{
    ComboBox, ComboBoxEvent, FormSection, SpinBox, SpinBoxEvent, TextField, TextFieldEvent,
    form_row, form_row_no_label, label,
};
use crate::with_app_i18n;

pub const SCRIPT_PROPERTIES_COMMAND_ID: &str = "GLOBAL_OPEN_ASS_PROPERTIES";
const DIALOG_ID: &str = "scriptProperties";
const WIDTH: f32 = 521.0;
const COLLAPSED_HEIGHT: f32 = 844.0;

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
    texts: [Entity<TextField>; 8],
    numbers: [Entity<SpinBox>; 8],
    matrix: Entity<ComboBox>,
    wrap: Entity<ComboBox>,
    collisions: Entity<ComboBox>,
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
    widgets: Widgets,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ScriptPropertiesEvent> for ScriptPropertiesDialogView {}

impl Focusable for ScriptPropertiesDialogView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        if self.visible {
            self.widgets.texts[0].focus_handle(cx)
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
            subscriptions.push(cx.subscribe(&i18n, |this, _, _: &LocaleChanged, cx| {
                this.relabel_choices(cx);
                cx.notify();
            }));
        }
        let widgets = Self::build_widgets(&mut subscriptions, cx);
        let mut this = Self {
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
            widgets,
            _subscriptions: subscriptions,
        };
        this.relabel_choices(cx);
        this
    }

    fn build_widgets(subs: &mut Vec<Subscription>, cx: &mut Context<Self>) -> Widgets {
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
            let field = cx.new(TextField::new);
            subs.push(
                cx.subscribe(&field, move |this, field, event: &TextFieldEvent, cx| {
                    if *event == TextFieldEvent::Edited {
                        let text = field.read(cx).text().as_bytes().to_vec();
                        this.set_text(which, text, cx);
                    }
                }),
            );
            field
        });
        let numbers = [
            (Number::PlayResX, 0, 100_000),
            (Number::PlayResY, 0, 100_000),
            (Number::LayoutResX, 0, 100_000),
            (Number::LayoutResY, 0, 100_000),
            (Number::CpsWarning, 1, 100),
            (Number::CpsError, 1, 100),
            (Number::LineLength, 1, 1000),
            (Number::MaxLines, 1, 20),
        ]
        .map(|(which, min, max)| {
            let spin = cx.new(|cx| SpinBox::new(0, min, max, cx));
            subs.push(
                cx.subscribe(&spin, move |this, _, event: &SpinBoxEvent, cx| {
                    let SpinBoxEvent::ValueModified(value) = *event;
                    this.set_number(which, value as i32, cx);
                }),
            );
            spin
        });
        let matrix_items = matrix_names()
            .iter()
            .map(|n| SharedString::from(String::from_utf8_lossy(n).into_owned()))
            .collect();
        let matrix = cx.new(|cx| ComboBox::new(matrix_items, 0, cx));
        let wrap = cx.new(|cx| ComboBox::new(Vec::new(), 0, cx));
        let collisions = cx.new(|cx| ComboBox::new(Vec::new(), 0, cx));
        subs.push(cx.subscribe(&matrix, |this, _, event: &ComboBoxEvent, cx| {
            let ComboBoxEvent::Activated(index) = *event;
            this.values.matrix = index as i32;
            this.choice_edits.matrix = true;
            cx.notify();
        }));
        subs.push(cx.subscribe(&wrap, |this, _, event: &ComboBoxEvent, cx| {
            let ComboBoxEvent::Activated(index) = *event;
            this.values.wrap_style = index as i32;
            this.choice_edits.wrap_style = true;
            cx.notify();
        }));
        subs.push(
            cx.subscribe(&collisions, |this, _, event: &ComboBoxEvent, cx| {
                let ComboBoxEvent::Activated(index) = *event;
                this.values.reverse_collisions = index == 1;
                this.choice_edits.reverse_collisions = true;
                cx.notify();
            }),
        );
        Widgets {
            texts,
            numbers,
            matrix,
            wrap,
            collisions,
        }
    }

    fn relabel_choices(&mut self, cx: &mut Context<Self>) {
        let (wraps, normal, reversed) = with_app_i18n(cx, |i18n| {
            (
                wrap_style_labels(i18n),
                i18n.get("script-properties-normal").into_owned(),
                i18n.get("script-properties-reversed").into_owned(),
            )
        });
        let wrap_index = self.values.wrap_style.clamp(0, 3) as usize;
        let collision_index = usize::from(self.values.reverse_collisions);
        self.widgets.wrap.update(cx, |c, cx| {
            c.set_items(wraps.into_iter().map(Into::into).collect(), wrap_index, cx);
        });
        self.widgets.collisions.update(cx, |c, cx| {
            c.set_items(vec![normal.into(), reversed.into()], collision_index, cx);
        });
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
        self.load_widgets(cx);
        cx.notify();
        true
    }

    fn load_widgets(&mut self, cx: &mut Context<Self>) {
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
        for (field, text) in self.widgets.texts.iter().zip(texts) {
            field.update(cx, |f, cx| f.set_text(text, cx));
        }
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
        for (spin, value) in self.widgets.numbers.iter().zip(numbers) {
            spin.update(cx, |s, cx| s.set_value(i64::from(value), cx));
        }
        let matrix = usize::try_from(v.matrix).unwrap_or(0);
        self.widgets
            .matrix
            .update(cx, |c, cx| c.set_current(matrix, cx));
        self.relabel_choices(cx);
        self.sync_enabled(cx);
    }

    fn sync_enabled(&mut self, cx: &mut Context<Self>) {
        let layout = !self.link_resolutions;
        let limits = !self.use_my_limits;
        for (i, spin) in self.widgets.numbers.iter().enumerate() {
            let enabled = match i {
                2 | 3 => layout,
                4..=7 => limits,
                _ => true,
            };
            spin.update(cx, |s, cx| s.set_enabled(enabled, cx));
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

    fn use_video_size(&mut self, layout: bool, cx: &mut Context<Self>) {
        let Some((w, h)) = video_size(cx).or(self.video_size) else {
            return;
        };
        let (wi, hi, wn, hn) = if layout {
            (2, 3, Number::LayoutResX, Number::LayoutResY)
        } else {
            (0, 1, Number::PlayResX, Number::PlayResY)
        };
        self.widgets.numbers[wi].update(cx, |s, cx| s.set_value(i64::from(w), cx));
        self.widgets.numbers[hi].update(cx, |s, cx| s.set_value(i64::from(h), cx));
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
        let ok = session_entity.update(cx, |ent, cx| {
            ent.update_session(cx, |session| {
                apply_script_properties(session, &merged, edits, link).is_ok()
            })
        });
        self.visible = false;
        cx.emit(ScriptPropertiesEvent::Accepted);
        cx.notify();
        ok
    }

    pub fn reject(&mut self, cx: &mut Context<Self>) {
        self.visible = false;
        cx.emit(ScriptPropertiesEvent::Rejected);
        cx.notify();
    }

    fn size_row(
        &self,
        first: usize,
        layout: bool,
        from_video: String,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let enabled = (!layout || !self.link_resolutions) && self.video_size.is_some();
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .child(
                div()
                    .w(px(110.0))
                    .child(self.widgets.numbers[first].clone()),
            )
            .child(label("×"))
            .child(
                div()
                    .w(px(110.0))
                    .child(self.widgets.numbers[first + 1].clone()),
            )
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
                .on_click(cx.listener(move |this, _, _, cx| this.use_video_size(layout, cx))),
            )
    }
}

impl Render for ScriptPropertiesDialogView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.visible {
            window.defer(cx, |window, _| window.remove_window());
        }
        let t = |key: &str, cx: &App| with_app_i18n(cx, |i| i.get(key).into_owned());
        let title = t("script-properties-script-properties", cx);
        let w = &self.widgets;
        let credits = FormSection::new("propCreditsHeader", t("script-properties-credits", cx))
            .unruled()
            .child(form_row(
                t("script-properties-title", cx),
                w.texts[0].clone(),
                cx,
            ))
            .child(form_row(
                t("script-properties-author", cx),
                w.texts[1].clone(),
                cx,
            ))
            .child(form_row(
                t("script-properties-translator", cx),
                w.texts[2].clone(),
                cx,
            ))
            .child(form_row(
                t("script-properties-proofreading", cx),
                w.texts[3].clone(),
                cx,
            ))
            .child(form_row(
                t("script-properties-timer", cx),
                w.texts[4].clone(),
                cx,
            ))
            .child(form_row(
                t("script-properties-editing", cx),
                w.texts[5].clone(),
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
            .child(form_row(
                t("script-properties-synch-point", cx),
                w.texts[6].clone(),
                cx,
            ))
            .child(form_row(
                t("script-properties-update-details", cx),
                w.texts[7].clone(),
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
        .child(form_row_no_label(link_box))
        .child(form_row(
            t("script-properties-ycbcr-matrix", cx),
            div().w(px(200.0)).child(w.matrix.clone()),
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
                    div().flex_1().child(w.wrap.clone()),
                    cx,
                ))
                .child(form_row(
                    t("script-properties-colliding-lines", cx),
                    div().w(px(200.0)).child(w.collisions.clone()),
                    cx,
                ))
                .child(form_row_no_label(border_box))
                .render(cx);
        let use_mine = CheckBox::new(
            "propUseMyLimits",
            t("script-properties-use-my-settings", cx),
        )
        .checked(self.use_my_limits)
        .on_toggle(move |_, _, cx| {
            let _ = weak.update(cx, |this, cx| this.toggle_use_my_limits(cx));
        });
        let limit = |i: usize| div().w(px(110.0)).child(w.numbers[i].clone());
        let limits = FormSection::new(
            "propReadingLimitsHeader",
            t("script-properties-reading-limits", cx),
        )
        .child(form_row_no_label(use_mine))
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
            .on_click(cx.listener(|this, _, window, cx| {
                this.accept(cx);
                window.remove_window();
            }));
        let cancel = Button::new("scriptPropertiesCancel", t("script-properties-cancel", cx))
            .on_click(cx.listener(|this, _, window, cx| {
                this.reject(cx);
                window.remove_window();
            }));
        DialogLayout::new(WIDTH)
            .child(credits)
            .child(more)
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
                |this, window, cx| {
                    this.accept(cx);
                    window.remove_window();
                },
            )
    }
}

pub fn open_script_properties_window(
    opener: Option<&mut Window>,
    cx: &mut App,
) -> Result<bool, CommandError> {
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
    };
    Ok(open_dialog_window(spec, opener, cx, move |_, cx| {
        let mut view = ScriptPropertiesDialogView::new(workspace, settings, cx);
        view.open_for_active_document(cx);
        view
    }))
}
