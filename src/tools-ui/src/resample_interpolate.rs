use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, ParentElement as _,
    Render, Styled as _, Subscription, Window, div, px,
};
use hikari_document::DocumentId;
use hikari_i18n::{FluentArgs, FluentValue};
use hikari_seams::ComparisonSnapshot;
use hikari_shell::{
    ActiveDocumentChanged, I18nHandle, WorkspaceEntity, active_theme, colour_to_rgba,
};
use hikari_tools::interpolate::{
    self, Options as InterpolateOptions, Plan as InterpolatePlan, Problem as InterpolateProblem,
};
use hikari_tools::perspective::{TextExtents, TextMeasure, TextMeasurePort};
use hikari_tools::resample::{
    Edges, ResampleOptions, change_resolution, fitting_edges, script_resolution,
};
use hikari_tools::script_resolution::Resolution;
use hikari_tools::subtitle_comparison::{ComparedDocument, SubtitleComparison};

pub const RESAMPLE_COMMAND_ID: &str = "GLOBAL_OPEN_SUBS_RESAMPLE";

#[derive(Clone, Debug)]
pub enum ResampleDialogEvent {
    Applied,
    Closed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolutionMismatchPrompt {
    pub visible: bool,
    pub video_resolution: Resolution,
    pub script_resolution: Resolution,
    pub chosen: String,
    pub dont_ask_visible: bool,
    pub set_layout_visible: bool,
}

impl ResolutionMismatchPrompt {
    pub fn for_mismatch(
        video_resolution: Resolution,
        script_resolution: Resolution,
    ) -> Option<Self> {
        if video_resolution == script_resolution
            || video_resolution.width <= 0
            || video_resolution.height <= 0
        {
            return None;
        }
        Some(Self {
            visible: true,
            video_resolution,
            script_resolution,
            chosen: "resample".to_owned(),
            dont_ask_visible: true,
            set_layout_visible: false,
        })
    }

    pub fn title(&self, cx: &App) -> String {
        cx.try_global::<I18nHandle>()
            .map(|h| h.0.read(cx).get("conversion-open-video").into_owned())
            .unwrap_or_default()
    }

    pub fn sizes_text(&self, cx: &App) -> String {
        cx.try_global::<I18nHandle>()
            .map(|h| {
                let mut args = FluentArgs::new();
                args.set("arg1", FluentValue::from(self.video_resolution.width));
                args.set("arg2", FluentValue::from(self.video_resolution.height));
                args.set("arg3", FluentValue::from(self.script_resolution.width));
                args.set("arg4", FluentValue::from(self.script_resolution.height));
                h.0.read(cx)
                    .format("conversion-video-the-subtitles-were-laid", &args)
            })
            .unwrap_or_default()
    }

    pub fn answer_label(&self, cx: &App) -> String {
        cx.try_global::<I18nHandle>()
            .map(|h| h.0.read(cx).get("conversion-resample").into_owned())
            .unwrap_or_default()
    }

    pub fn choices(&self) -> Vec<&'static str> {
        let same_aspect = i64::from(self.video_resolution.width)
            * i64::from(self.script_resolution.height)
            == i64::from(self.video_resolution.height) * i64::from(self.script_resolution.width);
        if same_aspect {
            vec!["resample", "keep", "sizeOnly"]
        } else {
            vec!["resample", "keep", "stretch", "sizeOnly"]
        }
    }

