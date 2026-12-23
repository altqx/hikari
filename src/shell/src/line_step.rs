use gpui::{App, Context, Entity, SharedString};
use hikari_document::Selection;
use hikari_i18n::{FluentArgs, FluentValue};
use hikari_subtitle::LineId;

use crate::adapters::{DocumentSessionEntity, I18nEntity};
use crate::shown_lines::shown_lines;

/// Where "Step through lines" goes from the active line, past lines the Grid doesn't show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineStep {
    pub from: LineId,
    pub from_number: usize,
    pub next: Option<(LineId, usize)>,
}

impl LineStep {
    pub fn of(session: &Entity<DocumentSessionEntity>, forward: bool, cx: &App) -> Option<Self> {
        let session = session.read(cx).session();
        let from = session.selection().active?;
        let shown = shown_lines(cx);
        let stops: Vec<(LineId, usize)> = session
            .document()
            .lines()
            .zip(1..)
            .map(|(line, number)| (line.id, number))
            .collect();
        let at = stops.iter().position(|(id, _)| *id == from)?;
        let is_shown =
            |stop: &&(LineId, usize)| shown.as_ref().is_none_or(|shown| shown.contains(&stop.0));
        let next = if !is_shown(&&stops[at]) {
            stops.iter().find(is_shown).filter(|_| forward)
        } else if forward {
            stops[at + 1..].iter().find(is_shown)
        } else {
            stops[..at].iter().rev().find(is_shown)
        };
        Some(Self {
            from,
            from_number: stops[at].1,
            next: next.copied(),
        })
    }

    /// Says what Enter does with the style `name`.
    pub fn foot(&self, name: String, i18n: &I18nEntity) -> SharedString {
        let mut args = FluentArgs::new();
        args.set("arg1", FluentValue::from(name));
        args.set("arg2", FluentValue::from(self.from_number as i64));
        let key = match self.next {
            Some((_, number)) => {
                args.set("arg3", FluentValue::from(number as i64));
                "styles-enter-applies-to-line-and"
            }
            None => "styles-enter-applies-to-line",
        };
        i18n.format(key, &args).into()
    }
}

/// Makes `line` the active and only selected one.
pub fn select_only(
    session: &mut DocumentSessionEntity,
    line: LineId,
    cx: &mut Context<DocumentSessionEntity>,
) {
    let selection = Selection {
        active: Some(line),
        anchor: Some(line),
        extent: None,
        selected: [line].into(),
    };
    session.set_selection(selection, cx);
}
