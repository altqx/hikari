use gpui::{
    App, AppContext as _, Context, Div, Entity, EntityId, FocusHandle, Focusable as _,
    HighlightStyle, IntoElement, KeyDownEvent, Render, Subscription, Window, div, prelude::*, px,
};
use gpui_component::input::{
    Enter, Escape, IndentInline, InputEvent, OutdentInline, Redo, TextDecoration, TextareaState,
    Undo,
};
use hikari_a11y::ControlA11yExt;
use hikari_editor_core::editor_time_texts;
use hikari_editor_core::syntax::colour_runs;
use hikari_settings::{WindowId, ids};
use hikari_shell::controls::{Button, TextArea, body_text, mark_focused_as_tab};
use hikari_shell::{
    LocaleDirectionExt as _, SettingsHandle, TypingStep, VideoFullscreenControl,
    VideoFullscreenRequest, WorkspaceHandle, active_theme, colour_to_rgba, command_of_key,
    register_typing_history,
};
use hikari_theme::{ThemeMetrics, UiFont};

use crate::active_line::{ActiveLine, ShownText};
use crate::controller::VisualToolsController;
use crate::dialog_kit::InputsHome;
use crate::fullscreen_typesetting::{active_line_position, run, tip_with_key, translate_args};
use crate::host::session_entity;
use crate::rail::observe_visual_sources;
use crate::style_picker::StylePicker;
use crate::views::translate;
use crate::widgets::{BoundsCell, Palette, bounds_probe, tip_builder, tool_button};

const PREVIOUS_LINE: &str = "GLOBAL_PREVIOUS_LINE";
const NEXT_LINE: &str = "GLOBAL_NEXT_LINE";

fn line_button(
    id: &'static str,
    role: &str,
    label_ftl: &'static str,
    symbol: &str,
    window: &Window,
    cx: &App,
) -> gpui::Stateful<Div> {
    let label = translate(cx, label_ftl);
    let tip = tip_with_key(&label, symbol, "", cx);
    tool_button(id, role, 24.0, false, true, window, cx)
        .a11y_button(label)
        .tooltip(tip_builder(tip))
}

struct LineView {
    number: usize,
    times: String,
    style: String,
    editable: bool,
    has_style: bool,
}

fn on_one_line(text: &str, line_break: &str) -> String {
    text.replace("\r\n", "\n")
        .replace(['\r', '\n', '\u{2028}', '\u{2029}'], line_break)
}

fn line_break(shell: WindowId, cx: &App) -> &'static str {
    let soft = cx.try_global::<SettingsHandle>().is_some_and(|settings| {
        let settings = settings.0.read(cx);
        settings.boolean(ids::EDITOR_SOFT_LINE_BREAK, shell)
    });
    if soft { "\\n" } else { "\\N" }
}

fn same_length(before: impl Iterator<Item = char>, after: impl Iterator<Item = char>) -> usize {
    before
        .zip(after)
        .take_while(|(before, after)| before == after)
        .map(|(same, _)| same.len_utf8())
        .sum()
}

fn end_of_change(before: &str, after: &str) -> usize {
    let start = same_length(before.chars(), after.chars());
    let (before, rest) = (&before[start..], &after[start..]);
    after.len() - same_length(before.chars().rev(), rest.chars().rev())
}

pub(crate) struct LineBox {
    tools: Entity<VisualToolsController>,
    line: ActiveLine,
    subs: Option<Vec<Subscription>>,
    session: Option<(EntityId, Subscription)>,
    home: InputsHome,
    field: Option<(Entity<TextareaState>, Subscription)>,
    in_field: Option<(ShownText, String)>,
    style_button: BoundsCell,
    styles: Entity<StylePicker>,
}

impl LineBox {
    pub(crate) fn new(tools: Entity<VisualToolsController>, cx: &mut Context<Self>) -> Self {
        let shell = tools.read(cx).shell();
        let this = cx.weak_entity();
        register_typing_history(
            move |session, step, window, cx| {
                this.update(cx, |this, cx| {
                    session_entity(this.shell(cx), cx).as_ref() == Some(session)
                        && this.step_typing(step, window, cx)
                })
                .ok()
            },
            cx,
        );
        Self {
            tools,
            line: ActiveLine::new(shell),
            subs: None,
            session: None,
            home: InputsHome::default(),
            field: None,
            in_field: None,
            style_button: BoundsCell::default(),
            styles: cx.new(|_| StylePicker::new(shell)),
        }
    }

