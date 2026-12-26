use gpui::{
    App, AppContext as _, Context, Div, Entity, EventEmitter, FocusHandle, Focusable, FontWeight,
    Global, IntoElement, ParentElement as _, Pixels, Render, ScrollHandle, SharedString,
    Styled as _, Subscription, Window, div, px, size,
};
use hikari_document::DocumentId;
use hikari_i18n::{FluentArgs, FluentValue};
use hikari_shell::controls::{
    Button, CheckBox, ComboBox, Segment, SegmentedButtons, SpinBox, SpinBoxEvent,
};
use hikari_shell::{
    ActiveDocumentChanged, CommandError, I18nHandle, LayoutDirection, LocaleChanged,
    LocaleDirectionExt as _, MediaSessionChanged, MediaSessionHandle, TypeRole, UiFont,
    WorkspaceEntity, WorkspaceHandle, active_theme, colour_to_rgba, program_direction,
};
use hikari_tools::matrix_conversion::names_convertible_matrix;
use hikari_tools::resample::{Edges, ResampleOptions, fitting_edges, script_resolution};
use hikari_tools::script_properties::matrix_names;
use hikari_tools::script_resolution::Resolution;

use crate::dialog_window::{DialogLayout, DialogWindowSpec, open_dialog_window};
use crate::qt_controls::{FormSection, label, role_px, text_width};
use crate::resolution_change::change_resolution_with_notices;
use crate::with_app_i18n;

pub const RESAMPLE_COMMAND_ID: &str = "GLOBAL_OPEN_SUBS_RESAMPLE";
const DIALOG_ID: &str = "resample";
const WIDTH: f32 = 577.0;
const HINT_WIDTH: f32 = 200.0;
const HEIGHT: f32 = 298.0;

/// The YCbCr matrix that suits the open video's colours.
pub struct ResampleVideoMatrix(pub fn(&App) -> Option<String>);

impl Global for ResampleVideoMatrix {}

#[derive(Clone, Debug)]
pub enum ResampleDialogEvent {
    Applied,
    Closed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Aspect {
    Keep,
    Stretch,
    Letterbox,
    Crop,
    Custom,
}

const ASPECTS: [Aspect; 4] = [
    Aspect::Keep,
    Aspect::Stretch,
    Aspect::Letterbox,
    Aspect::Crop,
];

#[derive(Clone, Copy)]
enum Spin {
    SubsW,
    SubsH,
    TargetW,
    TargetH,
    Left,
    Right,
    Top,
    Bottom,
}

/// Resample Subtitles dialog matching qt-final `ResampleWindow.qml`.
pub struct ResampleDialogView {
    focus_handle: FocusHandle,
    scroll: ScrollHandle,
    workspace: Entity<WorkspaceEntity>,
    visible: bool,
    document_id: Option<DocumentId>,
    initial: Resolution,
    from: Resolution,
    to: Resolution,
    video_resolution: Option<Resolution>,
    aspect: Aspect,
    edges: Edges,
    same_on_both_sides: bool,
    edges_expanded: bool,
    written_matrix: String,
    video_matrix: Option<String>,
    matrix_items: Vec<SharedString>,
    matrix_values: Vec<String>,
    matrix_index: usize,
    adjust_rotations: bool,
    spins: [Entity<SpinBox>; 8],
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ResampleDialogEvent> for ResampleDialogView {}

impl Focusable for ResampleDialogView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        if self.visible {
            self.spins[2].focus_handle(cx)
        } else {
            self.focus_handle.clone()
        }
    }
}

fn video_resolution(cx: &App) -> Option<Resolution> {
    let media = cx.try_global::<MediaSessionHandle>()?;
    let video = media.0.read(cx).timeline().video()?;
    (video.width > 0 && video.height > 0).then_some(Resolution {
        width: video.width,
        height: video.height,
    })
}

fn video_matrix(cx: &App) -> Option<String> {
    let matrix = (cx.try_global::<ResampleVideoMatrix>()?.0)(cx)?;
    names_convertible_matrix(&matrix).then_some(matrix)
}

fn scale_text(v: f64) -> String {
    let rounded = (v * 1000.0).round() / 1000.0;
    let mut text = format!("{rounded}");
    if text.contains('.') {
        text = text.trim_end_matches('0').trim_end_matches('.').to_owned();
    }
    text
}

