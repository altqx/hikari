use gpui::{
    AnyElement, App, AppContext as _, Context, Div, Entity, FontWeight, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Subscription, Window, accesskit, div,
    prelude::*, px,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_export::{ExportFormat, ExportOptions, TtmlProfile};
use hikari_i18n::{FluentArgs, FluentValue};
use hikari_shell::controls::{
    Button, CheckBox, ComboBox, FieldAlign, FieldError, ScrollBar, Segment, SegmentedButtons,
    TextField, with_tooltip,
};
use hikari_shell::{
    LocaleDirectionExt as _, TypeRole, UiFont, active_theme, colour_to_rgba, panel_padding_px,
    program_direction, run_line,
};
use hikari_text_encoding::reopen_encodings;

use super::before_export::text as t;
use super::plugin_formats::plugin_formats;
use super::srv3_table::Srv3Colours;
use super::{
    ExportForm, ExportLineScope, ExportQuestion, ExportQuestionKind, format_choice_label, fps_text,
    is_ttml_format, step_settings, video_fps,
};
use crate::qt_controls::{RADIUS, icon, mono_font_family, role_px};
use crate::shift_parts::{measure_width, rule_line};

const GAP: f32 = 12.0;
const SHORT_FIELD: f32 = 80.0;
const WIDEST_FORM: f32 = 560.0;
const FAR_RIGHT: f32 = 1_000_000.0;

pub(super) struct ExportWidgets {
    destination: Entity<InputState>,
    fps: Entity<InputState>,
    language: Entity<InputState>,
    _changes: [Subscription; 3],
}

impl ExportWidgets {
    fn new(window: &mut Window, cx: &mut Context<ExportForm>) -> Self {
        let destination = cx.new(|cx| InputState::new(window, cx));
        let fps = cx.new(|cx| InputState::new(window, cx));
        let language = cx.new(|cx| InputState::new(window, cx).placeholder("en"));
        type Take = fn(&mut ExportForm, String, &mut Context<ExportForm>);
        let fields: [(&Entity<InputState>, Take); 3] = [
            (&destination, |form, text, cx| {
                form.set_destination(text, cx)
            }),
            (&fps, |form, text, cx| form.set_fps_text(text, cx)),
            (&language, |form, text, cx| form.set_language(text, cx)),
        ];
        let changes = fields.map(|(field, take)| {
            cx.subscribe(field, move |form, field, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    let text = field.read(cx).value().to_string();
                    take(form, text, cx);
                }
            })
        });
        Self {
            destination,
            fps,
            language,
            _changes: changes,
        }
    }
}

pub(super) fn export_hint(text: impl Into<SharedString>, cx: &App) -> Div {
    let roles = active_theme(cx).roles;
    div()
        .w_full()
        .text_size(role_px(TypeRole::SMALL, cx))
        .line_height(UiFont::current(cx).role_line_height(TypeRole::SMALL))
        .text_color(colour_to_rgba(roles.muted()))
        .child(text.into())
}

fn field(label: impl Into<SharedString>, control: impl IntoElement, cx: &App) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(export_hint(label, cx))
        .child(control)
}

impl ExportForm {
    /// The width the form's controls have.
    pub(super) fn form_width(&self) -> f32 {
        (self.width.get() - 2.0 * f32::from(panel_padding_px())).min(WIDEST_FORM)
    }

    fn widgets(&mut self, window: &mut Window, cx: &mut Context<Self>) -> &ExportWidgets {
        self.widgets
            .get_or_insert_with(|| ExportWidgets::new(window, cx))
    }

    fn sync_text_widgets(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let w = self.widgets(window, cx);
        let (destination, fps, language) =
            (w.destination.clone(), w.fps.clone(), w.language.clone());
        if destination.read(cx).value().as_ref() != self.destination.as_str() {
            let path = self.destination.clone();
            destination.update(cx, |f, cx| {
                f.set_value(path, window, cx);
                f.set_scroll_offset(gpui::point(px(-FAR_RIGHT), px(0.0)), cx);
            });
        }
        for (field, text) in [(fps, &self.fps_text), (language, &self.language_text)] {
            if field.read(cx).value().as_ref() != text.as_str() {
                field.update(cx, |f, cx| f.set_value(text.clone(), window, cx));
            }
        }
    }

