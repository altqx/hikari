use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Context, Div, Entity, FocusHandle, Focusable, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, Styled as _, Window, div, px,
};
use gpui_component::input::InputState;
use hikari_document::{DocumentId, LineId};
use hikari_grid_core::{PasteConversion, column, copy_columns, paste_columns, translation_mode};
use hikari_i18n::FluentValue;
use hikari_settings::{SettingValue, WindowId, ids};
use hikari_shell::controls::CheckBox;
use hikari_shell::{DialogContent, SettingsHandle};
use hikari_subtitle::SubtitleFormat;

use super::kit::{
    self, DialogBody, Palette, body_column, button, checkbox, icon_flat_button, input_text,
    menu_heading, mirrored_row, new_input, text_field, tr, tr_args,
};
use super::{active_session, with_active_session};

const DIALOG_ID: &str = "columns";
const MAX_TEXT_WIDTH: f32 = 352.0;

/// A column of qt-final's `GridLayout`, whose filling columns grow in proportion to their own width.
fn grid_column(natural_width: f32) -> Div {
    div()
        .flex_basis(px(0.0))
        .flex_grow(natural_width)
        .flex()
        .flex_col()
}

pub(super) fn open_copy(shell: WindowId, cx: &mut App) {
    open(false, shell, cx);
}

pub(super) fn open_paste(shell: WindowId, cx: &mut App) {
    open(true, shell, cx);
}

fn open(paste: bool, shell: WindowId, cx: &mut App) {
    kit::close_dialog(DIALOG_ID, shell, cx);
    kit::open_dialog(DIALOG_ID, true, shell, cx, move |window, cx| {
        ColumnsWindow::new(paste, shell, window, cx)
    });
}

fn rows_for(format: SubtitleFormat, paste: bool, translating: bool) -> Vec<(&'static str, u32)> {
    use column::*;
    match format {
        SubtitleFormat::Ass | SubtitleFormat::PlainText => {
            let mut rows = vec![
                ("grid-layer", LAYER),
                ("grid-start-time", START),
                ("grid-end-time", END),
                ("grid-actor", ACTOR),
                ("grid-style", STYLE),
                ("grid-left-margin", MARGIN_LEFT),
                ("grid-right-margin", MARGIN_RIGHT),
                ("grid-vertical-margin", MARGIN_VERTICAL),
                ("grid-effect", EFFECT),
            ];
            if !paste {
                rows.push(("grid-text-de40cea7", TEXT));
                rows.push(("grid-text-without-tags", TEXT_WITHOUT_TAGS));
            } else if translating {
                rows.push(("grid-text-into-original", TEXT));
                rows.push(("grid-text-into-translation", TRANSLATION));
            } else {
                rows.push(("grid-text-de40cea7", TEXT));
            }
            rows.push(("grid-start-tag-block", START_BLOCK));
            rows.push(("grid-clip-clip-or-iclip", CLIP));
            rows.push(("grid-only-these-tags", NAMED_TAGS));
            rows
        }
        SubtitleFormat::TmPlayer => vec![("grid-start-time", START), ("grid-text-de40cea7", TEXT)],
        _ => vec![
            ("grid-start-time", START),
            ("grid-end-time", END),
            ("grid-text-de40cea7", TEXT),
        ],
    }
}

fn shown_choice(chosen: u32, rows: &[(&str, u32)]) -> u32 {
    chosen & rows.iter().fold(0, |shown, (_, bit)| shown | bit)
}

fn setting_int(id: &str, shell: WindowId, cx: &App) -> i64 {
    cx.try_global::<SettingsHandle>()
        .map(|h| h.0.read(cx).integer(id, shell))
        .unwrap_or(0)
}

fn set_setting(id: &str, value: SettingValue, cx: &mut App) {
    if let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
        settings.update(cx, |store, cx| {
            let _ = store.set(id, value, cx);
        });
    }
}

fn tag_name_list(names: &str) -> Vec<Vec<u8>> {
    names
        .split(',')
        .map(|n| n.trim().trim_start_matches('\\'))
        .filter(|n| !n.is_empty())
        .map(|n| n.as_bytes().to_vec())
        .collect()
}

struct ColumnsWindow {
    shell: WindowId,
    focus: FocusHandle,
    default_button: FocusHandle,
    paste: bool,
    asked_for: Option<DocumentId>,
    rows: Vec<(&'static str, u32)>,
    chosen: u32,
    line_count: usize,
    tag_names: Entity<InputState>,
}

impl ColumnsWindow {
    fn new(paste: bool, shell: WindowId, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (format, translating, line_count) = with_active_session(shell, cx, |s| {
            (
                s.document().parts().format,
                translation_mode(s),
                s.selection().selected.len(),
            )
        })
        .unwrap_or((SubtitleFormat::Ass, false, 0));
        let (plain_id, tags_id) = if paste {
            (ids::GRID_PASTE_COLUMNS, ids::GRID_PASTE_COLUMN_TAGS)
        } else {
            (ids::GRID_COPY_COLUMNS, ids::GRID_COPY_COLUMN_TAGS)
        };
        let chosen = (setting_int(plain_id, shell, cx) as u32)
            | (setting_int(tags_id, shell, cx) as u32 & column::TAGS);
        let names = super::setting_text(ids::GRID_COLUMN_TAG_NAMES, shell, cx);
        let tag_names = new_input(
            names,
            Some(SharedString::new_static("\\blur, \\bord, \\3c")),
            window,
            cx,
        );
        Self {
            shell,
            focus: cx.focus_handle(),
            default_button: cx.focus_handle().tab_stop(true),
            paste,
            asked_for: active_session(shell, cx).map(|(id, _)| id),
            rows: rows_for(format, paste, translating),
            chosen,
            line_count,
            tag_names,
        }
    }

