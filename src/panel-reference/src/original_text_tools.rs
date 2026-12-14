use gpui::{App, Context, Entity, EventEmitter, Render, SharedString, Window, div, prelude::*, px};
use hikari_shell::I18nEntity;

use crate::tool_button::{TOOL_BUTTON_SIZE, icon_tool_button};

const BUTTON_SPACING: f32 = 4.0;
const TOGGLE_GROUP_MARGIN: f32 = 4.0;

/// One action of the Original text tools row, in qt-final's order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OriginalTextCommand {
    PasteAll,
    PasteSelection,
    CommentOut,
    ToggleUnconfirmed,
    SetMoveTags(bool),
}

impl OriginalTextCommand {
    /// The hotkey command a bound gesture runs first; qt-final falls back to the editor call without one.
    pub const fn hotkey_command_id(self) -> Option<&'static str> {
        match self {
            Self::PasteAll => Some("EDITBOX_PASTE_ALL_TO_TRANSLATION"),
            Self::PasteSelection => Some("EDITBOX_PASTE_SELECTION_TO_TRANSLATION"),
            Self::CommentOut => Some("EDITBOX_HIDE_ORIGINAL"),
            Self::ToggleUnconfirmed | Self::SetMoveTags(_) => None,
        }
    }
}

/// Editor state the row reflects.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OriginalTextState {
    pub editable: bool,
    pub unconfirmed: bool,
    pub move_tags: bool,
}

/// Width of the five buttons laid out in a row.
pub const ORIGINAL_TEXT_TOOLS_WIDTH: f32 =
    5.0 * TOOL_BUTTON_SIZE + 4.0 * BUTTON_SPACING + TOGGLE_GROUP_MARGIN;

/// Width of the folded row: the "More options" button alone.
pub const ORIGINAL_TEXT_TOOLS_FOLDED_WIDTH: f32 = TOOL_BUTTON_SIZE;

/// qt-final folds the row into "More options" once the header gives it less than the full width.
pub fn folds_at(room: f32) -> bool {
    room + 0.5 < ORIGINAL_TEXT_TOOLS_WIDTH
}

/// The Original text header row: Paste all, Paste the selected text, Comment out original,
/// Unconfirmed and Tags from original. The host runs each emitted [`OriginalTextCommand`].
pub struct OriginalTextTools {
    i18n: Entity<I18nEntity>,
    state: OriginalTextState,
    room: Option<f32>,
}

/// Asks the host to open the "More options" menu holding the folded row's commands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OpenMoreOptions;

impl EventEmitter<OriginalTextCommand> for OriginalTextTools {}
impl EventEmitter<OpenMoreOptions> for OriginalTextTools {}

impl OriginalTextTools {
    pub fn new(i18n: Entity<I18nEntity>) -> Self {
        Self {
            i18n,
            state: OriginalTextState::default(),
            room: None,
        }
    }

    pub fn state(&self) -> OriginalTextState {
        self.state
    }

    pub fn set_state(&mut self, state: OriginalTextState, cx: &mut Context<Self>) {
        if self.state != state {
            self.state = state;
            cx.notify();
        }
    }

    pub fn set_room(&mut self, room: Option<f32>, cx: &mut Context<Self>) {
        if self.room != room {
            self.room = room;
            cx.notify();
        }
    }

    pub fn folded(&self) -> bool {
        self.room.is_some_and(folds_at)
    }

    pub fn label(
        command: OriginalTextCommand,
        cx: &App,
        i18n: &Entity<I18nEntity>,
    ) -> SharedString {
        let id = match command {
            OriginalTextCommand::PasteAll => "editor-paste-all",
            OriginalTextCommand::PasteSelection => "editor-paste-the-selected-text",
            OriginalTextCommand::CommentOut => "editor-comment-out-original",
            OriginalTextCommand::ToggleUnconfirmed => "translation-unconfirmed",
            OriginalTextCommand::SetMoveTags(_) => "translation-tags-from-original",
        };
        i18n.read(cx).get(id).into_owned().into()
    }

    fn button(
        &self,
        id: &'static str,
        icon_role: &'static str,
        command: OriginalTextCommand,
        checked: Option<bool>,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let label = Self::label(command, cx, &self.i18n);
        let this = cx.entity().downgrade();
        icon_tool_button(
            id,
            icon_role,
            label,
            checked,
            enabled,
            move |_, _, cx| {
                this.update(cx, |_, cx| cx.emit(command)).ok();
            },
            cx,
        )
    }
}

impl Render for OriginalTextTools {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let OriginalTextState {
            editable,
            unconfirmed,
            move_tags,
        } = self.state;
        if self.folded() {
            let label: SharedString = self
                .i18n
                .read(cx)
                .get("workspace-more-options")
                .into_owned()
                .into();
            let this = cx.entity().downgrade();
            return div().child(icon_tool_button(
                "originalTextMore",
                "menu-more",
                label,
                None,
                true,
                move |_, _, cx| {
                    this.update(cx, |_, cx| cx.emit(OpenMoreOptions)).ok();
                },
                cx,
            ));
        }
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(BUTTON_SPACING))
            .child(self.button(
                "originalPasteAll",
                "paste-translation",
                OriginalTextCommand::PasteAll,
                None,
                editable,
                cx,
            ))
            .child(self.button(
                "originalPasteSelection",
                "paste-selection-translation",
                OriginalTextCommand::PasteSelection,
                None,
                editable,
                cx,
            ))
            .child(self.button(
                "originalCommentOut",
                "comment-original",
                OriginalTextCommand::CommentOut,
                None,
                editable,
                cx,
            ))
            .child(div().ml(px(TOGGLE_GROUP_MARGIN)).child(self.button(
                "originalNotConfirmed",
                "unconfirmed",
                OriginalTextCommand::ToggleUnconfirmed,
                Some(unconfirmed),
                editable,
                cx,
            )))
            .child(self.button(
                "originalMovingTags",
                "moving-tags",
                OriginalTextCommand::SetMoveTags(!move_tags),
                Some(move_tags),
                true,
                cx,
            ))
    }
}