    fn shell(&self, cx: &App) -> WindowId {
        self.tools.read(cx).shell()
    }

    pub(crate) fn text_focus(&self, cx: &App) -> Option<FocusHandle> {
        let (field, _) = self.field.as_ref()?;
        Some(field.read(cx).focus_handle(cx))
    }

    fn observe_session(&mut self, cx: &mut Context<Self>) {
        let current = session_entity(self.shell(cx), cx);
        match (current, &self.session) {
            (Some(ent), Some((id, _))) if ent.entity_id() == *id => {}
            (Some(ent), _) => {
                let id = ent.entity_id();
                let sub = cx.observe(&ent, |_, _, cx| cx.notify());
                self.session = Some((id, sub));
            }
            (None, _) => self.session = None,
        }
    }

    fn line_view(&mut self, cx: &App) -> Option<LineView> {
        let shell = self.shell(cx);
        let session = session_entity(shell, cx)?;
        let (number, _) = active_line_position(shell, cx)?;
        let state = self.line.refresh(cx);
        let record = state.active_record(session.read(cx).session())?;
        let times = editor_time_texts(&record, state.format(), None);
        Some(LineView {
            number,
            times: if times.end.is_empty() {
                times.start
            } else {
                format!("{} – {}", times.start, times.end)
            },
            style: state.style().to_owned(),
            editable: state.editable(),
            has_style: state.ass_fields(),
        })
    }

    fn syntax_marks(&mut self, text: &str, cx: &App) -> Vec<TextDecoration> {
        let state = self.line.refresh(cx);
        if !state.show_tags() || !state.ass_fields() {
            return Vec::new();
        }
        let colours = active_theme(cx).content.syntax;
        colour_runs(text, state.text_state())
            .into_iter()
            .filter_map(|run| {
                let style = HighlightStyle {
                    color: Some(colours[run.role as usize]?.to_hsla()),
                    ..HighlightStyle::default()
                };
                Some(TextDecoration::new(run.start..run.end, style))
            })
            .collect()
    }

    fn step(&mut self, forward: bool, cx: &mut Context<Self>) {
        self.line
            .update(cx, |state, session| state.next_line(session, forward));
        cx.notify();
    }