    pub fn answer(
        &mut self,
        choice: &str,
        workspace: &Entity<WorkspaceEntity>,
        cx: &mut App,
    ) -> bool {
        if !self.visible {
            return false;
        }
        self.chosen = choice.to_owned();
        if choice == "keep" {
            self.visible = false;
            return true;
        }
        let Some(session_entity) = workspace.read(cx).active_session_entity() else {
            return false;
        };
        let from = self.script_resolution;
        let to = self.video_resolution;
        let (resample, stretch) = match choice {
            "resample" => (true, false),
            "stretch" => (true, true),
            "sizeOnly" => (false, false),
            _ => return false,
        };
        let edges = if stretch {
            Edges::default()
        } else {
            fitting_edges(from, to, false)
        };
        let ok = session_entity.update(cx, |ent, cx| {
            ent.update_session(cx, |session| {
                let opts = ResampleOptions {
                    stretch,
                    edges,
                    ..ResampleOptions::default()
                };
                change_resolution(session, from, to, resample, opts).is_ok()
            })
        });
        if ok {
            self.visible = false;
        }
        ok
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ResampleAspectMode {
    #[default]
    Stretch,
    Letterbox,
    Crop,
    Custom,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MatrixChoice {
    pub value: String,
    pub text: String,
}

/// Interactive L3 GPUI Resample Subtitles dialog wrapping `hikari_tools::resample::change_resolution`
/// and auto-closing on active document switch.
pub struct ResampleDialogView {
    focus_handle: FocusHandle,
    workspace: Entity<WorkspaceEntity>,
    visible: bool,
    document_id: Option<DocumentId>,
    from: Resolution,
    to: Resolution,
    video_resolution: Option<Resolution>,
    source_matrix: String,
    has_3d_rotations: bool,
    resample: bool,
    aspect: ResampleAspectMode,
    edges: Edges,
    edges_expanded: bool,
    symmetric_edges: bool,
    matrix: String,
    adjust_rotations: bool,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ResampleDialogEvent> for ResampleDialogView {}

impl Focusable for ResampleDialogView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

struct FallbackTextMeasurePort;

impl TextMeasurePort for FallbackTextMeasurePort {
    fn measure(&mut self, style_fields: &[String], text: &str) -> Option<TextExtents> {
        let size = style_fields
            .get(2)
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|v| v.is_finite() && *v > 0.0)
            .unwrap_or(20.0);
        let chars = text.chars().count().max(1) as f64;
        Some(TextExtents {
            width: chars * size * 0.55,
            height: size * 1.15,
            descent: size * 0.22,
            extlead: 0.0,
        })
    }
}

impl ResampleDialogView {
    pub fn new(workspace: Entity<WorkspaceEntity>, cx: &mut Context<Self>) -> Self {
        let sub = cx.subscribe(&workspace, |this, _, event: &ActiveDocumentChanged, cx| {
            if this.visible && this.document_id != event.current {
                this.visible = false;
                this.document_id = None;
                cx.emit(ResampleDialogEvent::Closed);
                cx.notify();
            }
        });
        Self {
            focus_handle: cx.focus_handle(),
            workspace,
            visible: false,
            document_id: None,
            from: Resolution {
                width: 1920,
                height: 1080,
            },
            to: Resolution {
                width: 1920,
                height: 1080,
            },
            video_resolution: None,
            source_matrix: String::new(),
            has_3d_rotations: false,
            resample: true,
            aspect: ResampleAspectMode::Stretch,
            edges: Edges::default(),
            edges_expanded: false,
            symmetric_edges: true,
            matrix: String::new(),
            adjust_rotations: true,
            _subscriptions: vec![sub],
        }
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn from_resolution(&self) -> Resolution {
        self.from
    }

    pub fn to_resolution(&self) -> Resolution {
        self.to
    }

    pub fn aspect(&self) -> ResampleAspectMode {
        self.aspect
    }

    pub fn edges(&self) -> Edges {
        self.edges
    }

    pub fn edges_visible(&self) -> bool {
        self.aspect_section_visible()
    }

    pub fn edges_expanded(&self) -> bool {
        self.edges_expanded
    }

    pub fn set_edges_expanded(&mut self, expanded: bool, cx: &mut Context<Self>) {
        self.edges_expanded = expanded;
        cx.notify();
    }

    pub fn edge_bottom_enabled(&self) -> bool {
        !self.symmetric_edges
    }

    pub fn set_symmetric_edges(&mut self, symmetric: bool, cx: &mut Context<Self>) {
        self.symmetric_edges = symmetric;
        if symmetric {
            self.edges.right = self.edges.left;
            self.edges.bottom = self.edges.top;
        }
        cx.notify();
    }

    pub fn adjust_rotations_visible(&self) -> bool {
        self.has_3d_rotations
    }

    pub fn adjust_rotations(&self) -> bool {
        self.adjust_rotations
    }

    pub fn open(&mut self, cx: &mut Context<Self>) -> bool {
        let ws = self.workspace.read(cx);
        let Some(doc_id) = ws.active_document() else {
            return false;
        };
        let Some(session_entity) = ws.active_session_entity() else {
            return false;
        };
        let doc = session_entity.read(cx).document();
        let res = script_resolution(doc);
        self.from = res;
        self.to = res;
        self.source_matrix = doc
            .script_info(b"YCbCr Matrix")
            .map(|b| String::from_utf8_lossy(b).into_owned())
            .unwrap_or_default();
        self.has_3d_rotations = doc.lines().any(|l| {
            let t = l.text.as_slice();
            t.windows(4).any(|w| w == b"\\frx" || w == b"\\fry")
        });
        self.aspect = ResampleAspectMode::Stretch;
        self.edges = Edges::default();
        self.edges_expanded = false;
        self.symmetric_edges = true;
        self.matrix.clear();
        self.adjust_rotations = true;
        self.document_id = Some(doc_id);
        self.visible = true;
        cx.notify();
        true
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.visible = false;
        cx.emit(ResampleDialogEvent::Closed);
        cx.notify();
    }

    fn refresh_auto_edges(&mut self) {
        self.edges = match self.aspect {
            ResampleAspectMode::Stretch => Edges::default(),
            ResampleAspectMode::Letterbox => fitting_edges(self.from, self.to, false),
            ResampleAspectMode::Crop => fitting_edges(self.from, self.to, true),
            ResampleAspectMode::Custom => self.edges,
        };
    }

    pub fn set_target_resolution(&mut self, width: i32, height: i32, cx: &mut Context<Self>) {
        self.to = Resolution { width, height };
        self.refresh_auto_edges();
        cx.notify();
    }

    pub fn set_aspect(&mut self, aspect: ResampleAspectMode, cx: &mut Context<Self>) {
        self.aspect = aspect;
        self.refresh_auto_edges();
        cx.notify();
    }

    pub fn set_edge_top(&mut self, top: i32, cx: &mut Context<Self>) {
        self.aspect = ResampleAspectMode::Custom;
        self.edges.top = top;
        if self.symmetric_edges {
            self.edges.bottom = top;
        }
        cx.notify();
    }

    pub fn set_edge_left(&mut self, left: i32, cx: &mut Context<Self>) {
        self.aspect = ResampleAspectMode::Custom;
        self.edges.left = left;
        if self.symmetric_edges {
            self.edges.right = left;
        }
        cx.notify();
    }

    pub fn set_stretch(&mut self, stretch: bool, cx: &mut Context<Self>) {
        self.aspect = if stretch {
            ResampleAspectMode::Stretch
        } else {
            ResampleAspectMode::Letterbox
        };
        self.refresh_auto_edges();
        cx.notify();
    }

    pub fn set_crop(&mut self, crop: bool, cx: &mut Context<Self>) {
        self.aspect = if crop {
            ResampleAspectMode::Crop
        } else {
            ResampleAspectMode::Letterbox
        };
        self.refresh_auto_edges();
        cx.notify();
    }

    pub fn set_matrix(&mut self, matrix: impl Into<String>, cx: &mut Context<Self>) {
        self.matrix = matrix.into();
        cx.notify();
    }

    pub fn set_adjust_rotations(&mut self, adjust: bool, cx: &mut Context<Self>) {
        self.adjust_rotations = adjust;
        cx.notify();
    }

    pub fn aspect_hint(&self, cx: &App) -> String {
        let key = match self.aspect {
            ResampleAspectMode::Stretch => "conversion-text-keeps-its-proportions-positions",
            ResampleAspectMode::Letterbox | ResampleAspectMode::Crop => {
                "conversion-the-video-adds-bars-around"
            }
            ResampleAspectMode::Custom => "conversion-custom-edges-text-keeps-its",
        };
        cx.try_global::<I18nHandle>()
            .map(|h| h.0.read(cx).get(key).into_owned())
            .unwrap_or_default()
    }

    pub fn edges_summary(&self) -> String {
        let mut parts = Vec::new();
        if self.edges.left != 0 {
            parts.push(format!("Left {}", self.edges.left));
        }
        if self.edges.right != 0 {
            parts.push(format!("Right {}", self.edges.right));
        }
        if self.edges.top != 0 {
            parts.push(format!("Top {}", self.edges.top));
        }
        if self.edges.bottom != 0 {
            parts.push(format!("Bottom {}", self.edges.bottom));
        }
        parts.join(" · ")
    }

    pub fn matrix_choices(&self, cx: &App) -> Vec<MatrixChoice> {
        let keep_text = if self.source_matrix.is_empty() {
            cx.try_global::<I18nHandle>()
                .map(|h| h.0.read(cx).get("conversion-keep-as-is").into_owned())
                .unwrap_or_default()
        } else {
            let mut args = FluentArgs::new();
            args.set("arg1", FluentValue::from(self.source_matrix.as_str()));
            cx.try_global::<I18nHandle>()
                .map(|h| h.0.read(cx).format("conversion-keep", &args))
                .unwrap_or_default()
        };
        let mut out = vec![MatrixChoice {
            value: String::new(),
            text: keep_text,
        }];
        for name in [
            "TV.601", "PC.601", "TV.709", "PC.709", "TV.FCC", "PC.FCC", "TV.240M", "PC.240M",
        ] {
            if name != self.source_matrix {
                out.push(MatrixChoice {
                    value: name.to_owned(),
                    text: name.to_owned(),
                });
            }
        }
        out
    }

    pub fn set_video_resolution(
        &mut self,
        video_resolution: Option<Resolution>,
        cx: &mut Context<Self>,
    ) {
        self.video_resolution = video_resolution;
        cx.notify();
    }

    pub fn ok_enabled(&self) -> bool {
        self.to.width > 0 && self.to.height > 0 && (self.to != self.from || !self.matrix.is_empty())
    }

    pub fn target_from_video_enabled(&self) -> bool {
        self.video_resolution
            .is_some_and(|video| video.width > 0 && video.height > 0 && video != self.to)
    }

    pub fn target_from_subtitles_enabled(&self) -> bool {
        self.to != self.from
    }

    pub fn aspect_section_visible(&self) -> bool {
        i64::from(self.from.width) * i64::from(self.to.height)
            != i64::from(self.from.height) * i64::from(self.to.width)
    }

    pub fn apply(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(session_entity) = self.workspace.read(cx).active_session_entity() else {
            return false;
        };
        let actual_from = script_resolution(session_entity.read(cx).document());
        if actual_from != self.from {
            self.from = actual_from;
            self.refresh_auto_edges();
            cx.notify();
            return false;
        }
        let stretch = self.aspect == ResampleAspectMode::Stretch;
        let edges = match self.aspect {
            ResampleAspectMode::Stretch => Edges::default(),
            ResampleAspectMode::Letterbox => fitting_edges(self.from, self.to, false),
            ResampleAspectMode::Crop => fitting_edges(self.from, self.to, true),
            ResampleAspectMode::Custom => self.edges,
        };
        let from = self.from;
        let to = self.to;
        let resample = self.resample;
        let matrix = self.matrix.clone();
        let adjust_rotations = self.adjust_rotations;
        let ok = session_entity.update(cx, |ent, cx| {
            ent.update_session(cx, |session| {
                let mut measure_port = FallbackTextMeasurePort;
                let opts = ResampleOptions {
                    stretch,
                    edges,
                    matrix,
                    adjust_rotations,
                    measure: TextMeasure {
                        port: Some(&mut measure_port),
                        ..TextMeasure::default()
                    },
                    ..ResampleOptions::default()
                };
                change_resolution(session, from, to, resample, opts).is_ok()
            })
        });
        if ok {
            self.visible = false;
            cx.emit(ResampleDialogEvent::Applied);
            cx.notify();
        }
        ok
    }
}

impl Render for ResampleDialogView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = active_theme(cx).roles;
        let heading = cx
            .try_global::<I18nHandle>()
            .map(|h| {
                h.0.read(cx)
                    .get("conversion-resample-subtitles")
                    .into_owned()
            })
            .unwrap_or_default();
        div()
            .flex()
            .flex_col()
            .w_full()
            .p(px(12.0))
            .gap(px(8.0))
            .bg(colour_to_rgba(roles.background()))
            .text_color(colour_to_rgba(roles.text()))
            .child(div().child(format!(
                "{heading}: {}×{} → {}×{}",
                self.from.width, self.from.height, self.to.width, self.to.height
            )))
    }
}

/// Interactive L3 GPUI Interpolate Lines dialog wrapping `hikari_tools::interpolate`.
pub struct InterpolateDialogView {
    focus_handle: FocusHandle,
    workspace: Entity<WorkspaceEntity>,
    visible: bool,
    options: InterpolateOptions,
}

impl Focusable for InterpolateDialogView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl InterpolateDialogView {
    pub fn new(workspace: Entity<WorkspaceEntity>, cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            workspace,
            visible: false,
            options: InterpolateOptions::default(),
        }
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn open(&mut self, cx: &mut Context<Self>) {
        self.visible = true;
        cx.notify();
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.visible = false;
        cx.notify();
    }

    pub fn options_mut(&mut self) -> &mut InterpolateOptions {
        &mut self.options
    }

    pub fn preview(&self, cx: &App) -> Option<Result<InterpolatePlan, InterpolateProblem>> {
        let session_entity = self.workspace.read(cx).active_session_entity()?;
        let run = interpolate::selected_run(session_entity.read(cx).session(), None);
        Some(interpolate::plan(&run.lines, &self.options))
    }

    pub fn apply(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(session_entity) = self.workspace.read(cx).active_session_entity() else {
            return false;
        };
        let options = self.options.clone();
        let ok = session_entity.update(cx, |ent, cx| {
            ent.update_session(cx, |session| {
                let run = interpolate::selected_run(session, None);
                let Ok(plan) = interpolate::plan(&run.lines, &options) else {
                    return false;
                };
                interpolate::apply_plan(session, &run, &plan).is_ok()
            })
        });
        if ok {
            self.visible = false;
            cx.notify();
        }
        ok
    }
}

impl Render for InterpolateDialogView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = active_theme(cx).roles;
        let heading = cx
            .try_global::<I18nHandle>()
            .map(|h| {
                h.0.read(cx)
                    .get("interpolate-interpolate-across-lines")
                    .into_owned()
            })
            .unwrap_or_default();
        div()
            .flex()
            .flex_col()
            .w_full()
            .p(px(12.0))
            .gap(px(8.0))
            .bg(colour_to_rgba(roles.background()))
            .text_color(colour_to_rgba(roles.text()))
            .child(div().child(heading))
    }
}

