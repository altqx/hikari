use std::collections::BTreeSet;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, Context, FocusHandle, Focusable, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, SharedString, Styled as _, Window, div, px,
};
use hikari_i18n::FluentValue;

use super::kit::{self, DialogBody, Palette, body_column, button, checkbox, footer, tr, tr_args};

const DIALOG_ID: &str = "scriptInfoOnSave";

/// One script property a save would change, as `hikari_tools::script_properties::ScriptInfoChange`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptInfoOnSaveRow {
    pub key: String,
    pub from: String,
    pub to: String,
}

/// How the user answered the script-info-on-save question.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScriptInfoOnSaveAnswer {
    Ok(Vec<String>),
    Skip,
    Cancel,
}

pub type ScriptInfoOnSaveCallback = Box<dyn FnOnce(ScriptInfoOnSaveAnswer, &mut App)>;

/// Asks which of `rows` saving `document_title` may write; `done` gets the kept keys, Skip or Cancel.
pub fn ask_script_info_on_save(
    document_title: impl Into<SharedString>,
    rows: Vec<ScriptInfoOnSaveRow>,
    done: ScriptInfoOnSaveCallback,
    cx: &mut App,
) {
    let document_title = document_title.into();
    kit::close_dialog(DIALOG_ID, cx);
    kit::open_dialog(DIALOG_ID, true, (508.0, 260.0), cx, move |_, cx| {
        ScriptInfoOnSaveDialog {
            focus: cx.focus_handle(),
            kept: rows.iter().map(|r| r.key.clone()).collect(),
            document_title,
            rows,
            done: Some(done),
        }
    });
}

struct ScriptInfoOnSaveDialog {
    focus: FocusHandle,
    document_title: SharedString,
    rows: Vec<ScriptInfoOnSaveRow>,
    kept: BTreeSet<String>,
    done: Option<ScriptInfoOnSaveCallback>,
}

fn label_for(key: &str, cx: &App) -> SharedString {
    let id = match key {
        "Title" => "script-properties-title",
        "Original Script" => "script-properties-author",
        "Original Translation" => "script-properties-translator",
        "Original Editing" => "script-properties-proofreading",
        "Original Timing" => "script-properties-timer",
        "Script Updated By" => "script-properties-editing",
        _ => return SharedString::from(key.to_owned()),
    };
    tr(cx, id)
}

impl ScriptInfoOnSaveDialog {
    fn finish(&mut self, answer: ScriptInfoOnSaveAnswer, window: &mut Window, cx: &mut App) {
        if let Some(done) = self.done.take() {
            done(answer, cx);
        }
        window.remove_window();
    }

    fn ok(&mut self, window: &mut Window, cx: &mut App) {
        let kept = self
            .rows
            .iter()
            .filter(|r| self.kept.contains(&r.key))
            .map(|r| r.key.clone())
            .collect();
        self.finish(ScriptInfoOnSaveAnswer::Ok(kept), window, cx);
    }
}

impl Focusable for ScriptInfoOnSaveDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl DialogBody for ScriptInfoOnSaveDialog {
    fn title(&self, cx: &App) -> SharedString {
        tr(cx, "script-properties-script-properties")
    }

    fn natural_width(&self) -> f32 {
        508.0
    }

    fn press_enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ok(window, cx);
    }

    fn closed(&mut self, cx: &mut Context<Self>) {
        if let Some(done) = self.done.take() {
            done(ScriptInfoOnSaveAnswer::Cancel, cx);
        }
    }
}

impl Render for ScriptInfoOnSaveDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let cell = |text: String, muted: bool, struck: bool| {
            div()
                .max_w(px(200.0))
                .whitespace_nowrap()
                .overflow_hidden()
                .text_ellipsis()
                .when(muted, |d| d.text_color(p.muted))
                .when(struck, |d| d.line_through())
                .child(if text.is_empty() {
                    "\u{2014}".to_owned()
                } else {
                    text
                })
        };
        let mut boxes = div().flex().flex_col().gap(px(6.0));
        let mut froms = div().flex().flex_col().gap(px(6.0));
        let mut tos = div().flex().flex_col().gap(px(6.0));
        for (i, row) in self.rows.iter().enumerate() {
            let key = row.key.clone();
            boxes = boxes.child(checkbox(
                ("scriptInfoOnSaveField", i),
                Some(label_for(&row.key, cx)),
                self.kept.contains(&row.key),
                true,
                cx,
                cx.listener(move |this, on: &bool, _, cx| {
                    if *on {
                        this.kept.insert(key.clone());
                    } else {
                        this.kept.remove(&key);
                    }
                    cx.notify();
                }),
            ));
            froms = froms.child(div().h(px(24.0)).flex().items_center().child(cell(
                row.from.clone(),
                true,
                !row.from.is_empty(),
            )));
            tos = tos.child(div().h(px(24.0)).flex().items_center().child(cell(
                row.to.clone(),
                false,
                false,
            )));
        }
        let text = tr_args(
            cx,
            "script-properties-saving-changes-these-script-properties",
            &[("arg1", FluentValue::from(self.document_title.to_string()))],
        );
        div()
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .child(
                body_column().child(div().child(text)).child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(12.0))
                        .child(boxes)
                        .child(froms)
                        .child(tos),
                ),
            )
            .child(footer(
                Vec::new(),
                vec![
                    button(
                        "scriptInfoOnSaveOk",
                        tr(cx, "script-properties-ok"),
                        true,
                        true,
                        cx,
                        cx.listener(|this, _, window, cx| this.ok(window, cx)),
                    )
                    .into_any_element(),
                    button(
                        "scriptInfoOnSaveSkip",
                        tr(cx, "script-properties-skip"),
                        false,
                        true,
                        cx,
                        cx.listener(|this, _, window, cx| {
                            this.finish(ScriptInfoOnSaveAnswer::Skip, window, cx)
                        }),
                    )
                    .into_any_element(),
                    button(
                        "scriptInfoOnSaveCancel",
                        tr(cx, "script-properties-cancel"),
                        false,
                        true,
                        cx,
                        cx.listener(|this, _, window, cx| {
                            this.finish(ScriptInfoOnSaveAnswer::Cancel, window, cx)
                        }),
                    )
                    .into_any_element(),
                ],
            ))
    }
}