    fn set_all(&mut self, on: bool, cx: &mut Context<Self>) {
        self.chosen = if on {
            self.rows.iter().fold(0, |acc, (_, bit)| acc | bit)
        } else {
            0
        };
        cx.notify();
    }

    fn remember(&self, names: &str, cx: &mut App) {
        let (plain_id, tags_id) = if self.paste {
            (ids::GRID_PASTE_COLUMNS, ids::GRID_PASTE_COLUMN_TAGS)
        } else {
            (ids::GRID_COPY_COLUMNS, ids::GRID_COPY_COLUMN_TAGS)
        };
        set_setting(
            plain_id,
            SettingValue::Int(i64::from(self.chosen & !column::TAGS)),
            cx,
        );
        set_setting(
            tags_id,
            SettingValue::Int(i64::from(self.chosen & column::TAGS)),
            cx,
        );
        if self.chosen & column::NAMED_TAGS != 0 {
            set_setting(
                ids::GRID_COLUMN_TAG_NAMES,
                SettingValue::Text(names.to_owned()),
                cx,
            );
        }
    }

    fn confirm(&mut self, cx: &mut Context<Self>) {
        let names = input_text(&self.tag_names, cx);
        let Some((id, session)) = active_session(self.shell, cx) else {
            kit::finish(DIALOG_ID, self.shell, false, cx);
            return;
        };
        if Some(id) != self.asked_for {
            kit::finish(DIALOG_ID, self.shell, false, cx);
            return;
        }
        self.remember(&names, cx);
        let bits = shown_choice(self.chosen, &self.rows);
        let tags = tag_name_list(&names);
        if self.paste {
            let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
                kit::finish(DIALOG_ID, self.shell, false, cx);
                return;
            };
            let shown = crate::shown_lines(cx).map(|lines| move |id: LineId| lines.contains(&id));
            session
                .update(cx, |s, cx| {
                    s.update_session(cx, |session| {
                        paste_columns(
                            session,
                            text.as_bytes(),
                            bits,
                            shown.as_ref().map(|shown| shown as &dyn Fn(LineId) -> bool),
                            &PasteConversion::default(),
                            &tags,
                        )
                    })
                })
                .ok();
        } else {
            let copied = {
                let session = session.read(cx).session();
                if session.selection().selected.is_empty() {
                    kit::finish(DIALOG_ID, self.shell, false, cx);
                    return;
                }
                copy_columns(session, bits, &tags)
            };
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                String::from_utf8_lossy(&copied).into_owned(),
            ));
        }
        kit::finish(DIALOG_ID, self.shell, true, cx);
    }

    fn box_for(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let (ftl, bit) = self.rows[index];
        checkbox(
            ("column", index),
            Some(tr(cx, ftl)),
            self.chosen & bit != 0,
            true,
            cx.listener(move |this, on: &bool, _, cx| {
                if *on {
                    this.chosen |= bit;
                } else {
                    this.chosen &= !bit;
                }
                cx.notify();
            }),
        )
        .into_any_element()
    }

    fn natural_width<'a>(
        &self,
        rows: impl Iterator<Item = &'a usize>,
        window: &Window,
        cx: &App,
    ) -> f32 {
        rows.map(|i| CheckBox::natural_width(&tr(cx, self.rows[*i].0), window))
            .fold(0.0, f32::max)
    }

    fn intro(&self, cx: &App) -> SharedString {
        let count = FluentValue::from(self.line_count as i64);
        match (self.paste, self.line_count == 1) {
            (true, true) => tr(cx, "grid-paste-the-clipboard-into-these-a30b0dbe"),
            (true, false) => tr_args(
                cx,
                "grid-paste-the-clipboard-into-these-bf955ccc",
                &[("arg1", count)],
            )
            .into(),
            (false, true) => tr(cx, "grid-columns-to-copy-from-the-e239d240"),
            (false, false) => tr_args(
                cx,
                "grid-columns-to-copy-from-the-3dde3264",
                &[("arg1", count)],
            )
            .into(),
        }
    }
}

impl Focusable for ColumnsWindow {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl DialogBody for ColumnsWindow {
    fn title(&self, cx: &App) -> SharedString {
        tr(
            cx,
            if self.paste {
                "grid-paste-columns"
            } else {
                "grid-copy-columns"
            },
        )
    }