    fn field(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<TextareaState> {
        if self.home.moves_to(window) {
            self.field = None;
        }
        let (field, _) = self.field.get_or_insert_with(|| {
            let field = cx.new(|cx| TextareaState::new(window, cx).auto_grow(1, 2));
            let typed =
                cx.subscribe_in(&field, window, |this, _, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.typed(window, cx);
                    }
                });
            (field, typed)
        });
        let field = field.clone();
        let Some((shown, text)) = self.line.text(cx) else {
            return field;
        };
        let composing = field.read(cx).is_composing();
        let given = Some((shown, text.clone()));
        if !(composing && self.in_field == given) {
            self.in_field = given;
            if composing || field.read(cx).value() != text.as_str() {
                let caret = text.floor_char_boundary(field.read(cx).cursor());
                Self::put(&field, text, caret, window, cx);
            }
        }
        let in_field = field.read(cx).value();
        let marks = self.syntax_marks(&in_field, cx);
        field.update(cx, |field, cx| field.set_decorations(marks, cx));
        field
    }

    fn put(
        field: &Entity<TextareaState>,
        text: String,
        caret: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        field.update(cx, |field, cx| {
            field.set_value(text, window, cx);
            field.set_selected_range(caret..caret, cx);
        });
    }

    fn typed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        let (Some(field), Some((shown, before))) = (
            self.field.as_ref().map(|(field, _)| field.clone()),
            self.line.text(cx),
        ) else {
            return;
        };
        if self.in_field.as_ref().map(|(given, _)| *given) != Some(shown) {
            return;
        }
        let typed = field.read(cx).value();
        let line_break = if self.line.refresh(cx).show_tags() {
            line_break(self.shell(cx), cx)
        } else {
            "\n"
        };
        let text = on_one_line(&typed, line_break);
        if text != typed.as_str() {
            let caret = on_one_line(&typed[..field.read(cx).cursor()], line_break).len();
            Self::put(&field, text.clone(), caret, window, cx);
        }
        if text != before {
            self.line.write(shown.role, &text, cx);
        }
    }

    fn step_typing(
        &mut self,
        step: TypingStep,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((_, before)) = self.line.text(cx) else {
            return false;
        };
        let stepped = self.line.update(cx, |state, session| match step {
            TypingStep::Undo => state.undo_typing(session),
            TypingStep::Redo => state.redo_typing(session),
        });
        if stepped != Some(true) {
            return false;
        }
        if let (Some((_, now)), Some((field, _))) = (self.line.text(cx), &self.field) {
            let caret = end_of_change(&before, &now);
            Self::put(field, now, caret, window, cx);
        }
        cx.notify();
        true
    }

    fn apply(&mut self, cx: &mut Context<Self>) {
        self.line
            .update(cx, |state, session| state.apply_changes(session));
        cx.notify();
    }

    fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.line.has_draft(cx) {
            self.line
                .update(cx, |state, session| state.discard(session));
            cx.notify();
        } else {
            VideoFullscreenControl::request(VideoFullscreenRequest::FocusPicture, Some(window), cx);
        }
    }

    fn with_line_keys(text_area: TextArea, cx: &mut Context<Self>) -> Div {
        div()
            .w_full()
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let command = command_of_key(&event.keystroke, window, cx);
                let forward = match command.as_deref() {
                    Some(PREVIOUS_LINE) => false,
                    Some(NEXT_LINE) => true,
                    _ => return,
                };
                cx.stop_propagation();
                this.step(forward, cx);
            }))
            .capture_action(cx.listener(|this, _: &Enter, _, cx| {
                cx.stop_propagation();
                this.apply(cx);
            }))
            .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                cx.stop_propagation();
                this.escape(window, cx);
            }))
            .capture_action(|_: &Undo, window, cx| {
                cx.stop_propagation();
                run("GLOBAL_UNDO", window, cx);
            })
            .capture_action(|_: &Redo, window, cx| {
                cx.stop_propagation();
                run("GLOBAL_REDO", window, cx);
            })
            .capture_action(|_: &IndentInline, window, cx| {
                cx.stop_propagation();
                window.focus_next(cx);
                mark_focused_as_tab(window, cx);
            })
            .capture_action(|_: &OutdentInline, window, cx| {
                cx.stop_propagation();
                window.focus_prev(cx);
                mark_focused_as_tab(window, cx);
            })
            .child(text_area)
    }
}

