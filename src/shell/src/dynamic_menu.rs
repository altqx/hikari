use std::borrow::Cow;
use std::collections::HashMap;
use std::rc::Rc;

use gpui::{App, Global};

use crate::menu_bar::MenuItem;
use crate::menu_popup::MenuNav;

type SubmenuProvider = Rc<dyn Fn(&mut App) -> Vec<MenuItem>>;
type SubmenuOpened = Rc<dyn Fn(&mut App)>;
pub(crate) type SubmenuClosed = Rc<dyn Fn()>;

#[derive(Default)]
struct SubmenuProviders {
    by_id: HashMap<String, SubmenuProvider>,
    additions: HashMap<String, SubmenuProvider>,
    static_rows: HashMap<String, Vec<MenuItem>>,
    opened: HashMap<String, SubmenuOpened>,
    closed: HashMap<String, SubmenuClosed>,
    revision: usize,
}

impl Global for SubmenuProviders {}

/// Builds the rows of every `MenuItem::Submenu` with this `id` when the menu holding it opens,
/// in the menu bar and in context menus. An empty result keeps the submenu's static rows
/// (a "None" placeholder); a submenu left with no rows shows disabled. A later registration
/// for the same id wins.
pub fn register_submenu_provider(
    cx: &mut App,
    id: impl Into<String>,
    provider: impl Fn(&mut App) -> Vec<MenuItem> + 'static,
) {
    cx.default_global::<SubmenuProviders>()
        .by_id
        .insert(id.into(), Rc::new(provider));
}

/// Builds rows that follow the static or provided rows of the submenu `id`, whenever it opens.
/// A later registration for the same id wins.
pub fn register_submenu_additions(
    cx: &mut App,
    id: impl Into<String>,
    provider: impl Fn(&mut App) -> Vec<MenuItem> + 'static,
) {
    cx.default_global::<SubmenuProviders>()
        .additions
        .insert(id.into(), Rc::new(provider));
}

/// Calls `opened` each time the submenu with this `id` opens, before its rows are drawn.
pub fn register_submenu_opened(
    cx: &mut App,
    id: impl Into<String>,
    opened: impl Fn(&mut App) + 'static,
) {
    cx.default_global::<SubmenuProviders>()
        .opened
        .insert(id.into(), Rc::new(opened));
}

/// Calls `closed` each time the submenu with this `id` closes, alone or with its whole menu. The
/// row that closed the menu has not run yet.
pub fn register_submenu_closed(cx: &mut App, id: impl Into<String>, closed: impl Fn() + 'static) {
    cx.default_global::<SubmenuProviders>()
        .closed
        .insert(id.into(), Rc::new(closed));
}

/// Asks the providers of the menus that are open for their rows again, once what they list changed.
pub fn refresh_open_submenus(cx: &mut App) {
    cx.default_global::<SubmenuProviders>().revision += 1;
    cx.refresh_windows();
}

/// Rebuilds the provider-backed submenus of every menu level `nav` opened since the last call,
/// so rows stay stable while their level is open.
pub fn fill_open_submenus(root: &mut [MenuItem], nav: &mut MenuNav, cx: &mut App) {
    let revision = cx
        .try_global::<SubmenuProviders>()
        .map_or(0, |providers| providers.revision);
    let refreshed = nav.take_refresh(revision);
    let opened = nav.take_unfilled_level();
    let Some(first_level) = opened.filter(|_| !refreshed).or(refreshed.then_some(0)) else {
        return;
    };
    let path = nav.open_path().to_vec();
    let mut items = root;
    let mut submenu: Option<Cow<'static, str>> = None;
    for level in 0..=path.len() {
        if let Some(id) = submenu.take()
            && opened.is_some_and(|first| level >= first)
        {
            announce_opened(&id, cx);
            if let Some(closed) = closed_callback(&id, cx) {
                nav.call_when_closed(level, closed);
            }
        }
        if level >= first_level {
            fill_children(items, cx);
            nav.revalidate_highlight(level, items, cx);
        }
        let Some(&idx) = path.get(level) else {
            return;
        };
        let Some(MenuItem::Submenu {
            id,
            items: children,
            ..
        }) = std::mem::take(&mut items).get_mut(idx)
        else {
            return;
        };
        submenu = Some(id.clone());
        items = children;
    }
}

fn closed_callback(id: &str, cx: &App) -> Option<SubmenuClosed> {
    cx.try_global::<SubmenuProviders>()?.closed.get(id).cloned()
}

fn announce_opened(id: &str, cx: &mut App) {
    let opened = cx
        .try_global::<SubmenuProviders>()
        .and_then(|providers| providers.opened.get(id).cloned());
    if let Some(opened) = opened {
        opened(cx);
    }
}

fn fill_children(items: &mut [MenuItem], cx: &mut App) {
    for item in items {
        let MenuItem::Submenu {
            id,
            items: children,
            ..
        } = item
        else {
            continue;
        };
        let Some(providers) = cx.try_global::<SubmenuProviders>() else {
            continue;
        };
        let provider = providers.by_id.get(id.as_ref()).cloned();
        let additions = providers.additions.get(id.as_ref()).cloned();
        if provider.is_none() && additions.is_none() {
            continue;
        }
        let rows = provider.map(|rows| rows(cx)).unwrap_or_default();
        let added = additions.map(|rows| rows(cx)).unwrap_or_default();
        let static_rows = cx
            .default_global::<SubmenuProviders>()
            .static_rows
            .entry(id.to_string())
            .or_insert_with(|| children.clone());
        *children = if rows.is_empty() {
            static_rows.clone()
        } else {
            rows
        };
        children.extend(added);
    }
}
