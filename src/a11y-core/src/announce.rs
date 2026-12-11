/// Politeness level for screen-reader live-region announcements.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LivePoliteness {
    Polite,
    Assertive,
}

/// One queued screen-reader announcement.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingAnnouncement {
    pub text: String,
    pub politeness: LivePoliteness,
}

/// Tracks grid selection counts so selection announcements fire only when counts change,
/// never before cell focus moves.
#[derive(Clone, Debug, Default)]
pub struct GridAnnouncementTracker {
    last_selection: Option<(usize, usize)>,
}

impl GridAnnouncementTracker {
    pub fn new() -> Self {
        Self {
            last_selection: None,
        }
    }

    pub fn reset(&mut self) {
        self.last_selection = None;
    }

    /// Returns a polite announcement only when `(shown_selected, hidden_selected)` changed
    /// since the previous update and `format_selection` returns non-empty text.
    pub fn on_selection_update(
        &mut self,
        shown_selected: usize,
        hidden_selected: usize,
        format_selection: impl FnOnce(usize, usize) -> String,
    ) -> Option<PendingAnnouncement> {
        let counts = (shown_selected, hidden_selected);
        if self.last_selection == Some(counts) {
            return None;
        }
        self.last_selection = Some(counts);
        let text = format_selection(shown_selected, hidden_selected);
        if text.is_empty() {
            return None;
        }
        Some(PendingAnnouncement {
            text,
            politeness: LivePoliteness::Polite,
        })
    }

    /// Zero-allocation fast path: returns `None` immediately when `active` is `false`.
    #[inline]
    pub fn on_selection_update_if_active(
        &mut self,
        active: bool,
        shown_selected: usize,
        hidden_selected: usize,
        format_selection: impl FnOnce(usize, usize) -> String,
    ) -> Option<PendingAnnouncement> {
        if !active {
            return None;
        }
        self.on_selection_update(shown_selected, hidden_selected, format_selection)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn format_count(shown: usize, hidden: usize) -> String {
        if shown == 0 && hidden == 0 {
            return String::new();
        }
        if hidden == 0 {
            format!("{shown} selected")
        } else {
            format!("{shown} selected ({hidden} hidden)")
        }
    }

    #[test]
    fn announces_only_when_counts_change() {
        let mut tracker = GridAnnouncementTracker::new();
        let first = tracker.on_selection_update(1, 0, format_count);
        assert_eq!(
            first,
            Some(PendingAnnouncement {
                text: "1 selected".into(),
                politeness: LivePoliteness::Polite,
            })
        );
        let same = tracker.on_selection_update(1, 0, format_count);
        assert_eq!(same, None);

        let changed = tracker.on_selection_update(2, 1, format_count);
        assert_eq!(
            changed,
            Some(PendingAnnouncement {
                text: "2 selected (1 hidden)".into(),
                politeness: LivePoliteness::Polite,
            })
        );
    }

    #[test]
    fn inactive_path_does_not_call_formatter_or_mutate() {
        let mut tracker = GridAnnouncementTracker::new();
        let mut called = false;
        let out = tracker.on_selection_update_if_active(false, 1, 0, |_, _| {
            called = true;
            "1 selected".into()
        });
        assert_eq!(out, None);
        assert!(!called);

        let active_out = tracker.on_selection_update_if_active(true, 1, 0, format_count);
        assert_eq!(active_out.map(|a| a.text), Some(String::from("1 selected")));
    }
}
