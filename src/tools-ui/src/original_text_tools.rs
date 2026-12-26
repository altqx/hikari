use std::{cell::Cell, rc::Rc};

use gpui::{
    AnyElement, App, Bounds, IntoElement as _, ParentElement as _, Pixels, SharedString,
    Styled as _, Window, canvas, div, px,
};
use hikari_shell::controls::ToolButton;
use hikari_shell::{
    CommandRegistry, ContextMenuSpec, HotkeyWindow, I18nEntity, KeymapHandle, LiteralMenuItem,
    LocaleDirectionExt as _, MenuItem, open_button_shortcut_gesture, program_direction,
    show_context_menu, update_context_menu,
};
use hikari_theme::ThemeMetrics;
use serde_json::Value;

use crate::translation_panel::{active_original, move_tags_on, set_move_tags};

const SPACING: f32 = 4.0;
const BUTTONS: f32 = 5.0;
const BUTTONS_WIDTH: f32 = BUTTONS * ThemeMetrics::CONTROL_HEIGHT + BUTTONS * SPACING;

#[derive(Clone, Copy, PartialEq, Eq)]
enum OriginalTool {
    PasteAll,
    PasteSelection,
    CommentOut,
    Unconfirmed,
    MovingTags,
}

impl OriginalTool {
    const ALL: [Self; 5] = [
        Self::PasteAll,
        Self::PasteSelection,
        Self::CommentOut,
        Self::Unconfirmed,
        Self::MovingTags,
    ];

    fn of_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|tool| tool.id() == id)
    }

    fn id(self) -> &'static str {
        match self {
            Self::PasteAll => "EDITBOX_PASTE_ALL_TO_TRANSLATION",
            Self::PasteSelection => "EDITBOX_PASTE_SELECTION_TO_TRANSLATION",
            Self::CommentOut => "EDITBOX_HIDE_ORIGINAL",
            Self::Unconfirmed => "EDITBOX_SET_DOUBTFUL",
            Self::MovingTags => "original-moving-tags",
        }
    }

    fn takes_shortcut(self) -> bool {
        matches!(
            self,
            Self::PasteAll | Self::PasteSelection | Self::CommentOut
        )
    }

    fn icon(self) -> &'static str {
        match self {
            Self::PasteAll => "paste-translation",
            Self::PasteSelection => "paste-selection-translation",
            Self::CommentOut => "comment-original",
            Self::Unconfirmed => "unconfirmed",
            Self::MovingTags => "moving-tags",
        }
    }

    fn label(self, i18n: &I18nEntity) -> SharedString {
        let id = match self {
            Self::PasteAll => "editor-paste-all",
            Self::PasteSelection => "editor-paste-the-selected-text",
            Self::CommentOut => "editor-comment-out-original",
            Self::Unconfirmed => "translation-unconfirmed",
            Self::MovingTags => "translation-tags-from-original",
        };
        i18n.get(id).into_owned().into()
    }

    fn tip(self, i18n: &I18nEntity, cx: &App) -> SharedString {
        match self {
            Self::Unconfirmed => i18n
                .get("translation-unconfirmed-marks-the-selected-lines")
                .into_owned()
                .into(),
            Self::MovingTags => i18n
                .get("translation-tags-from-original-the-translation")
                .into_owned()
                .into(),
            _ => {
                let label = self.label(i18n);
                match cx.try_global::<KeymapHandle>() {
                    Some(keymap) => keymap
                        .0
                        .read(cx)
                        .tooltip_with_gesture(
                            &label,
                            self.id(),
                            Some(HotkeyWindow::Editor),
                            i18n.runtime(),
                        )
                        .into(),
                    None => label,
                }
            }
        }
    }

    fn shortcut(self, cx: &App) -> String {
        cx.try_global::<KeymapHandle>()
            .filter(|_| self.takes_shortcut())
            .and_then(|keymap| {
                keymap
                    .0
                    .read(cx)
                    .display_shortcut_for(self.id(), Some(HotkeyWindow::Editor))
            })
            .unwrap_or_default()
    }

    fn enabled(self, cx: &App) -> bool {
        self == Self::MovingTags || active_original(cx).is_some()
    }

    fn checked(self, cx: &App) -> Option<bool> {
        match self {
            Self::Unconfirmed => {
                Some(active_original(cx).is_some_and(|(_, unconfirmed)| unconfirmed))
            }
            Self::MovingTags => Some(move_tags_on(cx)),
            _ => None,
        }
    }

    fn run(self, window: &mut Window, cx: &mut App) {
        if self == Self::MovingTags {
            set_move_tags(!move_tags_on(cx), cx);
        } else {
            let _ = CommandRegistry::dispatch_global(self.id(), &Value::Null, Some(window), cx);
        }
    }

    fn button(self, i18n: &I18nEntity, cx: &App) -> ToolButton {
        ToolButton::new(self.id(), self.icon(), self.label(i18n))
            .tip(self.tip(i18n, cx))
            .no_focus()
            .checked(self.checked(cx).unwrap_or(false))
            .disabled(!self.enabled(cx))
            .on_click(move |event, window, cx| {
                let captured = self.takes_shortcut()
                    && event.modifiers().shift
                    && open_button_shortcut_gesture(
                        self.id(),
                        HotkeyWindow::Editor,
                        false,
                        window,
                        cx,
                    );
                if !captured {
                    self.run(window, cx);
                }
            })
    }

    fn menu_row(self, i18n: &I18nEntity, cx: &App) -> MenuItem {
        let mut row = LiteralMenuItem::new(self.id(), self.label(i18n))
            .icon(self.icon())
            .shortcut(self.shortcut(cx))
            .enabled(self.enabled(cx));
        if self.takes_shortcut() {
            row = row.gesture(HotkeyWindow::Editor, false);
        }
        if let Some(checked) = self.checked(cx) {
            row = row.checked(checked);
        }
        row.into()
    }
}

