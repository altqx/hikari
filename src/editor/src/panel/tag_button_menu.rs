use gpui::{Bounds, Context, Pixels, Point, Window};
use hikari_shell::{ContextMenuSpec, LiteralMenuItem, MenuItem, show_context_menu};
use serde_json::Value;

use super::EditorPanel;

const EDIT: &str = "editor.tagButton.edit";
const MOVE_LEFT: &str = "editor.tagButton.moveLeft";
const MOVE_RIGHT: &str = "editor.tagButton.moveRight";
const REMOVE: &str = "editor.tagButton.remove";

impl EditorPanel {
    pub(super) fn show_tag_button_menu(
        &mut self,
        index: usize,
        button: Option<Bounds<Pixels>>,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (can_move_left, can_move_right) = self.can_move_tag_button_visual(index, cx);
        let item = |id: &'static str, key: &str, icon: &'static str, enabled: bool| {
            LiteralMenuItem::new(id, self.i18n.read(cx).get(key).into_owned())
                .icon(icon)
                .enabled(enabled)
                .into()
        };
        let items = vec![
            item(EDIT, "editor-edit", "edit", true),
            item(MOVE_LEFT, "editor-move-left", "move-left", can_move_left),
            item(
                MOVE_RIGHT,
                "editor-move-right",
                "move-right",
                can_move_right,
            ),
            MenuItem::Separator,
            item(REMOVE, "editor-remove", "remove", true),
        ];
        let weak = cx.entity().downgrade();
        let spec =
            ContextMenuSpec::new(position, items).on_activate(move |id, _: &Value, window, cx| {
                weak.update(cx, |editor, cx| {
                    match id {
                        EDIT => editor.open_edit_tag_button_popover(index, button, window, cx),
                        MOVE_LEFT => {
                            editor.move_tag_button_visual(index, false, cx);
                        }
                        MOVE_RIGHT => {
                            editor.move_tag_button_visual(index, true, cx);
                        }
                        REMOVE => {
                            editor.remove_tag_button(index, cx);
                        }
                        _ => return false,
                    }
                    true
                })
                .unwrap_or(false)
            });
        show_context_menu(window, cx, spec);
    }
}
