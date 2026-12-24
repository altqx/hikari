use std::collections::HashMap;

use gpui::prelude::*;
use gpui::{App, Context, Entity, Global, SharedString, div, px, relative};
use hikari_a11y::ControlA11yExt as _;
use hikari_document::{DocumentId, DocumentSession};
use hikari_grid_core::{
    STATUS_CHOICES, ShowOnly, set_line_details, shared_detail, speakers, status_message,
};
use hikari_i18n::{FluentArgs, I18n};
use hikari_shell::controls::{ControlColours, rgba};
use hikari_shell::{CommandAvailability, CommandError, CommandRegistry, LiteralMenuItem, MenuItem};
use hikari_subtitle::{DetailsChange, LineId, LineStatus, LineVisibility};
use serde_json::{Value, json};

use crate::commands::{active_grid, active_session, edit, update_active_grid};
use crate::view::GridView;

const LINE_SPEAKER: &str = "grid.line_speaker";
const SET_SPEAKER: &str = "grid.set_line_speaker";
const SET_STATUS: &str = "grid.set_line_status";
const TOGGLE_FORCED: &str = "grid.toggle_line_forced";
const TOGGLE_SOUND: &str = "grid.toggle_line_sound_description";
const SHOW_ONLY_STATUS: &str = "grid.show_only_status";
const SHOW_ONLY_SPEAKER: &str = "grid.show_only_speaker";
const SHOW_ALL: &str = "grid.show_all_lines";

/// What the "Line details" rows tick; `None` where the selected Lines differ.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DetailsTicks {
    status: Option<Option<LineStatus>>,
    forced: Option<bool>,
    sound: Option<bool>,
}

impl DetailsTicks {
    /// `None` in a format that doesn't keep a Line's details.
    pub(crate) fn of(
        session: &DocumentSession,
        visible: Option<&dyn Fn(LineId) -> bool>,
    ) -> Option<Self> {
        session.document().keeps_line_details().then(|| Self {
            status: shared_detail(session, visible, |line| line.details.status),
            forced: shared_detail(session, visible, |line| line.details.forced),
            sound: shared_detail(session, visible, |line| line.details.sound),
        })
    }
}

fn status_args(status: Option<LineStatus>) -> Value {
    json!({ "status": status.map(LineStatus::as_str) })
}

fn status_of(args: &Value) -> Result<Option<LineStatus>, CommandError> {
    match args.get("status") {
        Some(Value::Null) => Ok(None),
        Some(Value::String(name)) => LineStatus::parse(name)
            .map(Some)
            .ok_or_else(|| CommandError::InvalidArgs("status".into())),
        _ => Err(CommandError::InvalidArgs("status".into())),
    }
}

fn speaker_of(args: &Value) -> Result<&str, CommandError> {
    let speaker = args.get("speaker").and_then(Value::as_str);
    speaker.ok_or_else(|| CommandError::InvalidArgs("speaker".into()))
}

/// The "Line details" rows of the Grid's row menu.
pub(crate) fn details_menu(i18n: &I18n, ticks: DetailsTicks) -> MenuItem {
    let statuses = STATUS_CHOICES
        .into_iter()
        .map(|status| {
            LiteralMenuItem::new(SET_STATUS, i18n.get(status_message(status)).into_owned())
                .args(status_args(status))
                .radio(ticks.status == Some(status))
                .into()
        })
        .collect();
    let check = |command: &'static str, label: &str, on: Option<bool>| {
        LiteralMenuItem::new(command, i18n.get(label).into_owned())
            .checked(on == Some(true))
            .into()
    };
    MenuItem::submenu(
        "grid.line_details",
        "grid-line-details",
        vec![
            MenuItem::command(LINE_SPEAKER, "grid-speaker-ask"),
            MenuItem::submenu("grid.line_status", "grid-status", statuses),
            check(TOGGLE_FORCED, "grid-forced", ticks.forced),
            check(TOGGLE_SOUND, "grid-sound-description", ticks.sound),
        ],
    )
}

