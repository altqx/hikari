use gpui::{
    AnyElement, App, Div, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, accesskit, div,
    prelude::FluentBuilder as _, px,
};
use hikari_shell::controls::{ControlColours, rgba};
use hikari_shell::{LocaleDirectionExt as _, UiFont, active_theme};
use hikari_vcs::{AssLineSnapshot, MergeAnswer, MergeConflict, MergeSide};

use super::super::changes::cells::{self, Column};
use super::super::panel::direction;
use super::super::text::tr;

const GAP: f32 = 8.0;

/// The names over the three columns: the version both came from, yours and theirs.
#[derive(Clone)]
pub(super) struct SideNames(pub [SharedString; 3]);

fn sides(conflict: &MergeConflict) -> [&Option<MergeSide>; 3] {
    [&conflict.base, &conflict.yours, &conflict.theirs]
}

/// Whether the versions differ in more than their Lines' fields can show.
fn shows_text(conflict: &MergeConflict) -> bool {
    let there: Vec<&MergeSide> = sides(conflict).into_iter().flatten().collect();
    let differs_as_text = |a: &MergeSide, b: &MergeSide| match (&a.line, &b.line) {
        (Some(line), Some(other)) => line.semantic_eq(other) && a.text != b.text,
        _ => true,
    };
    let mut pairs = there.windows(2);
    there.iter().any(|side| side.line.is_none())
        || pairs.any(|pair| differs_as_text(pair[0], pair[1]))
}

fn columns(conflict: &MergeConflict) -> Vec<Column> {
    let there = sides(conflict).into_iter().flatten();
    let lines: Vec<&AssLineSnapshot> = there.filter_map(|side| side.line.as_ref()).collect();
    cells::columns_of(&lines)
}

pub(super) fn resolved_text(answer: Option<&MergeAnswer>) -> &'static str {
    match answer {
        None => "source-control-merge-unresolved",
        Some(MergeAnswer::Yours) => "source-control-merge-resolved-yours",
        Some(MergeAnswer::Theirs) => "source-control-merge-resolved-theirs",
        Some(MergeAnswer::Both) => "source-control-merge-resolved-both",
        Some(MergeAnswer::Custom(_)) => "source-control-merge-resolved-edited",
    }
}

/// The three versions side by side, with the ones that `answer` keeps filled.
pub(super) fn versions(
    conflict: &MergeConflict,
    names: &SideNames,
    answer: Option<&MergeAnswer>,
    cx: &App,
) -> Div {
    let kept = [
        false,
        matches!(answer, Some(MergeAnswer::Yours | MergeAnswer::Both)),
        matches!(answer, Some(MergeAnswer::Theirs | MergeAnswer::Both)),
    ];
    let as_text = shows_text(conflict);
    let columns = columns(conflict);
    let base = conflict.base.as_ref();
    let all = sides(conflict).into_iter().zip(&names.0).zip(kept);
    let all = all.enumerate().map(|(index, ((side, name), is_kept))| {
        let was = base.filter(|_| index > 0);
        let content = match side {
            None if index == 0 => missing("source-control-merge-absent", cx),
            None => missing("source-control-merge-removed", cx),
            Some(side) => match (&side.line, as_text) {
                (Some(line), false) => {
                    let was = was.and_then(|was| was.line.as_ref());
                    cells::version(line, was, &columns, cx).into_any_element()
                }
                _ => cells::version_of_text(&side.text, was.map(|was| &*was.text), cx)
                    .font_family(UiFont::mono_family(cx))
                    .into_any_element(),
            },
        };
        version(index, name.clone(), content, is_kept, cx)
    });
    div()
        .flex()
        .flex_row_for(direction(cx))
        .gap(px(GAP))
        .children(all)
}

fn missing(text: &'static str, cx: &App) -> AnyElement {
    let c = ControlColours::active(cx);
    div()
        .text_color(rgba(c.muted))
        .child(tr(cx, text))
        .into_any_element()
}

fn version(
    index: usize,
    name: SharedString,
    content: AnyElement,
    is_kept: bool,
    cx: &App,
) -> gpui::Stateful<Div> {
    let c = ControlColours::active(cx);
    let kept = active_theme(cx).success_fill();
    div()
        .id(("version", index))
        .role(accesskit::Role::Group)
        .aria_label(name.clone())
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .p(px(GAP))
        .border_1()
        .border_color(rgba(c.line))
        .when(is_kept, |side| side.bg(rgba(kept)))
        .child(
            div()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_color(rgba(c.muted))
                .child(name),
        )
        .child(content)
}
