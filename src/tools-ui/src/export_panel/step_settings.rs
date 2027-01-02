use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui::{
    AnyElement, AnyView, App, AppContext as _, Context, Entity, FontWeight, IntoElement,
    ParentElement as _, Pixels, SharedString, Styled as _, Subscription, Window, div, prelude::*,
    px,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_shell::controls::{Button, CheckBox, ComboBox, FieldError, FieldInput, TextField};
use hikari_shell::{LocaleDirectionExt as _, program_direction};
use hikari_tools::export_steps::{
    ExportFilterError, ExportStep, ExportStepSettings, ExportStepValue, REMOVE_TAGS_STEP,
    TRANSFORM_FRAME_RATE_STEP, lua_step_parts,
};

use super::before_export::{SETTINGS_INSET, muted, text, text_1};
use super::{ExportForm, ExportScripts, ScriptSettingsRequest, fps_text, video_fps};
use crate::qt_controls::text_width;

const RATE_WIDTH: f32 = 80.0;
const ROW_GAP: f32 = 4.0;
const COLUMN_GAP: f32 = 12.0;
const MOST_COLUMNS: usize = 3;
const PROBLEM_HEIGHT: f32 = 132.0;

const SCOPES: [(&str, &str); 3] = [
    ("all", "tags-all-blocks"),
    ("start", "tags-start-block"),
    ("inline", "tags-inline-blocks"),
];

const TAG_KINDS: [&str; 22] = [
    "tags-colour",
    "tags-alpha",
    "tags-border",
    "tags-shadow",
    "tags-blur",
    "tags-font",
    "tags-scale",
    "tags-spacing",
    "tags-rotation",
    "tags-shear",
    "tags-bold-italic-underline-strikeout",
    "tags-position",
    "tags-origin",
    "tags-alignment",
    "tags-clip",
    "tags-fade",
    "tags-transforms",
    "tags-karaoke",
    "tags-reset",
    "tags-wrap-style",
    "tags-drawing",
    "tags-other-tags",
];

pub(super) const CLEANUPS: [(&str, &str); 5] = [
    ("removeComments", "tags-remove-comments"),
    ("mergeBlocks", "tags-merge-adjacent-tag-blocks"),
    ("dropRedundant", "tags-drop-overridden-tags"),
    ("cleanTags", "tags-clean-tags-rules"),
    ("deleteEmptyLines", "tags-delete-lines-left-empty"),
];

pub(super) fn flag(settings: &ExportStepSettings, key: &str) -> bool {
    settings.get(key) == Some(&ExportStepValue::Bool(true))
}

pub(super) fn words<'a>(settings: &'a ExportStepSettings, key: &str) -> Option<&'a str> {
    match settings.get(key) {
        Some(ExportStepValue::Text(text)) => Some(text),
        _ => None,
    }
}

pub(super) fn number(settings: &ExportStepSettings, key: &str) -> f64 {
    match settings.get(key) {
        Some(ExportStepValue::Float(number)) => *number,
        Some(ExportStepValue::Int(number)) => *number as f64,
        _ => 0.0,
    }
}

pub(super) fn tag_kinds(settings: &ExportStepSettings) -> Vec<usize> {
    (words(settings, "families").unwrap_or_default().split(','))
        .filter_map(|kind| kind.parse().ok())
        .collect()
}

pub(super) fn is_constant(settings: &ExportStepSettings) -> bool {
    words(settings, "output") == Some("constant")
}

pub(super) fn rate_input(typed: &str) -> FieldInput {
    let (whole, part) = typed.split_once(['.', ',']).unwrap_or((typed, ""));
    let digits = |text: &str, most: usize| {
        text.len() <= most && text.bytes().all(|byte| byte.is_ascii_digit())
    };
    if digits(whole, 4) && digits(part, 6) {
        FieldInput::Acceptable
    } else {
        FieldInput::Invalid
    }
}

pub(super) struct RateFields {
    input: Entity<InputState>,
    output: Entity<InputState>,
    _changes: [Subscription; 2],
}

pub(super) enum ScriptSettings {
    Asked,
    Problem(SharedString),
    Shown(AnyView),
}