/// The "Show only" rows of the Grid's ⋯ menu, for a file that keeps its Lines' details.
pub(crate) fn show_only_menu(cx: &App) -> Vec<MenuItem> {
    let (Some(grid), Some(session)) = (active_grid(cx), active_session(cx)) else {
        return Vec::new();
    };
    let document = session.read(cx).session().document();
    if !document.keeps_line_details() {
        return Vec::new();
    }
    let grid = grid.read(cx);
    let shown = grid.show_only();
    let named = |key: &str| grid.with_menu_i18n(cx, |i18n| i18n.get(key).into_owned());
    let mut names = vec![String::new()];
    names.extend(speakers(document));
    let speakers = names
        .into_iter()
        .map(|name| {
            let label = if name.is_empty() {
                named("grid-none")
            } else {
                name.replace('&', "&&")
            };
            MenuItem::literal(SHOW_ONLY_SPEAKER, label)
                .toggle(shown.speakers.contains(&name))
                .args(json!({ "speaker": name }))
                .into()
        })
        .collect();
    let statuses = STATUS_CHOICES
        .into_iter()
        .map(|status| {
            MenuItem::literal(SHOW_ONLY_STATUS, named(status_message(status)))
                .toggle(shown.statuses.contains(&status))
                .args(status_args(status))
                .into()
        })
        .collect();
    let mut rows = vec![
        MenuItem::submenu(
            "grid.show_only",
            "grid-show-only",
            vec![
                MenuItem::submenu("grid.show_only_speakers", "grid-speaker", speakers),
                MenuItem::submenu("grid.show_only_statuses", "grid-status", statuses),
            ],
        )
        .submenu_icon("filter"),
    ];
    if !shown.is_empty() {
        rows.push(
            MenuItem::literal(SHOW_ALL, named("grid-show-all-lines"))
                .icon("filter-off")
                .into(),
        );
    }
    rows
}

fn keeps_details(cx: &App) -> bool {
    active_session(cx).is_some_and(|session| {
        let session = session.read(cx).session();
        session.document().keeps_line_details()
    })
}

fn change_selected(change: &DetailsChange, cx: &mut App) -> Result<Value, CommandError> {
    edit(cx, |session, visible| {
        set_line_details(session, change, visible)
    })
}

fn toggle_flag(
    value: fn(&hikari_subtitle::Line) -> bool,
    change: fn(bool) -> DetailsChange,
    cx: &mut App,
) -> Result<Value, CommandError> {
    edit(cx, |session, visible| {
        let all_on = shared_detail(session, visible, value) == Some(true);
        set_line_details(session, &change(!all_on), visible)
    })
}

fn toggled<T: PartialEq>(list: &mut Vec<T>, item: T) -> bool {
    let before = list.len();
    list.retain(|held| *held != item);
    let added = list.len() == before;
    if added {
        list.push(item);
    }
    added
}

fn change_show_only(
    change: impl FnOnce(&mut ShowOnly) -> bool,
    cx: &mut App,
) -> Result<Value, CommandError> {
    let on = update_active_grid(cx, |grid, cx| {
        let mut shown = grid.show_only().clone();
        let on = change(&mut shown);
        grid.set_show_only(shown, cx);
        on
    })?;
    Ok(json!({ "checked": on }))
}

pub(crate) fn register(reg: &mut CommandRegistry) {
    reg.register_handler(SET_STATUS, |args, _window, cx| {
        let status = Some(status_of(args)?);
        let change = DetailsChange {
            status,
            ..DetailsChange::default()
        };
        change_selected(&change, cx)
    });
    reg.register_handler(SET_SPEAKER, |args, _window, cx| {
        let speaker = speaker_of(args)?;
        change_selected(&DetailsChange::speaker(speaker), cx)
    });
    reg.register_handler(TOGGLE_FORCED, |_args, _window, cx| {
        toggle_flag(
            |line| line.details.forced,
            |on| DetailsChange {
                forced: Some(on),
                ..DetailsChange::default()
            },
            cx,
        )
    });
    reg.register_handler(TOGGLE_SOUND, |_args, _window, cx| {
        toggle_flag(
            |line| line.details.sound,
            |on| DetailsChange {
                sound: Some(on),
                ..DetailsChange::default()
            },
            cx,
        )
    });
    reg.register_handler(SHOW_ONLY_STATUS, |args, _window, cx| {
        let status = status_of(args)?;
        change_show_only(|shown| toggled(&mut shown.statuses, status), cx)
    });
    reg.register_handler(SHOW_ONLY_SPEAKER, |args, _window, cx| {
        let speaker = speaker_of(args)?.to_owned();
        change_show_only(|shown| toggled(&mut shown.speakers, speaker), cx)
    });
    reg.register_handler(SHOW_ALL, |_args, _window, cx| {
        change_show_only(|shown| std::mem::take(shown).is_empty(), cx)
    });
    for id in [
        SET_SPEAKER,
        SET_STATUS,
        TOGGLE_FORCED,
        TOGGLE_SOUND,
        SHOW_ONLY_STATUS,
        SHOW_ONLY_SPEAKER,
        SHOW_ALL,
    ] {
        reg.set_availability(id, |cx| {
            if keeps_details(cx) {
                CommandAvailability::Enabled
            } else {
                CommandAvailability::Hidden
            }
        });
    }
}

