use gpui::{App, Entity, SharedString};
use hikari_i18n::FluentArgs;
use hikari_shell::I18nEntity;

use crate::occurrences::AlsoInRow;

/// One entry of the reference grid's context menu, in qt-final's order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReferenceMenuItem {
    Copy {
        label: SharedString,
        shortcut: SharedString,
    },
    Separator,
    Heading(SharedString),
    Occurrence {
        index: usize,
        label: SharedString,
        checked: bool,
    },
    NoOccurrences(SharedString),
}

/// Copy, a separator, then "Also in" with one radio row per occurrence, or "No other occurrences".
pub fn context_menu(
    rows: &[AlsoInRow],
    i18n: &Entity<I18nEntity>,
    cx: &App,
) -> Vec<ReferenceMenuItem> {
    let i18n = i18n.read(cx);
    let text = |id: &str| SharedString::from(i18n.get(id).into_owned());
    let mut items = vec![
        ReferenceMenuItem::Copy {
            label: text("reference-copy"),
            shortcut: "Ctrl+C".into(),
        },
        ReferenceMenuItem::Separator,
    ];
    if rows.is_empty() {
        items.push(ReferenceMenuItem::NoOccurrences(text(
            "reference-no-other-occurrences",
        )));
        return items;
    }
    items.push(ReferenceMenuItem::Heading(text("reference-also-in")));
    let untitled = i18n.get("documents-untitled").into_owned();
    for (index, row) in rows.iter().enumerate() {
        let mut args = FluentArgs::new();
        args.set(
            "arg1",
            row.title.clone().unwrap_or_else(|| untitled.clone()),
        );
        args.set("arg2", (row.occurrence.row + 1) as i64);
        items.push(ReferenceMenuItem::Occurrence {
            index,
            label: i18n.format("reference-line", &args).into(),
            checked: row.checked,
        });
    }
    items
}