    fn natural_width(&self) -> f32 {
        0.0
    }

    fn default_button(&self, _cx: &App) -> Option<FocusHandle> {
        Some(self.default_button.clone())
    }

    fn press_enter(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.confirm(cx);
    }
}

impl DialogContent for ColumnsWindow {
    fn buttons(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let shell = self.shell;
        vec![
            button(
                "columnsOk",
                tr(
                    cx,
                    if self.paste {
                        "grid-paste"
                    } else {
                        "grid-copy"
                    },
                ),
                true,
                true,
                cx.listener(|this, _, _, cx| this.confirm(cx)),
            )
            .track_focus(&self.default_button)
            .into_any_element(),
            button(
                "columnsCancel",
                tr(cx, "grid-cancel"),
                false,
                true,
                move |_, _, cx| kit::finish(DIALOG_ID, shell, false, cx),
            )
            .into_any_element(),
        ]
    }
}

impl Render for ColumnsWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let frame = || div().border_1().border_color(p.line).p(px(8.0));
        let plain: Vec<usize> = (0..self.rows.len())
            .filter(|i| self.rows[*i].1 & column::TAGS == 0)
            .collect();
        let tag_rows: Vec<usize> = (0..self.rows.len())
            .filter(|i| {
                let bit = self.rows[*i].1;
                bit & column::TAGS != 0 && bit != column::NAMED_TAGS
            })
            .collect();
        let named = (0..self.rows.len()).find(|i| self.rows[*i].1 == column::NAMED_TAGS);
        let half = plain.len().div_ceil(2);
        let plain_widths = [&plain[..half], &plain[half..]]
            .map(|rows| self.natural_width(rows.iter(), window, cx));
        let tag_widths =
            [0, 1].map(|at| self.natural_width(tag_rows.iter().skip(at).step_by(2), window, cx));
        let first: Vec<AnyElement> = plain[..half].iter().map(|i| self.box_for(*i, cx)).collect();
        let second: Vec<AnyElement> = plain[half..].iter().map(|i| self.box_for(*i, cx)).collect();
        let plain_frame = frame().child(
            mirrored_row(cx)
                .gap(px(16.0))
                .child(grid_column(plain_widths[0]).children(first))
                .child(grid_column(plain_widths[1]).children(second)),
        );
        let tag_lines: Vec<gpui::Div> = tag_rows
            .chunks(2)
            .map(|pair| {
                mirrored_row(cx).gap(px(16.0)).children(
                    pair.iter()
                        .zip(tag_widths)
                        .map(|(i, width)| grid_column(width).child(self.box_for(*i, cx))),
                )
            })
            .collect();
        let named_on = self.chosen & column::NAMED_TAGS != 0;
        let named_row = named.map(|i| {
            mirrored_row(cx)
                .items_center()
                .gap(px(8.0))
                .child(self.box_for(i, cx))
                .child(text_field(
                    tr(cx, "grid-only-these-tags"),
                    &self.tag_names,
                    None,
                    true,
                    named_on,
                    cx,
                ))
        });
        let tags_frame = (!tag_rows.is_empty()).then(|| {
            frame()
                .flex()
                .flex_col()
                .children(tag_lines)
                .children(named_row)
                .when(self.paste, |d| {
                    d.child(
                        div()
                            .max_w(px(MAX_TEXT_WIDTH))
                            .text_color(p.muted)
                            .child(tr(cx, "grid-paste-puts-each-tag-into")),
                    )
                })
        });
        div().track_focus(&self.focus).flex().flex_col().child(
            body_column(cx)
                .child(div().max_w(px(MAX_TEXT_WIDTH)).child(self.intro(cx)))
                .child(plain_frame)
                .when_some(tags_frame, |d, tags| {
                    d.child(menu_heading(tr(cx, "grid-tags"), false, cx))
                        .child(tags)
                })
                .child(
                    mirrored_row(cx)
                        .gap(px(14.0))
                        .child(icon_flat_button(
                            "columnsAll",
                            "select-all",
                            tr(cx, "grid-select-all"),
                            cx.listener(|this, _, _, cx| this.set_all(true, cx)),
                        ))
                        .child(icon_flat_button(
                            "columnsNone",
                            "clear",
                            tr(cx, "grid-none"),
                            cx.listener(|this, _, _, cx| this.set_all(false, cx)),
                        )),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_remembered_column_without_a_box_is_not_pasted() {
        use column::{MARGIN_LEFT, START, START_BLOCK, STYLE, TRANSLATION};
        for (format, translating, chosen, pasted) in [
            (SubtitleFormat::Ass, false, TRANSLATION | STYLE, STYLE),
            (SubtitleFormat::Ass, true, TRANSLATION, TRANSLATION),
            (
                SubtitleFormat::Srt,
                false,
                START | STYLE | MARGIN_LEFT | START_BLOCK,
                START,
            ),
        ] {
            let rows = rows_for(format, true, translating);
            assert_eq!(shown_choice(chosen, &rows), pasted);
        }
    }
}
