use gpui::{App, Entity};
use hikari_grid_core::{
    PasteConversion, column, copy_rows, delete_lines, paste_columns as core_paste_columns,
    paste_rows,
};
use hikari_shell::{DocumentSessionEntity, StatusBarHost};

pub const PASTE_COLUMN_COUNT: usize = 10;

pub const PASTE_COLUMN_BITS: [u32; PASTE_COLUMN_COUNT] = [
    column::LAYER,
    column::START,
    column::END,
    column::STYLE,
    column::ACTOR,
    column::MARGIN_LEFT,
    column::MARGIN_RIGHT,
    column::MARGIN_VERTICAL,
    column::EFFECT,
    column::TEXT,
];

/// Selection state for the Copy/Paste Columns chooser (columns 0..=9 matching ASS fields).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PasteColumnsState {
    open: bool,
    paste_mode: bool,
    mask: u32,
}

impl PasteColumnsState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn open(&mut self, paste_mode: bool) {
        self.open = true;
        self.paste_mode = paste_mode;
        self.mask = 0;
    }

    pub fn close(&mut self) {
        self.open = false;
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn paste_mode(&self) -> bool {
        self.paste_mode
    }

    pub fn mask(&self) -> u32 {
        self.mask
    }

    pub fn is_checked(&self, column_index: usize) -> bool {
        PASTE_COLUMN_BITS
            .get(column_index)
            .is_some_and(|bit| (self.mask & bit) != 0)
    }

    pub fn toggle_column(&mut self, column_index: usize) -> bool {
        let Some(&bit) = PASTE_COLUMN_BITS.get(column_index) else {
            return false;
        };
        self.mask ^= bit;
        (self.mask & bit) != 0
    }
}

/// Syncs `StatusBarHost` selection count segment from `session`.
pub fn sync_selection_status(
    session: &Entity<DocumentSessionEntity>,
    status_bar: &Entity<StatusBarHost>,
    cx: &mut App,
) {
    let selected = session.read(cx).selection().selected.len();
    status_bar.update(cx, |bar, cx| {
        bar.set_selection_counts(selected, 0, cx);
    });
}

/// Serializes the selected subtitle lines to clipboard text.
pub fn copy_selected_lines(session: &Entity<DocumentSessionEntity>, cx: &App) -> String {
    let bytes = copy_rows(session.read(cx).session());
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Pastes ASS lines or untimed plain-text lines before the first selected line and selects them.
pub fn paste_lines(
    session: &Entity<DocumentSessionEntity>,
    text: &str,
    status_bar: Option<&Entity<StatusBarHost>>,
    cx: &mut App,
) -> bool {
    let ok = session.update(cx, |entity, cx| {
        entity
            .update_session(cx, |s| {
                paste_rows(s, text.as_bytes(), None, &PasteConversion::default(), b"")
            })
            .is_ok()
    });
    if ok && let Some(bar) = status_bar {
        sync_selection_status(session, bar, cx);
    }
    ok
}

/// Copies the selected subtitle lines and deletes them from the active session.
pub fn cut_selected_lines(
    session: &Entity<DocumentSessionEntity>,
    status_bar: Option<&Entity<StatusBarHost>>,
    cx: &mut App,
) -> Option<String> {
    let copied = copy_selected_lines(session, cx);
    let ok = session.update(cx, |entity, cx| {
        entity.update_session(cx, delete_lines).is_ok()
    });
    if !ok {
        return None;
    }
    if let Some(bar) = status_bar {
        sync_selection_status(session, bar, cx);
    }
    Some(copied)
}

/// Pastes only the selected column bitmask from `text` over the active selection.
pub fn paste_columns(
    session: &Entity<DocumentSessionEntity>,
    text: &str,
    columns: u32,
    status_bar: Option<&Entity<StatusBarHost>>,
    cx: &mut App,
) -> bool {
    let ok = session.update(cx, |entity, cx| {
        entity
            .update_session(cx, |s| {
                core_paste_columns(
                    s,
                    text.as_bytes(),
                    columns,
                    None,
                    &PasteConversion::default(),
                    &[],
                )
            })
            .is_ok()
    });
    if ok && let Some(bar) = status_bar {
        sync_selection_status(session, bar, cx);
    }
    ok
}
