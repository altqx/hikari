use hikari_shell::{
    ContextMenuSpec, LiteralMenuItem, MenuItem, show_context_menu, update_context_menu,
};
use serde_json::{Value, json};

use super::*;
use crate::fields::alignment_name;

const FONT: &str = "editor.folded.font";
const COLOUR: &str = "editor.folded.colour";
const TRANSLATION_TOOL: &str = "editor.folded.translationTool";
const UNCONFIRMED: &str = "editor.folded.unconfirmed";
const MOVE_TAGS: &str = "editor.folded.moveTags";
const ALIGNMENT: &str = "editor.folded.alignment";
const TAG_BUTTON: &str = "editor.folded.tagButton";
const ADD_TAG_BUTTON: &str = "editor.folded.addTagButton";

const TRANSLATION_TOOLS: [(&str, &str, &str, &str); 3] = [
    (
        "pasteAllToTranslation",
        "paste-translation",
        "editor-paste-all",
        "EDITBOX_PASTE_ALL_TO_TRANSLATION",
    ),
    (
        "pasteSelectionToTranslation",
        "paste-selection-translation",
        "editor-paste-the-selected-text",
        "EDITBOX_PASTE_SELECTION_TO_TRANSLATION",
    ),
    (
        "commentOutOriginal",
        "comment-original",
        "editor-comment-out-original",
        "EDITBOX_HIDE_ORIGINAL",
    ),
];

impl EditorPanel {
    pub(in crate::panel) fn show_folded_menu(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(button) = self.anchors.more.get() else {
            return;
        };
        let weak = cx.entity().downgrade();
        let spec = ContextMenuSpec::new(button.origin, self.folded_rows(cx))
            .below(button)
            .on_activate(move |id, args: &Value, window, cx| {
                weak.update(cx, |editor, cx| editor.run_folded_row(id, args, window, cx))
                    .unwrap_or(false)
            });
        forget_tab_focus(cx);
        show_context_menu(window, cx, spec);
    }

    fn folded_rows(&self, cx: &App) -> Vec<MenuItem> {
        let editable = self.state.editable() && self.state.has_line();
        let [look, translation, align, custom] = self.folded_groups;
        let row = |id: &'static str, icon: &str, text: SharedString, action: &str| {
            LiteralMenuItem::new(id, text)
                .icon(icon.to_owned())
                .shortcut(shortcut_text(action, cx).unwrap_or_default())
                .enabled(editable)
        };
        let mut groups: Vec<Vec<MenuItem>> = Vec::new();
        if look {
            let font = self.tr("editor-choose-font", cx);
            let mut rows = vec![row(FONT, "tag-font", font, "EDITBOX_CHANGE_FONT").into()];
            rows.extend((0..4).map(|n| {
                let name = self.tr(COLOUR_KEYS[n], cx);
                row(COLOUR, COLOUR_ICONS[n], name, COLOUR_ACTIONS[n])
                    .args(json!(n + 1))
                    .into()
            }));
            groups.push(rows);
        }
        if translation {
            let mut rows: Vec<MenuItem> = TRANSLATION_TOOLS
                .iter()
                .map(|&(tool, icon, key, action)| {
                    row(TRANSLATION_TOOL, icon, self.tr(key, cx), action)
                        .args(json!(tool))
                        .into()
                })
                .collect();
            let unconfirmed = self.tr("translation-unconfirmed", cx);
            let move_tags = self.tr("translation-tags-from-original", cx);
            rows.push(
                row(UNCONFIRMED, "unconfirmed", unconfirmed, "")
                    .checked(self.state.unconfirmed())
                    .into(),
            );
            rows.push(
                row(MOVE_TAGS, "moving-tags", move_tags, "")
                    .enabled(true)
                    .checked(self.state.move_tags())
                    .into(),
            );
            groups.push(rows);
        }
        if align {
            let mixed = self.state.alignment_mixed();
            let current = if mixed { 0 } else { self.state.alignment() };
            let i18n = self.i18n.read(cx).runtime();
            let positions = [7, 8, 9, 4, 5, 6, 1, 2, 3]
                .into_iter()
                .map(|n| {
                    LiteralMenuItem::new(ALIGNMENT, alignment_name(i18n, n))
                        .icon(alignment_icon_role(n, false))
                        .radio(n == current)
                        .args(json!(n))
                        .into()
                })
                .collect();
            groups.push(vec![
                MenuItem::submenu("foldedAlignment", "editor-text-position", positions)
                    .submenu_icon(alignment_icon_role(current, mixed))
                    .submenu_enabled(editable && self.state.ass_fields()),
            ]);
        }
        if custom {
            let mut rows: Vec<MenuItem> = (0..self.tag_buttons.count())
                .filter_map(|index| Some((index, self.tag_buttons.button(index)?)))
                .map(|(index, button)| {
                    let name = if button.name.is_empty() {
                        &button.tag
                    } else {
                        &button.name
                    };
                    let action = format!("EDITBOX_TAG_BUTTON{}", index + 1);
                    row(TAG_BUTTON, &button.icon, name.clone().into(), &action)
                        .args(json!(index))
                        .into()
                })
                .collect();
            if !self.tag_buttons.is_full() {
                let add = self.tr("editor-add-a-tag-button", cx);
                rows.push(row(ADD_TAG_BUTTON, "add", add, "").enabled(true).into());
            }
            groups.push(rows);
        }
        groups.join(&MenuItem::Separator)
    }

    fn run_folded_row(
        &mut self,
        id: &str,
        args: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let number = args.as_u64().unwrap_or_default();
        match id {
            FONT => self.choose_font(window, cx),
            COLOUR => {
                self.open_colour_dialog_with_click(number as i32, false, cx);
            }
            TRANSLATION_TOOL => {
                self.run_translation_tool(args.as_str().unwrap_or_default(), window, cx);
            }
            UNCONFIRMED => {
                self.toggle_unconfirmed(cx);
                self.refresh_folded_menu(window, cx);
            }
            MOVE_TAGS => {
                let on = !self.state.move_tags();
                self.set_move_tags(on, Some(window), cx);
                self.refresh_folded_menu(window, cx);
            }
            ALIGNMENT => {
                self.click_alignment_cell(number as i32, Some(window), cx);
            }
            TAG_BUTTON => {
                self.trigger_tag_button(number as usize, Some(window), cx);
            }
            ADD_TAG_BUTTON => {
                let button = self.anchors.more.get();
                self.open_add_tag_button_popover(button, window, cx);
            }
            _ => return false,
        }
        true
    }

    fn refresh_folded_menu(&self, window: &mut Window, cx: &mut Context<Self>) {
        let weak = cx.entity().downgrade();
        window.defer(cx, move |window, cx| {
            if let Ok(rows) = weak.read_with(cx, |editor, cx| editor.folded_rows(cx)) {
                update_context_menu(window, cx, rows);
            }
        });
    }
}