struct StopOnDrop(Arc<AtomicBool>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

pub(super) struct ScriptQuestion {
    id: String,
    number: u64,
    shown: ScriptSettings,
    _stop: StopOnDrop,
}

impl ExportForm {
    pub(super) fn close_settings(&mut self) {
        self.before_export.settings_open = None;
        self.steps_ui.script = None;
        self.steps_ui.rates = None;
        self.steps_ui.popover = None;
    }

    pub(super) fn toggle_settings(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.steps_ui.script = None;
        self.steps_ui.rates = None;
        let opened = self.before_export.settings_open != Some(index);
        self.before_export.settings_open = opened.then_some(index);
        if opened {
            self.fill_settings(index, window, cx);
        }
        cx.notify();
    }

    pub(super) fn fill_settings(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(step) = self.before_export.steps.get(index).cloned() else {
            return;
        };
        if step.id == TRANSFORM_FRAME_RATE_STEP {
            let (input, input_changes) = rate_field(&step, "input", window, cx);
            let (output, output_changes) = rate_field(&step, "outputFps", window, cx);
            self.steps_ui.rates = Some(RateFields {
                input,
                output,
                _changes: [input_changes, output_changes],
            });
        } else if lua_step_parts(&step.id).is_some() && !self.is_asking(&step.id) {
            self.ask_script(&step.id, cx);
        }
    }

    fn is_asking(&self, id: &str) -> bool {
        (self.steps_ui.script.as_ref()).is_some_and(|question| {
            question.id == id && matches!(question.shown, ScriptSettings::Asked)
        })
    }

    fn script_question(&mut self, number: u64) -> Option<&mut ScriptQuestion> {
        (self.steps_ui.script.as_mut()).filter(|question| question.number == number)
    }

    fn settings_asked_for(&self, number: u64) -> Option<ExportStepSettings> {
        let question = (self.steps_ui.script.as_ref()).filter(|q| q.number == number)?;
        let step = (self.before_export.steps.iter()).find(|step| step.id == question.id)?;
        Some(step.settings.clone())
    }

    fn ask_script(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some((script_file, filter_name)) = lua_step_parts(id) else {
            return;
        };
        let busy = ScriptSettings::Problem(text("export-the-script-is-busy-or", cx));
        let ask = cx.try_global::<ExportScripts>().map(|s| s.ask_settings);
        let asked = ask.zip(self.target_session(cx));
        let cancel = Arc::new(AtomicBool::new(false));
        self.steps_ui.asked += 1;
        let number = self.steps_ui.asked;
        let question = |shown| ScriptQuestion {
            id: id.to_owned(),
            number,
            shown,
            _stop: StopOnDrop(Arc::clone(&cancel)),
        };
        let Some((ask, session)) = asked else {
            self.steps_ui.script = Some(question(busy));
            return;
        };
        self.steps_ui.script = Some(question(ScriptSettings::Asked));
        let view = cx.entity().downgrade();
        let (changed, ready) = (view.clone(), view.clone());
        let request = ScriptSettingsRequest {
            script_file: script_file.to_owned(),
            filter_name: filter_name.to_owned(),
            document: session.read(cx).document().clone(),
            cancel,
            settings: Box::new(move |cx| view.upgrade()?.read(cx).settings_asked_for(number)),
            on_change: Rc::new(move |settings, cx| {
                let _ = changed.update(cx, |this, cx| {
                    if let Some(id) = this
                        .script_question(number)
                        .map(|question| question.id.clone())
                    {
                        this.before_export.set_settings(&id, settings);
                        cx.notify();
                    }
                });
            }),
            on_ready: Box::new(move |answer, cx| {
                let _ = ready.update(cx, |this, cx| {
                    if let Some(question) = this.script_question(number) {
                        question.shown = match answer {
                            Ok(view) => ScriptSettings::Shown(view),
                            Err(ExportFilterError::ScriptError(why)) => {
                                ScriptSettings::Problem(why.into())
                            }
                            Err(_) => busy,
                        };
                        cx.notify();
                    }
                });
            }),
        };
        cx.defer(move |cx| ask(request, cx));
    }

    pub(super) fn step_settings(
        &self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let step = self.before_export.steps.get(index)?;
        match step.id.as_str() {
            REMOVE_TAGS_STEP => Some(self.remove_tags_settings(index, step, window, cx)),
            TRANSFORM_FRAME_RATE_STEP => self.frame_rate_settings(index, step, cx),
            _ => Some(self.script_settings(step, cx)),
        }
    }

    fn change_setting(
        &mut self,
        index: usize,
        key: &str,
        value: ExportStepValue,
        cx: &mut Context<Self>,
    ) {
        self.before_export.set_setting(index, key, value);
        cx.notify();
    }

    fn setting_box(
        &self,
        index: usize,
        step: &ExportStep,
        (key, label): (&'static str, &'static str),
        cx: &mut Context<Self>,
    ) -> CheckBox {
        let view = cx.entity().downgrade();
        CheckBox::new(key, text(label, cx))
            .wrap()
            .checked(flag(&step.settings, key))
            .on_toggle(move |on, _, cx| {
                let _ = view.update(cx, |this, cx| {
                    this.change_setting(index, key, ExportStepValue::Bool(on), cx);
                });
            })
    }

    fn remove_tags_settings(
        &self,
        index: usize,
        step: &ExportStep,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let dir = program_direction(cx);
        let scope = words(&step.settings, "scope").unwrap_or("all");
        let scope = SCOPES.iter().position(|(id, _)| *id == scope).unwrap_or(0);
        let scopes = SCOPES.map(|(_, label)| text(label, cx)).to_vec();
        let view = cx.entity().downgrade();
        let blocks = text("tags-blocks", cx);
        let scope_width = (scopes.iter())
            .map(|scope| text_width(scope, FontWeight::NORMAL, window, cx).ceil())
            .fold(px(0.0), Pixels::max)
            + px(ComboBox::TEXT_MARGINS);
        let scope_box = ComboBox::new("scope", scopes, Some(scope))
            .aria_label(blocks.clone())
            .on_select(move |chosen, _, cx| {
                let _ = view.update(cx, |this, cx| {
                    let scope = ExportStepValue::Text(SCOPES[chosen].0.to_owned());
                    this.change_setting(index, "scope", scope, cx);
                });
            });

        let chosen = tag_kinds(&step.settings);
        let names = TAG_KINDS.map(|key| text(key, cx));
        let box_width = CheckBox::natural_width(&SharedString::default(), window);
        let widest = names
            .iter()
            .map(|name| {
                box_width + f32::from(text_width(name, FontWeight::NORMAL, window, cx)).ceil()
            })
            .fold(1.0, f32::max);
        let room = self.form_width() - 2.0 * (SETTINGS_INSET + 1.0) + COLUMN_GAP;
        let columns = ((room / (widest + COLUMN_GAP)) as usize).clamp(1, MOST_COLUMNS);
        let kinds: Vec<_> = (names.into_iter().enumerate())
            .map(|(kind, name)| {
                let view = cx.entity().downgrade();
                let chosen = chosen.clone();
                let kind_box = CheckBox::new(kind, name)
                    .checked(chosen.contains(&kind))
                    .on_toggle(move |on, _, cx| {
                        let mut next = chosen.clone();
                        next.retain(|other| *other != kind);
                        if on {
                            next.push(kind);
                        }
                        next.sort_unstable();
                        let kinds: Vec<_> = next.iter().map(usize::to_string).collect();
                        let kinds = ExportStepValue::Text(kinds.join(","));
                        let _ = view.update(cx, |this, cx| {
                            this.change_setting(index, "families", kinds, cx);
                        });
                    });
                div().flex_1().min_w_0().child(kind_box).into_any_element()
            })
            .collect();
        let mut kinds = kinds.into_iter();
        let mut table = div().flex().flex_col();
        while kinds.len() > 0 {
            table = table.child(
                div()
                    .flex()
                    .flex_row_for(dir)
                    .gap(px(COLUMN_GAP))
                    .children(kinds.by_ref().take(columns)),
            );
        }
        let cleanups: Vec<_> = (CLEANUPS.into_iter())
            .map(|cleanup| {
                div()
                    .flex()
                    .flex_row_for(dir)
                    .child(self.setting_box(index, step, cleanup, cx))
            })
            .collect();
        settings_column()
            .child(
                settings_row(cx)
                    .child(blocks)
                    .child(div().w(scope_width).max_w_full().child(scope_box)),
            )
            .child(table)
            .children(cleanups)
            .into_any_element()
    }

    fn frame_rate_settings(
        &self,
        index: usize,
        step: &ExportStep,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let fields = self.steps_ui.rates.as_ref()?;
        let constant = is_constant(&step.settings);
        let view = cx.entity().downgrade();
        let rate = |id: &'static str, state: &Entity<InputState>, label: &str, used: bool| {
            div().w(px(RATE_WIDTH)).flex_none().child(
                TextField::new(id, state)
                    .filter(rate_input)
                    .disabled(!used)
                    .aria_label(text(label, cx)),
            )
        };
        let input_rate = rate("inputRate", &fields.input, "export-input-frame-rate", true);
        let output_rate = rate(
            "outputRate",
            &fields.output,
            "export-output-frame-rate",
            constant,
        );
        let from_video = video_fps(cx).map(|fps| {
            let input = fields.input.clone();
            Button::new("inputFromVideo", text("export-from-video", cx))
                .icon("fps-from-video")
                .on_click(cx.listener(move |this, _, window, cx| {
                    input.update(cx, |field, cx| field.set_value(fps_text(fps), window, cx));
                    this.change_setting(index, "input", ExportStepValue::Float(fps), cx);
                }))
        });
        let output = |id: &'static str, label: &str, value: &'static str, on: bool, cx: &App| {
            let view = view.clone();
            CheckBox::radio(id, text(label, cx))
                .wrap()
                .checked(on)
                .on_toggle(move |on, _, cx| {
                    if on {
                        let _ = view.update(cx, |this, cx| {
                            let value = ExportStepValue::Text(value.to_owned());
                            this.change_setting(index, "output", value, cx);
                        });
                    }
                })
        };
        let input_label = text("export-input-frame-rate", cx);
        let reverse = ("reverse", "export-reverse-the-transformation");
        let column = settings_column()
            .child(
                settings_row(cx)
                    .child(input_label)
                    .child(input_rate)
                    .children(from_video),
            )
            .child(
                settings_row(cx)
                    .child(text("export-output", cx))
                    .child(output(
                        "variable",
                        "export-variable-the-loaded-timecodes",
                        "variable",
                        !constant,
                        cx,
                    ))
                    .child(output(
                        "constant",
                        "export-constant",
                        "constant",
                        constant,
                        cx,
                    ))
                    .child(output_rate),
            )
            .child(
                div()
                    .flex()
                    .flex_row_for(program_direction(cx))
                    .child(self.setting_box(index, step, reverse, cx)),
            );
        Some(column.into_any_element())
    }

    fn script_settings(&self, step: &ExportStep, cx: &App) -> AnyElement {
        let script = self.before_export.script_of(&step.id);
        let column = settings_column().child(muted(text_1("export-settings-from", script, cx), cx));
        let question = (self.steps_ui.script.as_ref()).filter(|question| question.id == step.id);
        match question.map(|question| &question.shown) {
            Some(ScriptSettings::Asked) => {
                column.child(muted(text("export-asking-the-script", cx), cx))
            }
            Some(ScriptSettings::Problem(why)) => column.child(
                div()
                    .id("settingsProblem")
                    .max_h(px(PROBLEM_HEIGHT))
                    .overflow_y_scroll()
                    .child(FieldError::new("settingsProblemText", why.clone())),
            ),
            Some(ScriptSettings::Shown(view)) => column.child(
                div()
                    .id("scriptSettings")
                    .w_full()
                    .overflow_x_scroll()
                    .child(view.clone()),
            ),
            None => column,
        }
        .into_any_element()
    }
}

