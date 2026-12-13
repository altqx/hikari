use gpui::{
    App, Context, EventEmitter, FocusHandle, Focusable, IntoElement, ParentElement as _, Render,
    Styled as _, Subscription, Window, div, px,
};
use hikari_document::DocumentId;
use hikari_i18n::{FluentArgs, FluentValue, I18n};
use hikari_settings::WindowId;
use hikari_shell::{
    ActiveDocumentChanged, DocumentSessionEntity, I18nHandle, LayoutDirection, LocaleChanged,
    LocaleDirectionExt as _, SettingsEntity, WorkspaceEntity, active_theme, colour_to_rgba,
    panel_padding_px,
};
use hikari_tools::reading_limits::{ReadingLimits, script_reading_limits};
use hikari_tools::script_properties::{
    ScriptProperties, ScriptPropertiesEdits, apply_script_properties, script_properties,
};

pub const SCRIPT_PROPERTIES_COMMAND_ID: &str = "GLOBAL_OPEN_ASS_PROPERTIES";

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

/// Interactive L3 GPUI Script Properties dialog tracking per-field edits, per-file reading
/// limits, collapsible More section (`Synch Point` / `Update Details`), and auto-close on tab switch.
pub struct ScriptPropertiesDialogView {
    focus_handle: FocusHandle,
    workspace: gpui::Entity<WorkspaceEntity>,
    settings: gpui::Entity<SettingsEntity>,
    visible: bool,
    document_id: Option<DocumentId>,
    values: ScriptProperties,
    edits: ScriptPropertiesEdits,
    use_my_limits: bool,
    limits_draft: ReadingLimits,
    more_expanded: bool,
    link_resolutions: bool,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ScriptPropertiesEvent> for ScriptPropertiesDialogView {}

impl Focusable for ScriptPropertiesDialogView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl ScriptPropertiesDialogView {
    pub fn new(
        workspace: gpui::Entity<WorkspaceEntity>,
        settings: gpui::Entity<SettingsEntity>,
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
            subscriptions.push(cx.subscribe(&i18n, |_, _, _: &LocaleChanged, cx| {
                cx.notify();
            }));
        }
        Self {
            focus_handle: cx.focus_handle(),
            workspace,
            settings,
            visible: false,
            document_id: None,
            values: ScriptProperties::default(),
            edits: ScriptPropertiesEdits::default(),
            use_my_limits: true,
            limits_draft: ReadingLimits::default(),
            more_expanded: false,
            link_resolutions: false,
            _subscriptions: subscriptions,
        }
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
        self.values = props;
        self.edits = ScriptPropertiesEdits::default();
        self.document_id = Some(doc_id);
        self.visible = true;
        cx.notify();
        true
    }

    pub fn set_title(&mut self, title: &str, cx: &mut Context<Self>) {
        self.values.title = title.as_bytes().to_vec();
        self.edits.title = true;
        cx.notify();
    }

    pub fn set_translator(&mut self, translator: &str, cx: &mut Context<Self>) {
        self.values.original_translation = translator.as_bytes().to_vec();
        self.edits.original_translation = true;
        cx.notify();
    }

    pub fn set_synch_point(&mut self, synch_point: &str, cx: &mut Context<Self>) {
        self.values.synch_point = synch_point.as_bytes().to_vec();
        self.edits.synch_point = true;
        cx.notify();
    }

    pub fn set_update_details(&mut self, details: &str, cx: &mut Context<Self>) {
        self.values.update_details = details.as_bytes().to_vec();
        self.edits.update_details = true;
        cx.notify();
    }

    pub fn set_play_res_x(&mut self, width: i32, cx: &mut Context<Self>) {
        self.values.play_res_x = width;
        self.edits.play_res_x = true;
        cx.notify();
    }

    pub fn set_play_res_y(&mut self, height: i32, cx: &mut Context<Self>) {
        self.values.play_res_y = height;
        self.edits.play_res_y = true;
        cx.notify();
    }

    pub fn toggle_use_my_limits(&mut self, cx: &mut Context<Self>) {
        self.use_my_limits = !self.use_my_limits;
        self.values.reading_limits = if self.use_my_limits {
            None
        } else {
            Some(self.limits_draft)
        };
        self.edits.reading_limits = true;
        cx.notify();
    }

    pub fn set_cps_warning(&mut self, value: i32, cx: &mut Context<Self>) {
        self.limits_draft.cps_warning = value;
        if !self.use_my_limits {
            self.values.reading_limits = Some(self.limits_draft);
            self.edits.reading_limits = true;
        }
        cx.notify();
    }