/// Thin L3 coordinator publishing L0 `SubtitleComparison` results as read-only [`ComparisonSnapshot`]s
/// for L3 Grid / Comparison strip consumers.
#[derive(Default)]
pub struct ComparisonController {
    inner: SubtitleComparison,
}

impl ComparisonController {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn inner(&self) -> &SubtitleComparison {
        &self.inner
    }

    pub fn inner_mut(&mut self) -> &mut SubtitleComparison {
        &mut self.inner
    }

    pub fn compare_workspace_tabs(
        &mut self,
        workspace: &WorkspaceEntity,
        first_id: DocumentId,
        second_id: DocumentId,
        compare_by: i32,
        cx: &App,
    ) -> Option<(ComparisonSnapshot, ComparisonSnapshot)> {
        let first_session = workspace.session(first_id, cx)?;
        let second_session = workspace.session(second_id, cx)?;
        let first_doc = ComparedDocument {
            document: first_session.document(),
            selected: first_session.selection().selected.clone(),
            translation_mode: false,
        };
        let second_doc = ComparedDocument {
            document: second_session.document(),
            selected: second_session.selection().selected.clone(),
            translation_mode: false,
        };
        self.inner
            .compare(first_id.0, second_id.0, &first_doc, &second_doc, compare_by);
        let snap1 = self
            .inner
            .snapshot_for(first_id.0, first_session.document(), false);
        let snap2 = self
            .inner
            .snapshot_for(second_id.0, second_session.document(), false);
        Some((snap1, snap2))
    }
}