    /// Drops what belongs to the window the form was in before, such as open popovers.
    fn enter_window(&mut self, window: &mut Window) {
        let now = Some(window.window_handle());
        if self.shown_in != now {
            self.widgets = None;
            self.srv3_colours = Srv3Colours::default();
            self.close_settings();
            self.shown_in = now;
        }
    }

    fn options_column(&mut self, window: &mut Window, cx: &mut Context<Self>) -> gpui::Div {
        let weak = cx.entity().downgrade();
        let check =
            |id: &'static str, label: SharedString, on: bool, set: fn(&mut ExportOptions, bool)| {
                let weak = weak.clone();
                CheckBox::new(id, label)
                    .wrap()
                    .checked(on)
                    .on_toggle(move |on, _, cx| {
                        let _ = weak.update(cx, |this, cx| {
                            set(&mut this.options, on);
                            cx.notify();
                        });
                    })
            };
        let o = self.options.clone();
        let mut col = div()
            .debug_selector(|| "exportOptions".into())
            .flex()
            .flex_col()
            .gap(px(8.0));
        if self.plugin_format.is_some() {
            return col;
        }
        if self.srv3_styles_visible() {
            col = col.child(self.srv3_table(window, cx));
            if self.srv3_show_all_visible() {
                col = col.child(self.srv3_show_all_box(cx));
            }
        }
        match self.format {
            ExportFormat::Srt => {
                let mut args = FluentArgs::new();
                args.set("arg1", FluentValue::from("{\\an}"));
                let align =
                    crate::with_app_i18n(cx, |i| i.format("export-alignment-as-tags", &args));
                col = col
                    .child(check(
                        "exportSrtAlignment",
                        align.into(),
                        o.srt_alignment_tags,
                        |o, v| o.srt_alignment_tags = v,
                    ))
                    .child(check(
                        "exportSrtColour",
                        t("export-text-colours-as-font-tags", cx),
                        o.srt_font_colour,
                        |o, v| o.srt_font_colour = v,
                    ));
            }
            ExportFormat::WebVtt => {
                col = col
                    .child(check(
                        "exportVttPositions",
                        t("export-positions-and-alignment", cx),
                        o.vtt_positions,
                        |o, v| o.vtt_positions = v,
                    ))
                    .child(check(
                        "exportVttStyles",
                        t("export-styles-and-colours", cx),
                        o.vtt_styles,
                        |o, v| o.vtt_styles = v,
                    ))
                    .child(check(
                        "exportVttKaraoke",
                        t("export-karaoke-timing", cx),
                        o.vtt_karaoke,
                        |o, v| o.vtt_karaoke = v,
                    ));
            }
            ExportFormat::PlainText => {
                col = col
                    .child(check(
                        "exportTextTimes",
                        t("export-start-and-end-times", cx),
                        o.text_times,
                        |o, v| o.text_times = v,
                    ))
                    .child(check(
                        "exportTextActors",
                        t("export-actor-names", cx),
                        o.text_actors,
                        |o, v| o.text_actors = v,
                    ));
            }
            _ => {}
        }
        if is_ttml_format(self.format) {
            let netflix = o.ttml_profile == TtmlProfile::Netflix;
            col = col.child(check(
                "exportTtmlNetflix",
                t("export-netflix-timed-text-style", cx),
                netflix,
                |o, v| {
                    o.ttml_profile = if v {
                        TtmlProfile::Netflix
                    } else {
                        TtmlProfile::Generic
                    }
                },
            ));
            if !netflix {
                col = col.child(check(
                    "exportTtmlFrames",
                    t("export-times-in-frames", cx),
                    o.ttml_frames,
                    |o, v| o.ttml_frames = v,
                ));
            }
            let language = self.widgets(window, cx).language.clone();
            let language_label = t("export-language", cx);
            col = col.child(field(
                language_label.clone(),
                div()
                    .w(px(SHORT_FIELD))
                    .child(TextField::new("exportLanguage", &language).aria_label(language_label)),
                cx,
            ));
        }
        if self.merge_visible() {
            col = col.child(check(
                "exportMerge",
                t("export-merge-overlapping-lines-into-one", cx),
                o.merge_overlaps,
                |o, v| o.merge_overlaps = v,
            ));
        }
        if self.fps_visible() {
            let fps = self.widgets(window, cx).fps.clone();
            let fps_label = t("export-frame-rate", cx);
            let rate = div()
                .flex()
                .flex_row_for(program_direction(cx))
                .flex_wrap()
                .items_center()
                .gap(px(8.0))
                .child(
                    div().w(px(SHORT_FIELD)).child(
                        TextField::new("exportFps", &fps)
                            .align(FieldAlign::Right)
                            .filter(step_settings::rate_input)
                            .aria_label(fps_label.clone()),
                    ),
                )
                .child(export_hint(t("export-fps", cx), cx).w_auto())
                .children(video_fps(cx).map(|rate| {
                    Button::new("exportFpsFromVideo", t("export-use-video-frame-rate", cx))
                        .icon("fps-from-video")
                        .elide()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.set_fps_text(fps_text(rate), cx);
                        }))
                }));
            col = col.child(field(fps_label, rate, cx));
        }
        if is_ttml_format(self.format) && o.ttml_profile == TtmlProfile::Netflix {
            col = col.child(export_hint(
                t("export-text-stays-white-and-centred", cx),
                cx,
            ));
        }
        if self.format == ExportFormat::TMPlayer {
            col = col.child(export_hint(t("export-tmplayer-has-no-end-times", cx), cx));
        }
        if self.format == ExportFormat::Srv3 {
            col = col.child(export_hint(
                t("export-converted-as-ytsubconverter-1-6", cx),
                cx,
            ));
            if !self.srv3_rows.is_empty() {
                col = col.child(export_hint(
                    t("export-changed-options-are-saved-in", cx),
                    cx,
                ));
            }
        }
        col = col.children(self.ass_contents_rows(cx));
        if self.mux_visible() {
            col = col
                .child(
                    CheckBox::new("exportMux", t("export-mux-into-the-video", cx))
                        .wrap()
                        .checked(self.mux)
                        .on_toggle({
                            let weak = weak.clone();
                            move |on, _, cx| {
                                let _ = weak.update(cx, |this, cx| this.set_mux(on, cx));
                            }
                        }),
                )
                .child(export_hint(t("export-opens-mux-to-mkv-with", cx), cx));
        }
        if matches!(self.format, ExportFormat::Sbv | ExportFormat::PlainText) {
            col = col.child(export_hint(
                t("export-formatting-colours-and-positions-are", cx),
                cx,
            ));
        }
        col
    }

    fn progress_shown(&self) -> bool {
        self.running
            .as_ref()
            .is_some_and(|running| running.progress_shown)
    }

    /// What the run does now and how far it is, once it is known.
    pub(super) fn run_progress(&self, cx: &App) -> (String, Option<f32>) {
        let started = (self.running.as_ref()).and_then(|running| running.signals.started());
        let Some(step) = started else {
            let exporting = crate::with_app_i18n(cx, |i| i.get("export-exporting").into_owned());
            return (exporting, None);
        };
        let mut args = FluentArgs::new();
        args.set("arg1", FluentValue::from(step.name.as_str()));
        args.set("arg2", FluentValue::from(step.step as i64));
        args.set("arg3", FluentValue::from(step.count as i64));
        let doing = crate::with_app_i18n(cx, |i| i.format("export-before-export-step-of", &args));
        (doing, Some((step.step - 1) as f32 / step.count as f32))
    }

    fn running_row(&self, cx: &mut Context<Self>) -> Div {
        let roles = active_theme(cx).roles;
        let (doing, progress) = self.run_progress(cx);
        div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(
                div()
                    .flex()
                    .flex_row_for(program_direction(cx))
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        export_hint(doing, cx)
                            .flex_1()
                            .min_w_0()
                            .text_color(colour_to_rgba(roles.text())),
                    )
                    .when(self.plugin_format.is_none(), |row| {
                        row.child(
                            Button::new("exportStop", t("export-stop", cx))
                                .flat()
                                .on_click(cx.listener(|this, _, _, cx| this.stop_export(cx))),
                        )
                    }),
            )
            .child(run_line(Some(progress.unwrap_or_default()), cx))
    }

    fn format_box(&self, cx: &mut Context<Self>) -> ComboBox {
        let plugins = plugin_formats(cx);
        let names: Vec<SharedString> = (self.formats.iter())
            .map(|m| SharedString::from(format_choice_label(m, cx)))
            .chain(plugins.iter().map(|plugin| plugin.name.clone().into()))
            .collect();
        let choices: Vec<(String, String)> = (self.formats.iter())
            .map(|m| (m.id.to_owned(), m.extension.to_owned()))
            .chain(plugins.into_iter().map(|p| (p.id, p.extension)))
            .collect();
        let chosen = choices.iter().position(|(id, _)| id == self.format_id());
        let weak = cx.entity().downgrade();
        ComboBox::new("exportFormat", names, chosen)
            .aria_label(t("export-format", cx))
            .on_select(move |i, _, cx| {
                let _ = weak.update(cx, |this, cx| {
                    if let Some((id, extension)) = choices.get(i) {
                        this.switch_format(id, extension, cx);
                    }
                });
            })
    }

    fn encoding_box(&self, cx: &mut Context<Self>) -> ComboBox {
        let names = reopen_encodings().iter().map(|e| e.name.into()).collect();
        let weak = cx.entity().downgrade();
        ComboBox::new("exportEncoding", names, Some(self.encoding_index))
            .aria_label(t("export-encoding", cx))
            .on_select(move |i, _, cx| {
                let _ = weak.update(cx, |this, cx| this.set_encoding_index(i, cx));
            })
    }

    fn lines_choice(
        &self,
        (all, selected, shown): (usize, usize, usize),
        cx: &mut Context<Self>,
    ) -> SegmentedButtons {
        const SCOPES: [(ExportLineScope, &str); 3] = [
            (ExportLineScope::All, "export-all"),
            (ExportLineScope::Selected, "export-selected"),
            (ExportLineScope::Shown, "export-shown"),
        ];
        let segments = SCOPES.iter().zip([all, selected, shown]);
        let segments = segments.map(|((_, key), count)| {
            let mut args = FluentArgs::new();
            args.set("arg1", FluentValue::from(count as i64));
            Segment::new(crate::with_app_i18n(cx, |i| i.format(key, &args)))
        });
        let chosen = SCOPES.iter().position(|(id, _)| *id == self.line_scope);
        let weak = cx.entity().downgrade();
        SegmentedButtons::new(
            "exportLines",
            segments.collect(),
            chosen.unwrap_or_default(),
        )
        .aria_label(t("export-lines", cx))
        .wraps_labels()
        .on_activate(move |i, _, cx| {
            let _ = weak.update(cx, |this, cx| this.set_line_scope(SCOPES[i].0, cx));
        })
    }

    fn save_to(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let destination = self.widgets(window, cx).destination.clone();
        let label = t("export-save-to", cx);
        let small = role_px(TypeRole::SMALL, cx);
        div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(
                div()
                    .flex()
                    .flex_row_for(program_direction(cx))
                    .items_center()
                    .gap(px(8.0))
                    .child(export_hint(label.clone(), cx).flex_1().min_w_0())
                    .child(
                        Button::new("exportBrowse", t("export-browse", cx))
                            .flat()
                            .on_click(cx.listener(|this, _, _, cx| this.browse(cx))),
                    ),
            )
            .child(
                TextField::new("exportDestination", &destination)
                    .aria_label(label)
                    .font(mono_font_family(cx), small.into()),
            )
    }

    fn form(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let counts = self.count_lines(cx);
        if self.styles_changed && self.writes(ExportFormat::Srv3) {
            self.follow_styles(cx);
        }
        let version_counts = self.count_versions(counts, cx);
        div()
            .flex()
            .flex_col()
            .gap(px(GAP))
            .child(field(t("export-format", cx), self.format_box(cx), cx))
            .when(self.encoding_visible(), |form| {
                form.child(field(t("export-encoding", cx), self.encoding_box(cx), cx))
            })
            .child(field(
                t("export-lines", cx),
                self.lines_choice(counts, cx),
                cx,
            ))
            .child(self.save_to(window, cx))
            .when(self.versions_visible(), |form| {
                let versions = self.versions_column(version_counts, cx);
                form.child(field(t("export-versions", cx), versions, cx))
            })
            .when(self.plugin_format.is_none(), |form| {
                let options = self.options_column(window, cx);
                form.child(field(t("export-options", cx), options, cx))
                    .child(self.before_export_column(window, cx))
            })
    }

    fn question_bar(&self, question: &ExportQuestion, cx: &mut Context<Self>) -> AnyElement {
        let roles = active_theme(cx).roles;
        let dir = program_direction(cx);
        let (answer, label) = match question.kind {
            ExportQuestionKind::ReplaceExisting => ("replace", "export-replace-6b87991e"),
            ExportQuestionKind::UnencodableChars => ("write", "export-write-anyway"),
        };
        let button =
            |id: &'static str, label: &str, answer: &'static str, cx: &mut Context<Self>| {
                Button::new(id, t(label, cx)).on_click(cx.listener(move |this, _, window, cx| {
                    window.focus(&this.panel_focus, cx);
                    this.answer_question(answer, cx);
                }))
            };
        div()
            .id("exportQuestion")
            .debug_selector(|| "exportQuestion".into())
            .role(accesskit::Role::Alert)
            .aria_label(format!("{} {}", question.text, question.detail))
            .p(px(8.0))
            .rounded(px(RADIUS))
            .border_1()
            .border_color(colour_to_rgba(roles.line()))
            .bg(colour_to_rgba(roles.raised()))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .flex_row_for(dir)
                    .gap(px(8.0))
                    .child(icon("notice-warning", 16.0, roles.warning()))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(question.text.clone()),
                    ),
            )
            .when(!question.detail.is_empty(), |bar| {
                bar.child(export_hint(question.detail.clone(), cx))
            })
            .child(
                div()
                    .flex()
                    .flex_row_for(dir)
                    .flex_wrap()
                    .justify_end_for(dir)
                    .gap(px(8.0))
                    .child(button("exportAnswer", label, answer, cx).danger())
                    .child(
                        button("exportCancel", "export-cancel", "cancel", cx)
                            .track_focus(&self.question_focus),
                    ),
            )
            .into_any_element()
    }

    fn problem_rows(&self, cx: &mut Context<Self>) -> Option<Div> {
        let roles = active_theme(cx).roles;
        let dir = program_direction(cx);
        let buttons = || div().flex().flex_row_for(dir).flex_wrap().gap(px(4.0));
        let rows = div().flex().flex_col().gap(px(4.0));
        if self.write_failed {
            let details = self.details_shown.then(|| {
                export_hint(self.problem_details.clone(), cx).font_family(mono_font_family(cx))
            });
            let choose = Button::new("exportChooseFolder", t("export-choose-another-folder", cx))
                .flat()
                .on_click(cx.listener(|this, _, _, cx| this.browse(cx)));
            let show_details = Button::new("exportProblemDetails", t("export-details", cx))
                .flat()
                .checked(self.details_shown)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.details_shown = !this.details_shown;
                    cx.notify();
                }));
            return Some(
                rows.child(
                    div()
                        .flex()
                        .flex_row_for(dir)
                        .gap(px(8.0))
                        .child(icon("notice-warning", 16.0, roles.danger()))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_color(colour_to_rgba(roles.danger()))
                                .child(self.write_failed_text.clone()),
                        ),
                )
                .children(details)
                .child(buttons().child(choose).child(show_details)),
            );
        }
        if self.problem.is_empty() {
            return None;
        }
        let show = self.show_problems.then(|| {
            Button::new("exportShowProblems", t("hss-bar-show-problems", cx))
                .flat()
                .on_click(cx.listener(|this, _, _, cx| this.open_problems(cx)))
        });
        Some(
            rows.child(FieldError::new("exportProblem", self.problem.clone()))
                .children(show.map(|show| buttons().child(show))),
        )
    }

    fn footer(&self, cx: &mut Context<Self>) -> Div {
        let dir = program_direction(cx);
        let name = (self.workspace.read(cx)).tab_name(self.document_id, cx);
        let name = SharedString::from(name.unwrap_or_default());
        let full = match self.document_key.is_empty() {
            true => name.clone(),
            false => self.document_key.clone().into(),
        };
        let name = div()
            .id("exportDocument")
            .w_full()
            .truncate()
            .font_weight(FontWeight::SEMIBOLD)
            .child(name);
        let question = self.question.as_ref();
        let run = Button::new("exportRun", t("export-export", cx))
            .primary()
            .disabled(!self.run_enabled() || question.is_some())
            .on_click(cx.listener(|this, _, _, cx| this.run_export(cx)));
        let content = div()
            .p(panel_padding_px())
            .max_w(px(WIDEST_FORM + 2.0 * f32::from(panel_padding_px())))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .children(self.progress_shown().then(|| self.running_row(cx)))
            .children(
                self.stopped
                    .then(|| export_hint(t("export-stopped-nothing-was-written", cx), cx)),
            )
            .children(self.problem_rows(cx))
            .children(question.map(|question| self.question_bar(question, cx)))
            .child(with_tooltip(name, Some(full)))
            .child(
                div()
                    .flex()
                    .flex_row_for(dir)
                    .justify_end_for(dir)
                    .child(run),
            );
        div()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .child(rule_line(cx))
            .child(content)
    }
}

