use std::collections::HashMap;
use std::rc::Rc;

use gpui::{AnyView, App, Bounds, Entity, Global, Pixels, Window};
use hikari_document::{ContentId, DocumentId, Line, LineId, SharedLine};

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

/// A Line with a waiting AI change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaitingLine {
    /// The Line before the first waiting change; none for a Line the AI added.
    pub before: Option<Line>,
    /// Whether the user has edited the Line since.
    pub edited_since: bool,
}

/// The Lines of the open Documents whose AI changes wait for the user's review.
#[derive(Default)]
pub struct LinesToReview(HashMap<DocumentId, HashMap<LineId, WaitingLine>>);

impl LinesToReview {
    pub fn of(&self, document: DocumentId) -> Option<&HashMap<LineId, WaitingLine>> {
        self.0.get(&document)
    }

    /// Answers whether that changed anything.
    pub fn replace(&mut self, lines: HashMap<DocumentId, HashMap<LineId, WaitingLine>>) -> bool {
        let is_new = self.0 != lines;
        self.0 = lines;
        is_new
    }
}

pub struct LinesToReviewHandle(pub Entity<LinesToReview>);

impl Global for LinesToReviewHandle {}

/// The history steps AI made in the open Documents, with the number of the turn a step began.
#[derive(Default)]
pub struct AiSteps(HashMap<DocumentId, HashMap<ContentId, Option<usize>>>);

impl AiSteps {
    pub fn of(&self, document: DocumentId) -> Option<&HashMap<ContentId, Option<usize>>> {
        self.0.get(&document)
    }

    /// Answers whether that changed anything.
    pub fn replace(
        &mut self,
        steps: HashMap<DocumentId, HashMap<ContentId, Option<usize>>>,
    ) -> bool {
        let is_new = self.0 != steps;
        self.0 = steps;
        is_new
    }
}

pub struct AiStepsHandle(pub Entity<AiSteps>);

impl Global for AiStepsHandle {}

/// The "AI actions" submenu of the line editor's and the Grid's context menus. Their AI menus, which
/// `GLOBAL_AI_ACTIONS` opens where the keyboard is, have the same rows.
pub const EDITOR_AI_SUBMENU: &str = "editor-ai-actions";
pub const GRID_AI_SUBMENU: &str = "grid-ai-actions";

/// Opens the line editor's AI menu; answers `false` while its Line text hasn't the keyboard.
pub const EDITOR_AI_MENU: &str = "editor.ai_menu";
pub const GRID_AI_MENU: &str = "grid.ai_menu";

/// Opens the contextual `Ctrl+K` / Grid selection AI quick-action popover.
pub const GRID_AI_QUICK_ACTIONS: &str = "grid.ai_quick_actions";
pub const QUICK_ACTIONS_OVERLAY_ID: &str = "ai-quick-actions";

/// Snapshot of the Grid/Editor selection and active playhead timestamp passed to the `Ctrl+K`
/// contextual quick-action popover.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct QuickActionContext {
    pub document_id: Option<DocumentId>,
    pub selected_line_ids: Vec<LineId>,
    pub selected_lines_preview: Vec<(LineId, String)>,
    pub playhead_ms: Option<i64>,
    pub anchor: Bounds<Pixels>,
}

impl QuickActionContext {
    pub fn add_lines<'a>(&mut self, lines: impl IntoIterator<Item = &'a SharedLine>) {
        const MAX_PREVIEW_LINES: usize = 64;
        const MAX_PREVIEW_BYTES: usize = 512;

        for line in lines {
            self.selected_line_ids.push(line.id);
            if self.selected_lines_preview.len() < MAX_PREVIEW_LINES {
                let raw = String::from_utf8_lossy(&line.text);
                let preview = &raw[..raw.floor_char_boundary(MAX_PREVIEW_BYTES)];
                self.selected_lines_preview
                    .push((line.id, preview.to_owned()));
            }
        }
    }
}

/// Host installed by `hikari-ai-ui` so Grid and Editor can open the contextual AI quick-action
/// popover without depending on L3 `hikari-ai-ui`.
pub trait QuickActionsHost {
    fn is_on(&self, cx: &App) -> bool;
    fn open(&self, context: QuickActionContext, window: &mut Window, cx: &mut App);
}

#[derive(Clone)]
pub struct QuickActionsHandle(pub Rc<dyn QuickActionsHost>);

impl Global for QuickActionsHandle {}

impl QuickActionsHandle {
    pub fn when_on(cx: &App) -> Option<Rc<dyn QuickActionsHost>> {
        cx.try_global::<Self>()
            .map(|handle| Rc::clone(&handle.0))
            .filter(|host| host.is_on(cx))
    }
}
