use gpui::{
    AppContext as _, Bounds, Context, Entity, Focusable as _, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Point, SharedString, Styled as _, Subscription, Window, div, point,
    px, size,
};
use gpui_component::input::{InputEvent, InputState, Paste};
use hikari_shell::{
    DocumentSessionEntity,
    controls::{Button, Popover, TextField},
};
use hikari_subtitle::LineId;

use crate::view::GridView;

const MAX_DESCRIPTION_UNITS: usize = 500;
const FIELD_WIDTH: f32 = 280.0;
const POINTER_INSET: f32 = 24.0;

pub(crate) struct GroupDescriptionEdit {
    description: LineId,
    session: Entity<DocumentSessionEntity>,
    input: Entity<InputState>,
    anchor: Bounds<Pixels>,
    had_title: bool,
    _input_sub: Subscription,
}

fn units(text: &str) -> usize {
    text.encode_utf16().count()
}

fn shortened(text: &str, max_units: usize) -> String {
    let mut units = 0;
    text.chars()
        .take_while(|c| {
            units += c.len_utf16();
            units <= max_units
        })
        .collect()
}

fn paste_what_fits(input: &Entity<InputState>, window: &mut Window, cx: &mut gpui::App) {
    let Some(pasted) = cx.read_from_clipboard().and_then(|item| item.text()) else {
        return;
    };
    let pasted = pasted.replace(['\r', '\n'], "");
    let kept = {
        let input = input.read(cx);
        units(&input.value()) - units(&input.selected_value())
    };
    let room = MAX_DESCRIPTION_UNITS.saturating_sub(kept);
    if units(&pasted) <= room {
        return;
    }
    cx.stop_propagation();
    input.update(cx, |input, cx| {
        input.replace(shortened(&pasted, room), window, cx);
    });
}

impl GridView {
    /// Opens the description field of a line group under its row; `at` is a window point.
    pub fn edit_group_description(
        &mut self,
        description: LineId,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = Self::active_session(cx) else {
            return;
        };
        let Some(title) = session
            .read(cx)
            .document()
            .line(description)
            .map(|line| shortened(&String::from_utf8_lossy(&line.text), MAX_DESCRIPTION_UNITS))
        else {
            return;
        };
        let had_title = !title.is_empty();
        let input = cx.new(|cx| {
            let mut state = InputState::new(window, cx)
                .default_value(title)
                .validate(|text, _| units(text) <= MAX_DESCRIPTION_UNITS);
            state.select_all(window, cx);
            state
        });
        let input_sub = cx.subscribe(&input, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        self.group_description = Some(GroupDescriptionEdit {
            description,
            session,
            input,
            anchor: self.description_anchor(description, at),
            had_title,
            _input_sub: input_sub,
        });
        cx.notify();
    }

    fn description_anchor(&self, description: LineId, at: Point<Pixels>) -> Bounds<Pixels> {
        let origin = self.origin_point();
        let left = (at.x - origin.x - px(POINTER_INSET)).max(px(0.0));
        let (top, height) = self
            .row_of_line(description)
            .map(|row| self.cell_rect(row, 0))
            .map_or((at.y - origin.y, px(0.0)), |cell| {
                (cell.origin.y, cell.size.height)
            });
        Bounds {
            origin: origin + point(left, top),
            size: size(px(1.0), height),
        }
    }

    pub(crate) fn editing_group_description(&self) -> bool {
        self.group_description.is_some()
    }

    fn keep_group_description(&mut self, cx: &mut Context<Self>) {
        let Some(edit) = self.group_description.take() else {
            return;
        };
        cx.notify();
        let text = edit.input.read(cx).value().to_string();
        if text.is_empty() {
            return;
        }
        edit.session.update(cx, |session, cx| {
            let _ = session.update_session(cx, |session| {
                hikari_grid_core::rename_group(session, edit.description, text.into_bytes())
            });
        });
    }

    fn revert_group_description(&mut self, cx: &mut Context<Self>) {
        if self.group_description.take().is_some() {
            cx.notify();
        }
    }

    pub(crate) fn group_description_popover(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let edit = self.group_description.as_ref()?;
        if Self::active_session(cx).as_ref() != Some(&edit.session) {
            self.group_description = None;
            let grid_focus = self.focus_handle.clone();
            window.defer(cx, move |window, cx| window.focus(&grid_focus, cx));
            return None;
        }
        let button = if edit.had_title {
            "grid-rename"
        } else {
            "grid-add-description"
        };
        let (title, button) = self.with_menu_i18n(cx, |i18n| {
            let text = |id: &str| SharedString::from(i18n.get(id).into_owned());
            (text("grid-line-group-description"), text(button))
        });
        let input = edit.input.clone();
        let empty = input.read(cx).value().is_empty();
        let field_focus = input.focus_handle(cx);
        let grid_focus = self.focus_handle.clone();
        let pasted_into = input.clone();
        let grid = cx.entity().downgrade();
        let kept = grid.clone();
        let clicked = grid.clone();
        Some(
            Popover::new(
                ("group-description", edit.input.entity_id()),
                Some(edit.anchor),
                title.clone(),
            )
            .show_title(true)
            .initial_focus(&field_focus)
            .on_keep(move |_, cx| {
                let _ = kept.update(cx, |grid, cx| grid.keep_group_description(cx));
            })
            .on_revert(move |_, cx| {
                let _ = grid.update(cx, |grid, cx| grid.revert_group_description(cx));
            })
            .child(
                div()
                    .w(px(FIELD_WIDTH))
                    .capture_action(move |_: &Paste, window, cx| {
                        paste_what_fits(&pasted_into, window, cx);
                    })
                    .child(TextField::new("group-description-text", &input).aria_label(title)),
            )
            .child(
                div().flex().flex_row().justify_end().child(
                    Button::new("group-description-keep", button)
                        .primary()
                        .disabled(empty)
                        .on_click(move |_, window, cx| {
                            let _ = clicked.update(cx, |grid, cx| grid.keep_group_description(cx));
                            window.focus(&grid_focus, cx);
                        }),
                ),
            ),
        )
    }
}
