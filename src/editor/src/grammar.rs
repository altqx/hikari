use std::ops::Range;

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Window, div, px,
};
use hikari_document::DocumentSession;
use hikari_editor_core::{EditorTextRole, LineEditorState, utf16_range_to_utf8};
use hikari_grammar::replace_grammar;
use hikari_i18n::FluentArgs;
use hikari_shell::controls::{ControlColours, icon_element, rgba};
use hikari_shell::{
    GrammarMark, I18nHandle, LocaleDirectionExt as _, MenuItem, line_grammar, program_direction,
};

use crate::panel::EditorPanel;

const HEADER_TEXT_WIDTH: f32 = 340.0;
const ROW_PADDING: f32 = 6.0;

/// A grammar finding with the line text it was found in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GrammarFix {
    pub checked: String,
    pub mark: GrammarMark,
}

/// The findings of the text being edited, at the bytes of the text its field shows.
#[derive(Clone, Debug, Default)]
pub(crate) struct ShownGrammar {
    role: EditorTextRole,
    checked: String,
    marks: Vec<(Range<usize>, GrammarMark)>,
}

impl ShownGrammar {
    fn ranges(&self, role: EditorTextRole) -> Vec<Range<usize>> {
        if role != self.role {
            return Vec::new();
        }
        self.marks.iter().map(|(range, _)| range.clone()).collect()
    }

    pub(crate) fn at(&self, role: EditorTextRole, offset: usize) -> Option<GrammarFix> {
        if role != self.role {
            return None;
        }
        let inside = self.marks.iter().find(|(range, _)| range.contains(&offset));
        let (_, mark) =
            inside.or_else(|| self.marks.iter().find(|(range, _)| range.end == offset))?;
        Some(GrammarFix {
            checked: self.checked.clone(),
            mark: mark.clone(),
        })
    }
}

fn stored_text(
    state: &LineEditorState,
    session: &DocumentSession,
    role: EditorTextRole,
) -> Option<String> {
    let line = state.active_record(session)?;
    let bytes = match role {
        EditorTextRole::Original => line.text.as_slice(),
        EditorTextRole::Translation => line.translation(),
    };
    Some(String::from_utf8_lossy(bytes).into_owned())
}

impl EditorPanel {
    pub(crate) fn refresh_grammar(&mut self, cx: &mut Context<Self>) {
        self.shown_grammar = self.find_grammar(cx).unwrap_or_default();
        for role in [EditorTextRole::Original, EditorTextRole::Translation] {
            let ranges = self.shown_grammar.ranges(role);
            self.input_for(role)
                .update(cx, |input, cx| input.set_grammar_marks(ranges, cx));
        }
    }

    fn find_grammar(&self, cx: &mut App) -> Option<ShownGrammar> {
        let state = &self.state;
        if !state.has_line() || !state.text_state().is_spell_checked() {
            return None;
        }
        let (role, shown_text) = if state.translation_mode() {
            (EditorTextRole::Translation, state.translation_text())
        } else {
            (EditorTextRole::Original, state.text())
        };
        let document = self.active_session.as_ref()?;
        let format = document.read(cx).parts().format;
        let checked = stored_text(state, document.read(cx).session(), role)?;
        let found = line_grammar(self.settings_window, &checked, format, cx);
        let session = document.read(cx).session();
        let utf16 = |byte: usize| checked[..byte].encode_utf16().count();
        let marks = found
            .into_iter()
            .filter_map(|mark| {
                let stored = utf16(mark.range.start)..utf16(mark.range.end);
                let shown = state.shown_span(session, role, stored);
                (!shown.is_empty()).then(|| (utf16_range_to_utf8(shown_text, shown), mark))
            })
            .collect();
        Some(ShownGrammar {
            role,
            checked,
            marks,
        })
    }

    pub(crate) fn apply_grammar_fix(
        &mut self,
        role: EditorTextRole,
        fix: &GrammarFix,
        replacement: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(document) = self.active_session.clone() else {
            return false;
        };
        let state = &mut self.state;
        let caret = document.update(cx, |document, cx| {
            document.update_session(cx, |session| {
                let line = session.selection().active?;
                let caret = replace_grammar(
                    session,
                    line,
                    role == EditorTextRole::Translation,
                    &fix.checked,
                    fix.mark.checked.start,
                    fix.mark.checked.end,
                    replacement,
                )
                .ok()?;
                state.reload_from_session(session);
                Some(state.shown_span(session, role, caret..caret).start)
            })
        });
        let Some(caret) = caret else {
            return false;
        };
        self.show_fixed_text(role, cx);
        self.input_for(role).update(cx, |input, cx| {
            input.select_utf16(caret, caret, Some(window), cx);
        });
        true
    }
}

/// The first row of the text menu on a grammar mark: what is wrong, and the group of its rule.
struct GrammarHeader {
    message: SharedString,
    group: SharedString,
}

pub(crate) fn grammar_header(mark: &GrammarMark, cx: &mut App) -> MenuItem {
    let mut args = FluentArgs::new();
    args.set("arg1", mark.group_name.clone());
    let i18n = cx.global::<I18nHandle>().0.read(cx).runtime();
    let group = i18n.format("spelling-grammar-e0bd37ca", &args).into();
    let message = SharedString::from(mark.message.clone());
    let header: Entity<GrammarHeader> = cx.new(|_| GrammarHeader { message, group });
    MenuItem::view(header)
}

impl Render for GrammarHeader {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colours = ControlColours::active(cx);
        let icon: Option<AnyElement> =
            icon_element("spellchecker", 16.0, colours.text, false, window, cx);
        div()
            .flex()
            .flex_row_for(program_direction(cx))
            .items_start()
            .gap(px(8.0))
            .p(px(ROW_PADDING))
            .children(icon.map(|icon| div().flex_none().pt(px(1.0)).child(icon)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .max_w(px(HEADER_TEXT_WIDTH))
                    .whitespace_normal()
                    .child(
                        div()
                            .text_color(rgba(colours.text))
                            .child(self.message.clone()),
                    )
                    .child(
                        div()
                            .text_color(rgba(colours.muted))
                            .child(self.group.clone()),
                    ),
            )
    }
}
