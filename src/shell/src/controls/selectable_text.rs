use std::ops::Range;
use std::rc::Rc;

use gpui::{
    App, ElementId, HighlightStyle, MouseButton, MouseDownEvent, Pixels, Point, RenderOnce,
    SharedString, StyledText, TextLayout, Window, combine_highlights, div, prelude::*,
};

use super::range::window_drag_listeners;
use super::style::{ControlColours, rgba};

/// What the mouse has chosen in a text that can't be edited.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TextSelection {
    anchor: usize,
    head: usize,
}

impl TextSelection {
    pub fn all(text: &str) -> Self {
        Self {
            anchor: 0,
            head: text.len(),
        }
    }

    /// A press at `ix`: a place, on the second click its word, on the third everything. With
    /// `extended`, the selection Shift was held for, that one reaches to `ix` instead.
    pub fn pressed(text: &str, ix: usize, clicks: usize, extended: Option<Self>) -> Self {
        if let Some(selection) = extended {
            return Self {
                head: ix,
                ..selection
            };
        }
        let range = match clicks {
            2 => word_at(text, ix),
            n if n >= 3 => 0..text.len(),
            _ => ix..ix,
        };
        Self {
            anchor: range.start,
            head: range.end,
        }
    }

    pub fn dragged_to(self, ix: usize) -> Self {
        Self { head: ix, ..self }
    }

    pub fn range(&self) -> Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }

    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }

    pub fn of<'a>(&self, text: &'a str) -> Option<&'a str> {
        text.get(self.range()).filter(|chosen| !chosen.is_empty())
    }
}

fn word_at(text: &str, ix: usize) -> Range<usize> {
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let ix = ix.min(text.len());
    let start = text[..ix]
        .char_indices()
        .rev()
        .take_while(|(_, c)| is_word(*c))
        .last()
        .map_or(ix, |(i, _)| i);
    let end = text[ix..]
        .char_indices()
        .find(|(_, c)| !is_word(*c))
        .map_or(text.len(), |(i, _)| ix + i);
    start..end
}

/// The place in the text nearest to `at`.
pub fn text_index_at(layout: &TextLayout, at: Point<Pixels>) -> usize {
    match layout.index_for_position(at) {
        Ok(ix) | Err(ix) => ix,
    }
}

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
fn offer_to_middle_click(chosen: &str, cx: &App) {
    cx.write_to_primary(gpui::ClipboardItem::new_string(chosen.to_owned()));
}

#[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
fn offer_to_middle_click(_: &str, _: &App) {}

type SelectionHandler = Rc<dyn Fn(TextSelection, &mut Window, &mut App)>;

/// Text to read that the mouse can select, as QML's `TextEdit { readOnly; selectByMouse }`. Its
/// owner keeps the selection and copies it.
#[derive(IntoElement)]
pub struct SelectableText {
    id: ElementId,
    text: SharedString,
    highlights: Vec<(Range<usize>, HighlightStyle)>,
    selection: Option<TextSelection>,
    on_select: SelectionHandler,
}

impl SelectableText {
    pub fn new(
        id: impl Into<ElementId>,
        text: impl Into<SharedString>,
        selection: Option<TextSelection>,
        on_select: impl Fn(TextSelection, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            text: text.into(),
            highlights: Vec::new(),
            selection,
            on_select: Rc::new(on_select),
        }
    }

    pub fn highlight(mut self, range: Range<usize>, style: HighlightStyle) -> Self {
        self.highlights.push((range, style));
        self
    }
}

impl RenderOnce for SelectableText {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let colours = ControlColours::active(cx);
        let chosen = HighlightStyle {
            color: Some(rgba(colours.on_accent).into()),
            background_color: Some(rgba(colours.accent).into()),
            ..HighlightStyle::default()
        };
        let selected = self.selection.map(|selection| (selection.range(), chosen));
        let styled = StyledText::new(self.text.clone())
            .with_highlights(combine_highlights(self.highlights, selected));
        let layout = styled.layout().clone();
        let drag = window.use_keyed_state(self.id.clone(), cx, |_, _| None::<TextSelection>);

        let (text, selection) = (self.text, self.selection);
        let (pressed, press_layout) = (drag.clone(), layout.clone());
        let on_press = Rc::clone(&self.on_select);
        let (moved, on_move) = (drag.clone(), self.on_select);
        let released_text = text.clone();
        div()
            .id(self.id)
            .w_full()
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                move |event: &MouseDownEvent, window, cx| {
                    let ix = text_index_at(&press_layout, event.position);
                    let extended = selection.filter(|_| event.modifiers.shift);
                    let new = TextSelection::pressed(&text, ix, event.click_count, extended);
                    pressed.update(cx, |drag, _| *drag = Some(new));
                    on_press(new, window, cx);
                },
            )
            .child(styled)
            .child(window_drag_listeners(
                move |at, window, cx| {
                    let Some(selection) = *moved.read(cx) else {
                        return;
                    };
                    let new = selection.dragged_to(text_index_at(&layout, at));
                    if new != selection {
                        moved.update(cx, |drag, _| *drag = Some(new));
                        on_move(new, window, cx);
                    }
                },
                move |_, cx| {
                    let released = drag.update(cx, |drag, _| drag.take());
                    if let Some(chosen) = released.and_then(|s| s.of(&released_text)) {
                        offer_to_middle_click(chosen, cx);
                    }
                },
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::TextSelection;

    #[test]
    fn clicks_choose_a_place_a_word_or_everything_and_shift_extends() {
        let text = "Ünïcode file_name.ass";
        let name = text.find("file").expect("name");
        let press = |clicks, extended| TextSelection::pressed(text, name + 2, clicks, extended);
        assert_eq!(press(1, None).of(text), None);
        assert_eq!(press(2, None).of(text), Some("file_name"));
        assert_eq!(press(3, None).of(text), Some(text));
        let from_start = TextSelection::pressed(text, 0, 1, None);
        assert_eq!(press(1, Some(from_start)).of(text), Some("Ünïcode fi"));
        let backwards = press(1, None).dragged_to(0);
        assert_eq!(backwards.of(text), Some("Ünïcode fi"));
    }
}