fn ratio_text(w: i32, h: i32) -> String {
    let (mut a, mut b) = (w.max(1), h.max(1));
    while b != 0 {
        (a, b) = (b, a % b);
    }
    if w / a <= 32 && h / a <= 32 {
        format!("{}:{}", w / a, h / a)
    } else {
        format!("{}:1", scale_text(f64::from(w) / f64::from(h.max(1))))
    }
}

impl ResampleDialogView {
    pub fn new(
        workspace: Entity<WorkspaceEntity>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut subscriptions =
            vec![
                cx.subscribe(&workspace, |this, _, event: &ActiveDocumentChanged, cx| {
                    if this.visible && this.document_id != event.current {
                        this.visible = false;
                        this.document_id = None;
                        cx.emit(ResampleDialogEvent::Closed);
                        cx.notify();
                    }
                }),
            ];
        if let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.clone()) {
            subscriptions.push(cx.subscribe(&i18n, |this, _, _: &LocaleChanged, cx| {
                this.refresh_matrix_items(cx);
                cx.notify();
            }));
        }
        if let Some(media) = cx.try_global::<MediaSessionHandle>().map(|h| h.0.clone()) {
            subscriptions.push(
                cx.subscribe(&media, |this, _, _: &MediaSessionChanged, cx| {
                    let video = video_resolution(cx);
                    if this.visible && this.video_resolution != video {
                        this.set_video_resolution(video, cx);
                    }
                }),
            );
        }
        let spins = [
            (Spin::SubsW, "conversion-subtitles-width", 100, 13_000),
            (Spin::SubsH, "conversion-subtitles-height", 100, 10_000),
            (Spin::TargetW, "conversion-target-width", 100, 13_000),
            (Spin::TargetH, "conversion-target-height", 100, 10_000),
            (Spin::Left, "conversion-left-edge", -10_000, 10_000),
            (Spin::Right, "conversion-right-edge", -10_000, 10_000),
            (Spin::Top, "conversion-top-edge", -10_000, 10_000),
            (Spin::Bottom, "conversion-bottom-edge", -10_000, 10_000),
        ]
        .map(|(which, name, min, max)| {
            let name = with_app_i18n(cx, |i| i.get(name).into_owned());
            let spin = cx.new(|cx| {
                let mut spin = SpinBox::new(min.max(0), min, max, window, cx);
                spin.set_aria_label(name, cx);
                spin
            });
            subscriptions.push(cx.subscribe_in(
                &spin,
                window,
                move |this, _, event: &SpinBoxEvent, window, cx| {
                    let SpinBoxEvent::Changed(v) = *event;
                    this.spin_changed(which, v as i32, window, cx);
                },
            ));
            spin
        });
        let default = Resolution {
            width: 1920,
            height: 1080,
        };
        Self {
            focus_handle: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            workspace,
            visible: false,
            document_id: None,
            initial: default,
            from: default,
            to: default,
            video_resolution: None,
            aspect: Aspect::Keep,
            edges: Edges::default(),
            same_on_both_sides: true,
            edges_expanded: false,
            written_matrix: String::new(),
            video_matrix: None,
            matrix_items: Vec::new(),
            matrix_values: vec![String::new()],
            matrix_index: 0,
            adjust_rotations: true,
            spins,
            _subscriptions: subscriptions,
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

    pub fn aspect(&self) -> Aspect {
        self.aspect
    }

    pub fn edges(&self) -> Edges {
        if self.shape_differs() {
            self.edges
        } else {
            Edges::default()
        }
    }

    fn set_spin(&mut self, which: Spin, value: i32, window: &mut Window, cx: &mut Context<Self>) {
        self.spins[which as usize]
            .update(cx, |s, cx| s.set_value_quiet(i64::from(value), window, cx));
    }

    fn load_spins(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let values = [
            self.from.width,
            self.from.height,
            self.to.width,
            self.to.height,
            self.edges.left,
            self.edges.right,
            self.edges.top,
            self.edges.bottom,
        ];
        for (spin, v) in self.spins.clone().iter().zip(values) {
            spin.update(cx, |s, cx| s.set_value_quiet(i64::from(v), window, cx));
        }
        self.sync_edge_enabled(cx);
    }

    fn sync_edge_enabled(&mut self, cx: &mut Context<Self>) {
        let free = !self.same_on_both_sides;
        for i in [Spin::Right as usize, Spin::Bottom as usize] {
            self.spins[i].update(cx, |s, cx| s.set_disabled(!free, cx));
        }
    }

    fn refresh_matrix_items(&mut self, cx: &mut Context<Self>) {
        let keep = self.written_matrix.clone();
        let video = self.video_matrix.clone().filter(|video| *video != keep);
        let (items, values) = with_app_i18n(cx, |i| {
            if keep.is_empty() {
                return (
                    vec![SharedString::from(
                        i.get("conversion-keep-as-is").into_owned(),
                    )],
                    vec![String::new()],
                );
            }
            let mut args = FluentArgs::new();
            args.set("arg1", FluentValue::from(keep.clone()));
            let mut items = vec![SharedString::from(i.format("conversion-keep", &args))];
            let mut values = vec![String::new()];
            if let Some(video) = &video {
                let mut args = FluentArgs::new();
                args.set("arg1", FluentValue::from(video.clone()));
                items.push(i.format("conversion-video", &args).into());
                values.push(video.clone());
            }
            for name in matrix_names() {
                let name = String::from_utf8_lossy(name).into_owned();
                let is_listed = name == keep || video.as_ref() == Some(&name);
                if !is_listed && names_convertible_matrix(&name) {
                    items.push(name.clone().into());
                    values.push(name);
                }
            }
            (items, values)
        });
        self.matrix_index = self.matrix_index.min(items.len().saturating_sub(1));
        self.matrix_items = items;
        self.matrix_values = values;
    }

    pub fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let ws = self.workspace.read(cx);
        let Some(doc_id) = ws.active_document() else {
            return false;
        };
        let Some(session_entity) = ws.active_session_entity() else {
            return false;
        };
        let doc = session_entity.read(cx).document();
        let res = script_resolution(doc);
        let written = doc
            .script_info(b"YCbCr Matrix")
            .map(|v| String::from_utf8_lossy(v).into_owned())
            .unwrap_or_default();
        self.written_matrix = if names_convertible_matrix(&written) {
            written
        } else {
            String::new()
        };
        self.video_resolution = video_resolution(cx);
        self.video_matrix = video_matrix(cx);
        self.initial = res;
        self.from = res;
        self.to = self.video_resolution.unwrap_or(res);
        self.aspect = Aspect::Keep;
        self.same_on_both_sides = true;
        self.edges_expanded = false;
        self.edges = Edges::default();
        self.matrix_index = 0;
        self.adjust_rotations = true;
        self.document_id = Some(doc_id);
        self.visible = true;
        self.refresh_matrix_items(cx);
        self.load_spins(window, cx);
        cx.notify();
        true
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.visible = false;
        cx.emit(ResampleDialogEvent::Closed);
        cx.notify();
    }

