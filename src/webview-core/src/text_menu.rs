use std::sync::Arc;

/// A text field of a page wants HikariSub's text menu.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageTextMenu {
    /// Where it opens, as parts of the page's width and height.
    pub at: (f32, f32),
    pub can_undo: bool,
    pub can_redo: bool,
    pub can_copy: bool,
    pub can_paste: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageTextCommand {
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    Delete,
    SelectAll,
}

impl PageTextCommand {
    pub const ALL: [Self; 7] = [
        Self::Undo,
        Self::Redo,
        Self::Cut,
        Self::Copy,
        Self::Paste,
        Self::Delete,
        Self::SelectAll,
    ];
}

pub type TextMenuCallback = Arc<dyn Fn(PageTextMenu) + Send + Sync>;