#[derive(Default)]
struct ShownByDocument(HashMap<DocumentId, ShowOnly>);

impl Global for ShownByDocument {}

pub(crate) fn remembered_show_only(document: DocumentId, cx: &App) -> ShowOnly {
    cx.try_global::<ShownByDocument>()
        .and_then(|held| held.0.get(&document).cloned())
        .unwrap_or_default()
}

pub(crate) fn remember_show_only(document: DocumentId, shown: &ShowOnly, cx: &mut App) {
    if remembered_show_only(document, cx) != *shown {
        let held = cx.default_global::<ShownByDocument>();
        held.0.insert(document, shown.clone());
    }
}

/// Whether the Grid's filter shows `line`, apart from the text typed in its field.
pub(crate) fn filter_of(shown: ShowOnly) -> hikari_grid_core::FilterPredicate {
    Box::new(move |line| line.visibility != LineVisibility::Hidden && shown.lets_through(line))
}

/// What a chip beside the filter field says, and what is left to show once it is closed.
pub(crate) struct ShowOnlyChip {
    id: &'static str,
    pub text: SharedString,
    stop: SharedString,
    rest: ShowOnly,
}

pub(crate) const CHIP_HEIGHT: f32 = 22.0;
pub(crate) const CHIP_PADDING: f32 = 10.0;
pub(crate) const CHIP_MAX_WIDTH: f32 = 220.0;

pub(crate) fn chips(i18n: &I18n, shown: &ShowOnly) -> Vec<ShowOnlyChip> {
    let none = || i18n.get("grid-none").into_owned();
    let speakers = shown.speakers.iter().map(|name| {
        if name.is_empty() {
            none()
        } else {
            name.clone()
        }
    });
    let statuses = shown.statuses.iter();
    let statuses = statuses.map(|&status| i18n.get(status_message(status)).into_owned());
    let chip = |id, key: &str, values: Vec<String>, rest| {
        (!values.is_empty()).then(|| {
            let mut args = FluentArgs::new();
            args.set("values", values.join(", "));
            let text = i18n.format(key, &args);
            args.set("filter", text.clone());
            ShowOnlyChip {
                id,
                text: format!("{text} ×").into(),
                stop: i18n.format("grid-stop-showing-only", &args).into(),
                rest,
            }
        })
    };
    let without_speakers = ShowOnly {
        speakers: Vec::new(),
        ..shown.clone()
    };
    let without_statuses = ShowOnly {
        statuses: Vec::new(),
        ..shown.clone()
    };
    [
        chip(
            "grid-shown-speakers",
            "grid-shown-speakers",
            speakers.collect(),
            without_speakers,
        ),
        chip(
            "grid-shown-statuses",
            "grid-shown-statuses",
            statuses.collect(),
            without_statuses,
        ),
    ]
    .into_iter()
    .flatten()
    .collect()
}

pub(crate) fn chip_button<V: 'static>(
    chip: ShowOnlyChip,
    grid: &Entity<GridView>,
    cx: &Context<V>,
) -> impl IntoElement + use<V> {
    let colours = ControlColours::active(cx);
    let grid = grid.clone();
    let rest = chip.rest;
    div()
        .id(chip.id)
        .flex()
        .items_center()
        .flex_shrink_0()
        .h(px(CHIP_HEIGHT))
        .max_w(px(CHIP_MAX_WIDTH))
        .px(px(CHIP_PADDING))
        .rounded_full()
        .bg(rgba(colours.select))
        .border_1()
        .border_color(rgba(colours.accent))
        .text_color(rgba(colours.text))
        .hover(|style| style.bg(rgba(colours.hover)))
        .a11y_button(chip.stop)
        .child(div().truncate().line_height(relative(1.0)).child(chip.text))
        .on_click(move |_, _, cx| {
            let rest = rest.clone();
            grid.update(cx, |grid, cx| grid.set_show_only(rest, cx));
        })
}