    fn spin_changed(
        &mut self,
        which: Spin,
        value: i32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match which {
            Spin::SubsW => self.from.width = value,
            Spin::SubsH => self.from.height = value,
            Spin::TargetW => self.to.width = value,
            Spin::TargetH => self.to.height = value,
            Spin::Left => self.edges.left = value,
            Spin::Right => self.edges.right = value,
            Spin::Top => self.edges.top = value,
            Spin::Bottom => self.edges.bottom = value,
        }
        match which {
            Spin::SubsW | Spin::SubsH | Spin::TargetW | Spin::TargetH => self.fit_edges(window, cx),
            _ => self.edge_edited(window, cx),
        }
        cx.notify();
    }

    fn set_edges(&mut self, edges: Edges, window: &mut Window, cx: &mut Context<Self>) {
        self.edges = edges;
        self.set_spin(Spin::Left, edges.left, window, cx);
        self.set_spin(Spin::Right, edges.right, window, cx);
        self.set_spin(Spin::Top, edges.top, window, cx);
        self.set_spin(Spin::Bottom, edges.bottom, window, cx);
    }

    fn fit_edges(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.aspect {
            Aspect::Letterbox | Aspect::Crop => {
                let edges = fitting_edges(self.from, self.to, self.aspect == Aspect::Crop);
                self.set_edges(edges, window, cx);
            }
            Aspect::Custom => {}
            Aspect::Keep | Aspect::Stretch => self.set_edges(Edges::default(), window, cx),
        }
    }

    fn edge_edited(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.same_on_both_sides {
            let mut edges = self.edges;
            edges.right = edges.left;
            edges.bottom = edges.top;
            self.set_edges(edges, window, cx);
        }
        self.aspect = Aspect::Custom;
    }