    pub fn set_cps_error(&mut self, value: i32, cx: &mut Context<Self>) {
        self.limits_draft.cps_error = value;
        if !self.use_my_limits {
            self.values.reading_limits = Some(self.limits_draft);
            self.edits.reading_limits = true;
        }
        cx.notify();
    }

    pub fn set_line_length(&mut self, value: i32, cx: &mut Context<Self>) {
        self.limits_draft.line_length = value;
        if !self.use_my_limits {
            self.values.reading_limits = Some(self.limits_draft);
            self.edits.reading_limits = true;
        }
        cx.notify();
    }

    pub fn set_max_lines(&mut self, value: i32, cx: &mut Context<Self>) {
        self.limits_draft.max_lines = value;
        if !self.use_my_limits {
            self.values.reading_limits = Some(self.limits_draft);
            self.edits.reading_limits = true;
        }
        cx.notify();
    }

    fn target_session(&self, cx: &App) -> Option<gpui::Entity<DocumentSessionEntity>> {
        let ws = self.workspace.read(cx);
        self.document_id
            .and_then(|id| ws.session_entity(id))
            .or_else(|| ws.active_session_entity())
    }

    /// Commits only the edited fields in one undo step (`"Changing the subtitle header"`),
    /// preserving any external edits made to untouched header keys while the dialog was open.
    pub fn accept(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(session_entity) = self.target_session(cx) else {
            self.visible = false;
            cx.notify();
            return false;
        };
        let mut merged = script_properties(session_entity.read(cx).document());
        if self.edits.title {
            merged.title = self.values.title.clone();
        }
        if self.edits.original_script {
            merged.original_script = self.values.original_script.clone();
        }
        if self.edits.original_translation {
            merged.original_translation = self.values.original_translation.clone();
        }
        if self.edits.original_editing {
            merged.original_editing = self.values.original_editing.clone();
        }
        if self.edits.original_timing {
            merged.original_timing = self.values.original_timing.clone();
        }
        if self.edits.synch_point {
            merged.synch_point = self.values.synch_point.clone();
        }
        if self.edits.updated_by {
            merged.updated_by = self.values.updated_by.clone();
        }
        if self.edits.update_details {
            merged.update_details = self.values.update_details.clone();
        }
        if self.edits.play_res_x {
            merged.play_res_x = self.values.play_res_x;
        }
        if self.edits.play_res_y {
            merged.play_res_y = self.values.play_res_y;
        }
        if self.edits.layout_res_x {
            merged.layout_res_x = self.values.layout_res_x;
        }
        if self.edits.layout_res_y {
            merged.layout_res_y = self.values.layout_res_y;
        }
        if self.edits.reading_limits {
            merged.reading_limits = self.values.reading_limits;
        }

        let edits = self.edits;
        let link = self.link_resolutions;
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
}

impl Render for ScriptPropertiesDialogView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = active_theme(cx).roles;
        let (dir, heading, wrap_label, wrap_choices) = cx
            .try_global::<I18nHandle>()
            .map(|h| {
                let r = h.0.read(cx);
                (
                    r.direction(),
                    r.get("script-properties-script-properties").into_owned(),
                    r.get("script-properties-wrap-style").into_owned(),
                    wrap_style_labels(r.runtime()),
                )
            })
            .unwrap_or_else(|| {
                let fallback = I18n::bundled();
                (
                    LayoutDirection::Ltr,
                    fallback
                        .get("script-properties-script-properties")
                        .into_owned(),
                    fallback.get("script-properties-wrap-style").into_owned(),
                    wrap_style_labels(&fallback),
                )
            });
        let selected_wrap = usize::try_from(self.values.wrap_style)
            .ok()
            .and_then(|idx| wrap_choices.get(idx))
            .cloned()
            .unwrap_or_default();
        div()
            .flex()
            .flex_col()
            .w_full()
            .p(panel_padding_px())
            .gap(px(8.0))
            .bg(colour_to_rgba(roles.background()))
            .text_color(colour_to_rgba(roles.text()))
            .child(div().text_align_for(dir).child(format!(
                "{heading}: {} ({}×{})",
                self.title_text(),
                self.values.play_res_x,
                self.values.play_res_y
            )))
            .child(
                div()
                    .flex()
                    .flex_row_for(dir)
                    .gap(px(8.0))
                    .child(div().text_align_for(dir).child(wrap_label))
                    .child(div().text_align_for(dir).child(selected_wrap)),
            )
    }
}
