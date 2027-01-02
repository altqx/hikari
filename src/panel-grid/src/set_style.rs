use gpui::App;
use hikari_document::DocumentSession;
use hikari_grid_core::{set_style, shared_detail, style_names};
use hikari_shell::{
    CommandError, CommandRegistry, LiteralMenuItem, MenuItem, PickRequest, QuickPickItem,
    active_session_entity, pick_from, with_i18n,
};
use serde_json::{Value, json};

use crate::commands::{Need, active_window, edit, grid_action_lines, register_with_args};

pub(crate) const SET_STYLE: &str = "grid.set_line_style";
const MOST_MENU_STYLES: usize = 20;

struct FileStyles {
    names: Vec<String>,
    of_selected: Option<String>,
}

fn text(name: &[u8]) -> String {
    String::from_utf8_lossy(name).into_owned()
}

fn names_in(session: &DocumentSession) -> Vec<String> {
    let names = style_names(session.document());
    let mut names: Vec<String> = names.iter().map(|name| text(name)).collect();
    names.sort_by_key(|name| name.to_ascii_lowercase());
    names.dedup();
    names
}

fn file_styles(cx: &App) -> Option<FileStyles> {
    let session = active_session_entity(cx)?;
    let session = session.read(cx).session();
    let shown = grid_action_lines(cx);
    let visible = |line| shown.as_ref().is_none_or(|lines| lines.contains(&line));
    let names = names_in(session);
    (!names.is_empty()).then(|| FileStyles {
        names,
        of_selected: shared_detail(session, Some(&visible), |line| text(&line.style)),
    })
}

/// How the row menu offers the file's styles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StyleChoice {
    Submenu,
    List,
}

impl StyleChoice {
    pub(crate) fn of_file(session: &DocumentSession) -> Option<Self> {
        match names_in(session).len() {
            0 => None,
            1..=MOST_MENU_STYLES => Some(Self::Submenu),
            _ => Some(Self::List),
        }
    }

    pub(crate) fn row(self) -> MenuItem {
        match self {
            Self::Submenu => MenuItem::submenu(SET_STYLE, "grid-set-style", Vec::new()),
            Self::List => MenuItem::command(SET_STYLE, "grid-set-style-ask"),
        }
    }
}

pub(crate) fn style_rows(cx: &mut App) -> Vec<MenuItem> {
    let Some(styles) = file_styles(cx) else {
        return Vec::new();
    };
    let rows = styles.names.into_iter().map(|name| {
        let is_set = styles.of_selected.as_ref() == Some(&name);
        LiteralMenuItem::new(SET_STYLE, name.replace('&', "&&"))
            .args(json!({ "style": name }))
            .radio(is_set)
            .without_icon_and_shortcut()
            .into()
    });
    rows.collect()
}

fn set_to(style: &str, cx: &mut App) -> Result<Value, CommandError> {
    edit(cx, |session, visible| {
        set_style(session, style.as_bytes(), visible)
    })
}

fn pick_style(cx: &mut App) -> Result<Value, CommandError> {
    let Some(styles) = file_styles(cx) else {
        return Ok(json!({ "applied": false }));
    };
    let request = PickRequest {
        asker: SET_STYLE,
        title: with_i18n(cx, |i18n| i18n.get("grid-set-style").into_owned()),
        items: styles
            .names
            .iter()
            .map(|name| QuickPickItem::new(name, name))
            .collect(),
        selected: styles.of_selected,
        window: Some(active_window(cx)),
        ..PickRequest::default()
    };
    let chosen = |style: Option<String>, cx: &mut App| {
        if let Some(style) = style {
            let _ = set_to(&style, cx);
        }
    };
    pick_from(request, chosen, cx);
    Ok(json!({ "asked": true }))
}

pub(crate) fn register(reg: &mut CommandRegistry) {
    register_with_args(reg, SET_STYLE, Need::Selection, |args, cx| {
        match args.get("style").and_then(Value::as_str) {
            Some(style) => set_to(style, cx),
            None => pick_style(cx),
        }
    });
}