impl Render for LineBox {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.subs.is_none() {
            let mut subs = observe_visual_sources(&self.tools, cx);
            if let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
                subs.push(cx.observe(&ws, |_, _, cx| cx.notify()));
            }
            self.subs = Some(subs);
        }
        self.observe_session(cx);
        let p = Palette::of(cx);
        let line = self.line_view(cx);
        let mut focused = false;

        let mut column = div()
            .w_full()
            .px(px(12.0))
            .py(px(8.0))
            .flex()
            .flex_col()
            .gap(px(4.0));
        match line {
            None => {
                column = column.child(
                    div()
                        .text_color(p.muted)
                        .child(translate(cx, "video-no-line-at-this-time")),
                );
            }
            Some(line) => {
                let raised = p.raised;
                let button_at = self.style_button.clone();
                let styles = self.styles.clone();
                let style = Button::new("fullscreen-line-style", line.style.clone())
                    .flat()
                    .icon("styles")
                    .elide()
                    .disabled(!line.editable || !line.has_style)
                    .aria_label(translate_args(cx, "video-style", &[line.style.as_str()]))
                    .tooltip(translate(cx, "video-choose-the-line-s-style"))
                    .on_click(move |_, window, cx| {
                        let at = button_at.get();
                        styles.update(cx, |styles, cx| styles.open_for(at, window, cx));
                    });
                let top = div()
                    .w_full()
                    .flex()
                    .flex_row_for(p.dir)
                    .items_center()
                    .gap(px(4.0))
                    .child(
                        line_button(
                            "fullscreen-line-previous",
                            "chevron-up",
                            "hotkeys-previous-line",
                            PREVIOUS_LINE,
                            window,
                            cx,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.step(false, cx))),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .px(px(6.0))
                            .rounded(px(ThemeMetrics::RADIUS))
                            .bg(raised)
                            .child(line.number.to_string()),
                    )
                    .child(
                        line_button(
                            "fullscreen-line-next",
                            "chevron-down",
                            "hotkeys-next-line",
                            NEXT_LINE,
                            window,
                            cx,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.step(true, cx))),
                    )
                    .child(
                        div()
                            .ms_for(p.dir, px(8.0))
                            .flex_shrink(1.0)
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .font_family(hikari_theme::DEFAULT_MONO_FONT_FAMILY)
                            .text_color(p.muted)
                            .child(line.times.clone()),
                    )
                    .child(
                        div()
                            .relative()
                            .ms_for(p.dir, px(8.0))
                            .max_w(px(200.0))
                            .min_w_0()
                            .child(style)
                            .child(bounds_probe(self.style_button.clone(), None)),
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .flex_shrink(1.0)
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_color(p.muted)
                            .child(translate(cx, "video-enter-applies-esc-reverts")),
                    )
                    .child(
                        line_button(
                            "fullscreen-line-undo",
                            "undo",
                            "hotkeys-undo",
                            "GLOBAL_UNDO",
                            window,
                            cx,
                        )
                        .on_click(|_, window, cx| run("GLOBAL_UNDO", window, cx)),
                    )
                    .child(
                        line_button(
                            "fullscreen-line-redo",
                            "redo",
                            "hotkeys-redo",
                            "GLOBAL_REDO",
                            window,
                            cx,
                        )
                        .on_click(|_, window, cx| run("GLOBAL_REDO", window, cx)),
                    );

                let state = self.field(window, cx);
                focused = state.read(cx).focus_handle(cx).is_focused(window);
                let number = line.number.to_string();
                let text_area = TextArea::new("fullscreen-line-text", &state)
                    .aria_label(translate_args(cx, "video-line-text", &[number.as_str()]))
                    .read_only(!line.editable)
                    .line_height(UiFont::label_height(cx));
                let field = Self::with_line_keys(text_area, cx);
                column = column.child(top).child(field);
            }
        }
        div()
            .id("fullscreen-line-box")
            .relative()
            .text_align_for(p.dir)
            .w_full()
            .flex_shrink_0()
            .bg(p.panel)
            .text_color(p.text)
            .text_size(body_text(cx))
            .child(column)
            .child(self.styles.clone())
            .children(focused.then(|| {
                div()
                    .absolute()
                    .inset_0()
                    .border_1()
                    .border_color(colour_to_rgba(p.roles.focus()))
            }))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use gpui::{
        AppContext as _, ClipboardItem, Entity, EntityInputHandler as _, Focusable as _,
        TestAppContext, VisualTestContext,
    };
    use gpui_component::input::TextareaState;
    use hikari_ass::load_ass;
    use hikari_document::{DraftChange, Selection, SubtitleDocument};
    use hikari_settings::{Defaults, SettingValue, WindowId, ids};
    use hikari_shell::{
        DocumentSessionEntity, I18nEntity, I18nHandle, MediaSessionEntity, MediaSessionHandle,
        SettingsEntity, SettingsHandle, TypingStep, WorkspaceEntity, WorkspaceHandle,
        install_shell_globals, step_typing,
    };
    use hikari_subtitle::LineId;

    use super::LineBox;
    use crate::window_tools::visual_tools;

    struct Shown {
        line_box: Entity<LineBox>,
        session: Entity<DocumentSessionEntity>,
        lines: Vec<LineId>,
        cx: VisualTestContext,
    }

    impl Shown {
        fn new(head: &str, texts: &[&str], cx: &mut TestAppContext) -> Self {
            let mut script = format!(
                "[Script Info]\nScriptType: v4.00+\n{head}\n[Events]\n\
                 Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"
            );
            for text in texts {
                script += &format!("Dialogue: 0,0:00:00.00,0:00:02.00,Default,,0,0,0,,{text}\n");
            }
            let session = cx.update(|cx| {
                gpui_component::init(cx);
                install_shell_globals(cx);
                let i18n = cx.new(|_| I18nEntity::bundled());
                cx.set_global(I18nHandle(i18n));
                let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
                cx.set_global(SettingsHandle(settings));
                let media = cx.new(|_| MediaSessionEntity::new());
                cx.set_global(MediaSessionHandle(media));
                let workspace = cx.new(|_| WorkspaceEntity::new());
                cx.set_global(WorkspaceHandle(workspace.clone()));
                let document = SubtitleDocument::new(load_ass(script.as_bytes()).document);
                let id = workspace.update(cx, |ws, cx| ws.create_unsaved(document, cx));
                workspace.read(cx).session_entity(id).expect("session")
            });
            let window = cx.add_window(|_, cx| {
                let tools = visual_tools(WindowId(0), cx);
                LineBox::new(tools, cx)
            });
            let line_box = window.root(cx).expect("line box");
            let mut shown = Self {
                line_box,
                lines: session.read_with(cx, |s, _| s.document().lines().map(|l| l.id).collect()),
                session,
                cx: VisualTestContext::from_window(window.into(), cx),
            };
            shown.select(&[0]);
            let field = shown.field();
            shown.cx.update(|window, cx| {
                let focus = field.read(cx).focus_handle(cx);
                window.focus(&focus, cx);
            });
            shown
        }

        fn select(&mut self, rows: &[usize]) {
            let active = Some(self.lines[rows[0]]);
            let selection = Selection {
                active,
                anchor: active,
                extent: None,
                selected: rows.iter().map(|row| self.lines[*row]).collect(),
            };
            self.session
                .update(&mut self.cx, |s, cx| s.set_selection(selection, cx));
            self.cx.run_until_parked();
        }

        fn field(&self) -> Entity<TextareaState> {
            self.line_box.read_with(&self.cx, |line_box, _| {
                line_box.field.as_ref().expect("drawn field").0.clone()
            })
        }

        fn in_field(&self) -> String {
            self.field()
                .read_with(&self.cx, |field, _| field.value().to_string())
        }

        fn draft(&self) -> Option<String> {
            self.session.read_with(&self.cx, |s, _| {
                let text = s.draft_text()?.to_vec();
                Some(String::from_utf8(text).expect("text"))
            })
        }

        fn translations(&self) -> Vec<String> {
            self.session.read_with(&self.cx, |s, _| {
                let translation = |line: &hikari_subtitle::SharedLine| {
                    String::from_utf8(line.translation().to_vec()).expect("text")
                };
                s.document().lines().map(translation).collect()
            })
        }

        fn step_typing(&mut self, step: TypingStep) -> bool {
            let session = self.session.clone();
            let stepped = self
                .cx
                .update(|window, cx| step_typing(&session, step, window, cx));
            self.cx.run_until_parked();
            stepped
        }
    }

    #[gpui::test]
    fn a_translation_keeps_the_originals_tags_and_goes_to_the_lines_selected(
        cx: &mut TestAppContext,
    ) {
        let mut shown = Shown::new("TLMode: Yes\n", &["{\\an8}Hello"; 4], cx);
        shown.select(&[0, 1, 2]);
        shown.cx.simulate_input("Bonjour");
        assert_eq!(shown.in_field(), "Bonjour");
        shown.cx.simulate_keystrokes("enter");
        let bonjour = "{\\an8}Bonjour";
        assert_eq!(shown.translations(), [bonjour, bonjour, bonjour, ""]);

        for _ in 0..3 {
            shown
                .line_box
                .update(&mut shown.cx, |line_box, cx| line_box.step(true, cx));
            shown.cx.run_until_parked();
        }
        let selected = shown
            .session
            .read_with(&shown.cx, |s, _| s.selection().selected.clone());
        assert_eq!(selected, BTreeSet::from([shown.lines[3]]));
        shown.cx.simulate_input("Salut");
        shown.cx.simulate_keystrokes("enter");
        let salut = "{\\an8}Salut";
        assert_eq!(shown.translations(), [bonjour, bonjour, bonjour, salut]);
    }

    #[gpui::test]
    fn undo_goes_back_edit_by_edit_until_someone_else_changes_the_line(cx: &mut TestAppContext) {
        let mut shown = Shown::new("", &["Sign"], cx);
        shown.cx.simulate_keystrokes("end");
        shown.cx.simulate_input("!");
        shown
            .cx
            .write_to_clipboard(ClipboardItem::new_string("a\r\nb".to_owned()));
        shown.cx.simulate_keystrokes("ctrl-v");
        assert_eq!(shown.draft().as_deref(), Some("Sign!a\\Nb"));

        assert!(shown.step_typing(TypingStep::Undo));
        assert_eq!(shown.draft().as_deref(), Some("Sign!"));
        assert!(shown.step_typing(TypingStep::Undo));
        assert_eq!((shown.draft(), shown.in_field()), (None, "Sign".to_owned()));
        assert!(!shown.step_typing(TypingStep::Undo));
        assert!(shown.step_typing(TypingStep::Redo));
        assert_eq!(shown.in_field(), "Sign!");
        shown.cx.simulate_input("!!");
        assert!(shown.step_typing(TypingStep::Undo));
        shown.cx.simulate_input("?");
        assert_eq!(shown.in_field(), "Sign!!?");

        let line = shown.lines[0];
        let elsewhere = DraftChange {
            text: Some(b"Other".to_vec()),
            ..DraftChange::default()
        };
        shown
            .session
            .update(&mut shown.cx, |s, cx| s.edit_draft(line, &elsewhere, cx));
        shown.cx.run_until_parked();
        assert_eq!(shown.in_field(), "Other");
        assert!(!shown.step_typing(TypingStep::Undo));
        assert!(!shown.step_typing(TypingStep::Redo));
    }

    #[gpui::test]
    fn a_line_with_a_break_can_be_edited_while_its_tags_are_hidden(cx: &mut TestAppContext) {
        let mut shown = Shown::new("", &["{\\i1}Hello{\\i0}\\Nworld"], cx);
        shown.cx.update(|_, cx| {
            let settings = cx.global::<SettingsHandle>().0.clone();
            settings.update(cx, |settings, cx| {
                settings
                    .set(ids::EDITOR_HIDE_TAGS, SettingValue::Bool(true), cx)
                    .expect("hide tags");
            });
        });
        shown.select(&[0]);
        shown.cx.update(|window, _| window.refresh());
        shown.cx.run_until_parked();
        assert_eq!(shown.in_field(), "Hello\nworld");

        let field = shown.field();
        field.update(&mut shown.cx, |field, cx| {
            field.set_selected_range(8..8, cx)
        });
        shown.cx.simulate_input("x");
        let typed = "{\\i1}Hello{\\i0}\\Nwoxrld";
        assert_eq!(shown.draft().as_deref(), Some(typed));
        shown.cx.simulate_keystrokes("backspace backspace");
        let deleted = "{\\i1}Hello{\\i0}\\Nwrld";
        assert_eq!(shown.draft().as_deref(), Some(deleted));
        assert_eq!(shown.in_field(), "Hello\nwrld");
    }

    #[gpui::test]
    fn composed_text_stays_at_the_caret_and_never_moves_to_another_line(cx: &mut TestAppContext) {
        let mut shown = Shown::new("", &["ABCDEF", "Second"], cx);
        let field = shown.field();
        let compose = |shown: &mut Shown| {
            shown.cx.update(|window, cx| {
                field.update(cx, |field, cx| {
                    field.set_selected_range(3..3, cx);
                    field.replace_and_mark_text_in_range(None, "あ", None, window, cx);
                });
                window.refresh();
            });
            shown.cx.run_until_parked();
        };
        compose(&mut shown);
        assert_eq!(shown.in_field(), "ABCあDEF");
        shown.cx.update(|window, cx| {
            field.update(cx, |field, cx| {
                field.replace_text_in_range(None, "あ", window, cx);
            });
        });
        shown.cx.run_until_parked();
        assert_eq!(shown.draft().as_deref(), Some("ABCあDEF"));
        shown.cx.simulate_keystrokes("enter");

        compose(&mut shown);
        shown.select(&[1]);
        assert_eq!(
            (shown.draft(), shown.in_field()),
            (None, "Second".to_owned())
        );
    }
}
