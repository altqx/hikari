use std::rc::Rc;

use gpui::{AnyView, App, Global};

use crate::menu_bar::MenuItem;

/// The line editor's Line text and its selection in bytes, which an AI action works on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EditedText {
    pub text: String,
    pub start: usize,
    pub end: usize,
}

/// What the AI adds to the line editor and the Grid, whose crates don't depend on it.
pub trait InlineAi {
    fn is_on(&self, cx: &App) -> bool;
    /// The strip over the line's text with the AI's waiting change to it.
    fn review_strip(&self, cx: &mut App) -> AnyView;
    /// The bar over the Grid that shows a running action and its result.
    fn progress_bar(&self, cx: &mut App) -> AnyView;
    /// An AI translation's progress and result, for the panel that shows the original text.
    fn translation_run(&self, cx: &mut App) -> AnyView;
    /// Remembers the text the line editor's next AI menu works on.
    fn set_edited_text(&self, edited: EditedText, cx: &mut App);
    fn menu_rows(&self, submenu: &'static str, cx: &mut App) -> Vec<MenuItem>;
}

#[derive(Clone)]
pub struct InlineAiHandle(pub Rc<dyn InlineAi>);

impl Global for InlineAiHandle {}

impl InlineAiHandle {
    pub fn when_on(cx: &App) -> Option<Rc<dyn InlineAi>> {
        cx.try_global::<Self>()
            .map(|handle| Rc::clone(&handle.0))
            .filter(|ai| ai.is_on(cx))
    }
}

/// The "AI actions" submenu of the line editor's and the Grid's context menus. Their AI menus, which
/// `GLOBAL_AI_ACTIONS` opens where the keyboard is, have the same rows.
pub const EDITOR_AI_SUBMENU: &str = "editor-ai-actions";
pub const GRID_AI_SUBMENU: &str = "grid-ai-actions";

/// Opens the line editor's AI menu; answers `false` while its Line text hasn't the keyboard.
pub const EDITOR_AI_MENU: &str = "editor.ai_menu";
pub const GRID_AI_MENU: &str = "grid.ai_menu";