    pub fn set_target_resolution(
        &mut self,
        width: i32,
        height: i32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.to = Resolution { width, height };
        self.set_spin(Spin::TargetW, width, window, cx);
        self.set_spin(Spin::TargetH, height, window, cx);
        self.fit_edges(window, cx);
        cx.notify();
    }

    pub fn set_aspect(&mut self, aspect: Aspect, window: &mut Window, cx: &mut Context<Self>) {
        if self.aspect != aspect {
            self.aspect = aspect;
            self.fit_edges(window, cx);
        }
        cx.notify();
    }

    pub fn set_adjust_rotations(&mut self, adjust: bool, cx: &mut Context<Self>) {
        self.adjust_rotations = adjust;
        cx.notify();
    }

    pub fn set_video_resolution(
        &mut self,
        video_resolution: Option<Resolution>,
        cx: &mut Context<Self>,
    ) {
        self.video_resolution = video_resolution;
        cx.notify();
    }

    fn same(&self) -> bool {
        self.from == self.to
    }

    pub fn ok_enabled(&self) -> bool {
        !self.same()
    }

    fn aspect_changes(&self) -> bool {
        i64::from(self.to.width) * i64::from(self.from.height)
            != i64::from(self.to.height) * i64::from(self.from.width)
    }

    pub fn shape_differs(&self) -> bool {
        let sx = f64::from(self.to.width) / f64::from(self.from.width.max(1));
        let sy = f64::from(self.to.height) / f64::from(self.from.height.max(1));
        (sx / sy - 1.0).abs() >= 0.01
    }

    pub fn aspect_section_visible(&self) -> bool {
        self.shape_differs()
    }

    pub fn apply(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.same() {
            return false;
        }
        let Some(session_entity) = self.workspace.read(cx).active_session_entity() else {
            return false;
        };
        let actual = script_resolution(session_entity.read(cx).document());
        if actual != self.initial {
            let untouched = self.from == self.initial;
            self.initial = actual;
            if untouched {
                self.from = actual;
                self.set_spin(Spin::SubsW, actual.width, window, cx);
                self.set_spin(Spin::SubsH, actual.height, window, cx);
                self.fit_edges(window, cx);
                cx.notify();
                return false;
            }
        }
        let from = self.from;
        let to = self.to;
        let stretch = self.shape_differs() && self.aspect == Aspect::Stretch;
        let edges = self.edges();
        let matrix = self
            .matrix_values
            .get(self.matrix_index)
            .cloned()
            .unwrap_or_default();
        let adjust_rotations = self.adjust_rotations;
        let frame_height = cx
            .try_global::<MediaSessionHandle>()
            .and_then(|m| m.0.read(cx).timeline().video())
            .map_or(0, |v| v.height);
        let options = ResampleOptions {
            stretch,
            edges,
            matrix,
            adjust_rotations,
            frame_height,
            ..ResampleOptions::default()
        };
        let ok = change_resolution_with_notices(&session_entity, from, to, true, options, cx);
        if ok {
            self.visible = false;
            cx.emit(ResampleDialogEvent::Applied);
            cx.notify();
        }
        ok
    }

    fn copy_size_button(
        &self,
        id: &'static str,
        text: SharedString,
        target: (Spin, Spin),
        source: Option<Resolution>,
        cx: &mut Context<Self>,
    ) -> Button {
        let current = match target.0 {
            Spin::SubsW => self.from,
            _ => self.to,
        };
        let enabled = source.is_some_and(|s| s != current);
        let button = Button::new(id, text).disabled(!enabled);
        let Some(res) = source else {
            let why = with_app_i18n(cx, |i| i.get("conversion-no-video-is-open").into_owned());
            return button.tooltip(why.clone()).aria_description(why);
        };
        button.on_click(cx.listener(move |this, _, window, cx| {
            this.set_spin(target.0, res.width, window, cx);
            this.set_spin(target.1, res.height, window, cx);
            this.spin_changed(target.0, res.width, window, cx);
            this.spin_changed(target.1, res.height, window, cx);
        }))
    }
}

fn hint(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .flex()
        .flex_row_for(program_direction(cx))
        .child(hint_beside_label(text, cx))
}

