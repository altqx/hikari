//! The Style editor's fields that only a `.hss` has.

use gpui::{Context, IntoElement, SharedString, Window};
use hikari_document::{Command, DocumentSession, SubtitleDocument};
use hikari_hss::TextDirection;
use hikari_hss_session::{HssBinding, set_style_direction};
use hikari_shell::controls::{CheckBox, ComboBox};
use hikari_tools::style_manager::{document_styles, style_field};

use crate::style_manager_panel::StyleManagerView;

const DIRECTIONS: [(TextDirection, &str); 3] = [
    (TextDirection::Auto, "styles-direction-automatic"),
    (TextDirection::Ltr, "styles-direction-left-to-right"),
    (TextDirection::Rtl, "styles-direction-right-to-left"),
];
const VERTICAL: &[u8] = b"@";

/// The direction that styles of a file have in common.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SharedDirection {
    One(TextDirection),
    Several,
}

impl StyleManagerView {
    /// The direction to show, or `None` when the edited style isn't in a `.hss`.
    pub(crate) fn shown_direction(&self, cx: &gpui::App) -> Option<SharedDirection> {
        if self.editor.in_store {
            return None;
        }
        let session = self.active_session(cx)?;
        let session = session.read(cx).session();
        let binding = HssBinding::of(session.document())?;
        if let Some(chosen) = self.editor.direction {
            return Some(SharedDirection::One(chosen));
        }
        let mut held = self
            .direction_names(session)
            .into_iter()
            .map(|name| binding.style_direction(&name));
        let first = held.next().unwrap_or_default();
        Some(if held.all(|other| other == first) {
            SharedDirection::One(first)
        } else {
            SharedDirection::Several
        })
    }

    /// The styles the shown direction is read from: the edited ones, or the one a new style copies.
    fn direction_names(&self, session: &DocumentSession) -> Vec<Vec<u8>> {
        if self.edits_several() {
            let styles = document_styles(session).unwrap_or_default();
            let chosen = self.selected_rows(false).iter();
            return chosen
                .filter_map(|&row| Some(styles.get(row)?.name.clone()))
                .collect();
        }
        let edited = self.editor.original.as_ref().map(|style| &style.name);
        let from = edited.or(self.editor.copy_of.as_ref());
        from.into_iter().cloned().collect()
    }

    pub(crate) fn direction_box(
        &self,
        shown: SharedDirection,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let items = DIRECTIONS.map(|(_, key)| self.t(key, cx)).to_vec();
        let current = match shown {
            SharedDirection::One(shown) => DIRECTIONS.iter().position(|(held, _)| *held == shown),
            SharedDirection::Several => None,
        };
        let view = cx.weak_entity();
        ComboBox::new("styleDirection", items, current)
            .aria_label(self.t("styles-text-direction", cx))
            .on_select(move |index, _, cx| {
                let _ = view.update(cx, |this, cx| {
                    this.editor.direction = None;
                    let chosen = DIRECTIONS[index].0;
                    if this.shown_direction(cx) != Some(SharedDirection::One(chosen)) {
                        this.editor.direction = Some(chosen);
                    }
                    this.edited(0, cx);
                });
            })
    }

    pub(crate) fn vertical_box(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let label: SharedString = self.t("styles-vertical-text", cx);
        let view = cx.weak_entity();
        CheckBox::new("styleVertical", label)
            .checked(self.editor.draft.fontname.starts_with(VERTICAL))
            .disabled(self.editor.mixed & style_field::FONT_NAME != 0)
            .on_toggle(move |on, window, cx| {
                let _ = view.update(cx, |this, cx| this.set_vertical(on, window, cx));
            })
    }

    /// ASS asks for vertical text with an `@` before the font's name.
    fn set_vertical(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        let font = &mut self.editor.draft.fontname;
        let plain = font.strip_prefix(VERTICAL).unwrap_or(font).to_vec();
        *font = if on {
            [VERTICAL, &plain].concat()
        } else {
            plain
        };
        self.edited(style_field::FONT_NAME, cx);
        self.load_widgets(window, cx);
    }
}

/// Gives the styles named `names` the direction `chosen`.
pub(crate) fn choose_direction(
    session: &mut DocumentSession,
    names: &[Vec<u8>],
    chosen: TextDirection,
) -> bool {
    let command = Command::new(
        "Style editing",
        session.revision(),
        Default::default(),
        false,
        |document: &mut SubtitleDocument| {
            let mut names = names.iter();
            names.all(|name| set_style_direction(document, name, chosen).is_ok())
        },
    );
    session.run(command).is_ok()
}