fn rate_field(
    step: &ExportStep,
    key: &'static str,
    window: &mut Window,
    cx: &mut Context<ExportForm>,
) -> (Entity<InputState>, Subscription) {
    let shown = fps_text(number(&step.settings, key));
    let field = cx.new(|cx| InputState::new(window, cx).default_value(shown));
    let id = step.id.clone();
    let changes = cx.subscribe_in(&field, window, move |this, field, event, window, cx| {
        let steps = &this.before_export.steps;
        let Some(index) = steps.iter().position(|step| step.id == id) else {
            return;
        };
        let known = fps_text(number(&steps[index].settings, key));
        let typed = field.read(cx).value();
        if typed.as_ref() == known {
            return;
        }
        match event {
            InputEvent::Change => {
                let rate = typed.replace(',', ".").parse().unwrap_or(0.0);
                this.change_setting(index, key, ExportStepValue::Float(rate), cx);
            }
            InputEvent::Blur => field.update(cx, |field, cx| field.set_value(known, window, cx)),
            _ => {}
        }
    });
    (field, changes)
}

fn settings_column() -> gpui::Div {
    div().w_full().flex().flex_col().gap(px(ROW_GAP))
}

fn settings_row(cx: &App) -> gpui::Div {
    div()
        .flex()
        .flex_row_for(program_direction(cx))
        .flex_wrap()
        .items_center()
        .gap(px(5.0))
}