/// A wrapping hint that asks for [`HINT_WIDTH`] in a row and takes the rest of it.
fn hint_beside_label(text: impl Into<SharedString>, cx: &App) -> Div {
    let roles = active_theme(cx).roles;
    div()
        .flex_1()
        .flex_basis(px(HINT_WIDTH))
        .min_w(px(0.0))
        .overflow_x_hidden()
        .text_size(role_px(TypeRole::SMALL, cx))
        .line_height(UiFont::current(cx).role_line_height(TypeRole::SMALL))
        .text_color(colour_to_rgba(roles.muted()))
        .child(text.into())
}

fn label_column<const N: usize>(
    labels: [&SharedString; N],
    window: &mut Window,
    cx: &mut App,
) -> Pixels {
    labels
        .map(|label| text_width(label, FontWeight::NORMAL, window, cx).ceil())
        .into_iter()
        .fold(px(0.0), Pixels::max)
}

fn row(
    width: Pixels,
    label_text: Option<SharedString>,
    content: impl IntoElement,
    dir: LayoutDirection,
) -> Div {
    div()
        .flex()
        .flex_row_for(dir)
        .items_center()
        .gap(px(12.0))
        .child(
            div()
                .w(width)
                .flex_none()
                .whitespace_nowrap()
                .children(label_text),
        )
        .child(content)
}