fn menu_rows(i18n: &I18nEntity, cx: &App) -> Vec<MenuItem> {
    let mut rows = Vec::with_capacity(OriginalTool::ALL.len() + 1);
    for tool in OriginalTool::ALL {
        if tool == OriginalTool::Unconfirmed {
            rows.push(MenuItem::Separator);
        }
        rows.push(tool.menu_row(i18n, cx));
    }
    rows
}

/// The Original text panel's header buttons, folded into "More options" when `room` is too narrow
/// for all five.
#[derive(Clone, Default)]
pub(crate) struct OriginalTextTools {
    more: Rc<Cell<Bounds<Pixels>>>,
}

impl OriginalTextTools {
    pub(crate) fn element(
        &self,
        i18n: &gpui::Entity<I18nEntity>,
        room: Option<f32>,
        cx: &App,
    ) -> AnyElement {
        if room.is_some_and(|room| room + 0.5 < BUTTONS_WIDTH) {
            return self.more_button(i18n, cx);
        }
        let dir = program_direction(cx);
        let texts = i18n.read(cx);
        let mut row = div()
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(SPACING));
        for tool in OriginalTool::ALL {
            let button = tool.button(texts, cx);
            row = if tool == OriginalTool::Unconfirmed {
                row.child(div().ms_for(dir, px(SPACING)).child(button))
            } else {
                row.child(button)
            };
        }
        row.into_any_element()
    }

    fn more_button(&self, i18n: &gpui::Entity<I18nEntity>, cx: &App) -> AnyElement {
        let label = i18n.read(cx).get("workspace-more-options").into_owned();
        let measured = self.more.clone();
        let more = self.more.clone();
        let i18n = i18n.clone();
        div()
            .relative()
            .child(
                ToolButton::new("original-text-more", "menu-more", label).on_click(
                    move |_, window, cx| {
                        let bounds = more.get();
                        let rows = menu_rows(i18n.read(cx), cx);
                        let i18n = i18n.clone();
                        let spec = ContextMenuSpec::new(bounds.bottom_left(), rows)
                            .below(bounds)
                            .on_activate(move |id, _, window, cx| {
                                let Some(tool) = OriginalTool::of_id(id) else {
                                    return false;
                                };
                                tool.run(window, cx);
                                let i18n = i18n.clone();
                                window.defer(cx, move |window, cx| {
                                    let rows = menu_rows(i18n.read(cx), cx);
                                    update_context_menu(window, cx, rows);
                                });
                                true
                            });
                        show_context_menu(window, cx, spec);
                    },
                ),
            )
            .child(
                canvas(move |bounds, _, _| measured.set(bounds), |_, _, _, _| {})
                    .absolute()
                    .inset_0(),
            )
            .into_any_element()
    }
}