impl Render for ExportForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.enter_window(window);
        self.follow_document(cx);
        self.follow_video_rate(cx);
        self.sync_text_widgets(window, cx);
        if std::mem::take(&mut self.question_takes_focus)
            && self.question.is_some()
            && self.panel_focus.contains_focused(window, cx)
        {
            let focus = self.question_focus.clone();
            window.defer(cx, move |window, cx| window.focus(&focus, cx));
        }
        let form = self.form(window, cx);
        let form = if self.exporting() {
            div()
                .relative()
                .child(form.when(self.progress_shown(), |form| form.opacity(0.5)))
                .child(div().absolute().inset_0().occlude())
        } else {
            form
        };
        let report = self.reported.then(|| self.report_section(window, cx));
        let content = div()
            .p(panel_padding_px())
            .max_w(px(WIDEST_FORM + 2.0 * f32::from(panel_padding_px())))
            .flex()
            .flex_col()
            .gap(px(GAP))
            .child(form)
            .children(report);
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .text_align_for(program_direction(cx))
            .text_color(colour_to_rgba(active_theme(cx).roles.text()))
            .child(measure_width(&self.width, cx))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .child(
                        div()
                            .id("exportScroll")
                            .min_h_0()
                            .overflow_x_hidden()
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll)
                            .child(content),
                    )
                    .child(ScrollBar::vertical("exportScrollBar", &self.scroll).at_edge()),
            )
            .child(self.footer(cx))
    }
}