impl Render for ResampleDialogView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.visible {
            window.defer(cx, |window, _| window.remove_window());
        }
        let t = |key: &str, cx: &App| {
            SharedString::from(with_app_i18n(cx, |i| i.get(key).into_owned()))
        };
        let tf = |key: &str, args: &[(&str, String)], cx: &App| {
            let mut fa = FluentArgs::new();
            for (k, v) in args {
                fa.set(*k, FluentValue::from(v.clone()));
            }
            SharedString::from(with_app_i18n(cx, |i| i.format(key, &fa)))
        };
        let dir = program_direction(cx);
        let weak = cx.entity().downgrade();
        let spin = |i: Spin, this: &Self| div().w(px(120.0)).child(this.spins[i as usize].clone());
        let subs_source = Some(self.initial);
        let video_source = self.video_resolution;
        let subs_row = div()
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(6.0))
            .child(spin(Spin::SubsW, self))
            .child(label("×"))
            .child(spin(Spin::SubsH, self))
            .child(self.copy_size_button(
                "resampleSubsFromSubtitles",
                t("conversion-from-subtitles", cx),
                (Spin::SubsW, Spin::SubsH),
                subs_source,
                cx,
            ))
            .child(self.copy_size_button(
                "resampleSubsFromVideo",
                t("conversion-from-video", cx),
                (Spin::SubsW, Spin::SubsH),
                video_source,
                cx,
            ));
        let target_row = div()
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(6.0))
            .child(spin(Spin::TargetW, self))
            .child(label("×"))
            .child(spin(Spin::TargetH, self))
            .child(self.copy_size_button(
                "resampleTargetFromSubtitles",
                t("conversion-from-subtitles", cx),
                (Spin::TargetW, Spin::TargetH),
                subs_source,
                cx,
            ))
            .child(self.copy_size_button(
                "resampleTargetFromVideo",
                t("conversion-from-video", cx),
                (Spin::TargetW, Spin::TargetH),
                video_source,
                cx,
            ));
        let sx = f64::from(self.to.width) / f64::from(self.from.width.max(1));
        let sy = f64::from(self.to.height) / f64::from(self.from.height.max(1));
        let scale_hint = if self.same() {
            t("conversion-the-same-as-the-subtitles", cx)
        } else if !self.aspect_changes() {
            tf(
                "conversion-positions-sizes-and-margins-are",
                &[("arg1", scale_text(sx))],
                cx,
            )
        } else {
            tf(
                "conversion-scaled-by-across-and-down",
                &[("arg1", scale_text(sx)), ("arg2", scale_text(sy))],
                cx,
            )
        };
        let subs_label = t("conversion-subtitles", cx);
        let target_label = t("conversion-target", cx);
        let size_col = label_column([&subs_label, &target_label], window, cx);
        let sizes = div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(row(size_col, Some(subs_label), subs_row, dir))
            .child(row(
                size_col,
                None,
                hint_beside_label(t("conversion-the-resolution-the-lines-are", cx), cx),
                dir,
            ))
            .child(row(size_col, Some(target_label), target_row, dir))
            .child(row(size_col, None, hint_beside_label(scale_hint, cx), dir));

        let mut layout = DialogLayout::new(WIDTH)
            .fit_width()
            .scrolls(&self.scroll)
            .child(sizes);
        if self.shape_differs() {
            let aspect_index = ASPECTS.iter().position(|a| *a == self.aspect);
            let aspect_hint = t(
                match self.aspect {
                    Aspect::Keep => "conversion-text-keeps-its-proportions-positions",
                    Aspect::Stretch => "conversion-text-stretches-with-the-picture",
                    Aspect::Letterbox => "conversion-the-video-adds-bars-around",
                    Aspect::Crop => "conversion-the-video-cuts-off-the",
                    Aspect::Custom => "conversion-custom-edges-text-keeps-its",
                },
                cx,
            );
            let aspect =
                FormSection::new("resampleAspectSection", t("conversion-aspect-ratio", cx))
                    .child(
                        div().flex().flex_row_for(dir).child(
                            SegmentedButtons::new(
                                "resampleAspect",
                                [
                                    t("conversion-keep-it", cx),
                                    t("conversion-stretch", cx),
                                    t("conversion-letterbox", cx),
                                    t("conversion-crop", cx),
                                ]
                                .into_iter()
                                .map(Segment::new)
                                .collect(),
                                aspect_index.unwrap_or(usize::MAX),
                            )
                            .on_activate({
                                let weak = weak.clone();
                                move |i, window, cx| {
                                    let _ = weak.update(cx, |this, cx| {
                                        this.set_aspect(ASPECTS[i], window, cx)
                                    });
                                }
                            }),
                        ),
                    )
                    .child(hint(
                        tf(
                            "conversion-the-aspect-ratio-changes-from",
                            &[
                                ("arg1", ratio_text(self.from.width, self.from.height)),
                                ("arg2", ratio_text(self.to.width, self.to.height)),
                            ],
                            cx,
                        ),
                        cx,
                    ))
                    .child(hint(aspect_hint, cx))
                    .render(cx);
            let summary = with_app_i18n(cx, |i| {
                [
                    (self.edges.left, "conversion-left-2c2f8c5e"),
                    (self.edges.right, "conversion-right-9eceaffe"),
                    (self.edges.top, "conversion-top-633dc378"),
                    (self.edges.bottom, "conversion-bottom-e91ceaf6"),
                ]
                .into_iter()
                .filter(|(v, _)| *v != 0)
                .map(|(v, key)| {
                    let mut a = FluentArgs::new();
                    a.set("arg1", FluentValue::from(i64::from(v)));
                    i.format(key, &a)
                })
                .collect::<Vec<_>>()
                .join(" · ")
            });
            let muted = colour_to_rgba(active_theme(cx).roles.muted());
            let px_label = |cx: &App| div().text_color(muted).child(t("conversion-px", cx));
            let [left, right, top, bottom] = [
                "conversion-left-9e80019b",
                "conversion-right-53c69821",
                "conversion-top-7e49785a",
                "conversion-bottom-74892548",
            ]
            .map(|key| t(key, cx));
            let near_col = label_column([&left, &top], window, cx);
            let far_col = label_column([&right, &bottom], window, cx);
            let edge_row =
                |a: (SharedString, Spin), b: (SharedString, Spin), this: &Self, cx: &App| {
                    div()
                        .flex()
                        .flex_row_for(dir)
                        .items_center()
                        .gap(px(6.0))
                        .child(label(a.0).w(near_col))
                        .child(div().w(px(110.0)).child(this.spins[a.1 as usize].clone()))
                        .child(px_label(cx))
                        .child(label(b.0).ms_for(dir, px(12.0)).w(far_col))
                        .child(div().w(px(110.0)).child(this.spins[b.1 as usize].clone()))
                        .child(px_label(cx))
                };
            let edges = FormSection::new("resampleEdges", t("conversion-edges", cx))
                .expanded(self.edges_expanded)
                .summary(if self.edges_expanded {
                    String::new()
                } else {
                    summary
                })
                .on_toggle({
                    let weak = weak.clone();
                    move |on, _, cx| {
                        let _ = weak.update(cx, |this, cx| {
                            this.edges_expanded = on;
                            cx.notify();
                        });
                    }
                })
                .child(edge_row((left, Spin::Left), (right, Spin::Right), self, cx))
                .child(edge_row((top, Spin::Top), (bottom, Spin::Bottom), self, cx))
                .child(
                    div()
                        .h(px(28.0))
                        .flex()
                        .flex_row_for(dir)
                        .items_center()
                        .child(
                            CheckBox::new(
                                "resampleSameOnBothSides",
                                t("conversion-same-on-both-sides", cx),
                            )
                            .checked(self.same_on_both_sides)
                            .on_toggle({
                                let weak = weak.clone();
                                move |on, window, cx| {
                                    let _ = weak.update(cx, |this, cx| {
                                        this.same_on_both_sides = on;
                                        this.sync_edge_enabled(cx);
                                        if on {
                                            this.edge_edited(window, cx);
                                        }
                                        cx.notify();
                                    });
                                }
                            }),
                        ),
                )
                .child(hint(t("conversion-added-to-or-cut-from", cx), cx))
                .render(cx);
            layout = layout.child(aspect).child(edges);
        }
        let matrix_hint = if self.written_matrix.is_empty() {
            t("conversion-the-subtitles-have-no-ycbcr", cx)
        } else {
            t("conversion-colours-are-converted-so-that", cx)
        };
        let matrix_label = t("conversion-ycbcr-matrix", cx);
        let matrix_col = label_column([&matrix_label], window, cx);
        let matrix_w = self
            .matrix_items
            .iter()
            .map(|item| text_width(item, FontWeight::SEMIBOLD, window, cx))
            .fold(px(0.0), Pixels::max)
            .ceil()
            + px(34.0);
        let matrix = div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(row(
                matrix_col,
                Some(matrix_label.clone()),
                div().w(matrix_w.max(px(120.0))).child(
                    ComboBox::new(
                        "resampleMatrix",
                        self.matrix_items.clone(),
                        Some(self.matrix_index),
                    )
                    .aria_label(matrix_label)
                    .disabled(self.written_matrix.is_empty())
                    .on_select({
                        let weak = cx.entity().downgrade();
                        move |index, _, cx| {
                            let _ = weak.update(cx, |this, cx| {
                                this.matrix_index = index;
                                cx.notify();
                            });
                        }
                    }),
                ),
                dir,
            ))
            .child(row(
                matrix_col,
                None,
                hint_beside_label(matrix_hint, cx),
                dir,
            ));
        let rotations = div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(
                CheckBox::new(
                    "resampleAdjustRotations",
                    t("conversion-adjust-3d-rotations", cx),
                )
                .checked(self.adjust_rotations)
                .on_toggle({
                    let weak = weak.clone();
                    move |on, _, cx| {
                        let _ = weak.update(cx, |this, cx| this.set_adjust_rotations(on, cx));
                    }
                }),
            )
            .child(
                div()
                    .ps_for(dir, px(20.0))
                    .child(hint(t("conversion-rotated-lines-keep-their-shape", cx), cx)),
            );
        let ok = Button::new("resampleOk", t("conversion-resample", cx))
            .primary()
            .disabled(!self.ok_enabled())
            .on_click(cx.listener(|this, _, window, cx| {
                if this.apply(window, cx) {
                    window.remove_window();
                }
            }));
        let cancel = Button::new("resampleCancel", t("conversion-cancel", cx)).on_click(
            cx.listener(|this, _, window, cx| {
                this.close(cx);
                window.remove_window();
            }),
        );
        layout
            .child(matrix)
            .child(rotations)
            .button(ok)
            .button(cancel)
            .render(
                t("conversion-resample-subtitles", cx),
                window,
                cx,
                |this, window, cx| {
                    this.close(cx);
                    window.remove_window();
                },
                |this, window, cx| {
                    if this.ok_enabled() && this.apply(window, cx) {
                        window.remove_window();
                    }
                },
            )
    }
}

pub fn open_resample_window(opener: Option<&mut Window>, cx: &mut App) -> Result<(), CommandError> {
    let workspace = cx
        .try_global::<WorkspaceHandle>()
        .map(|h| h.0.clone())
        .ok_or_else(|| CommandError::Execution("workspace unavailable".into()))?;
    let title = with_app_i18n(cx, |i| i.get("conversion-resample-subtitles").into_owned());
    let spec = DialogWindowSpec {
        id: DIALOG_ID,
        title: title.into(),
        size: size(px(WIDTH), px(HEIGHT)),
        modal: true,
        resizable: false,
        flush: false,
        plain_initial_focus: false,
    };
    open_dialog_window(spec, opener, cx, move |window, cx| {
        let mut view = ResampleDialogView::new(workspace, window, cx);
        view.open(window, cx);
        view
    });
    Ok(())
}
