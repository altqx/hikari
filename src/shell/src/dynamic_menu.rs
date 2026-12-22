use std::collections::HashMap;
use std::rc::Rc;

use gpui::{App, Global};

use crate::menu_bar::MenuItem;
use crate::menu_popup::MenuNav;

type SubmenuProvider = Rc<dyn Fn(&mut App) -> Vec<MenuItem>>;

#[derive(Default)]
struct SubmenuProviders {
    by_id: HashMap<String, SubmenuProvider>,
    additions: HashMap<String, SubmenuProvider>,
    static_rows: HashMap<String, Vec<MenuItem>>,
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

/// Rebuilds the provider-backed submenus of every menu level `nav` opened since the last call,
/// so rows stay stable while their level is open.
pub fn fill_open_submenus(root: &mut [MenuItem], nav: &mut MenuNav, cx: &mut App) {
    let Some(first_level) = nav.take_unfilled_level() else {
        return;
    };
    let path = nav.open_path().to_vec();
    let mut items = root;
    for level in 0..=path.len() {
        if level >= first_level {
            fill_children(items, cx);
            nav.revalidate_highlight(level, items, cx);
        }
        let Some(&idx) = path.get(level) else {
            return;
        };
        let Some(MenuItem::Submenu {
            items: children, ..
        }) = std::mem::take(&mut items).get_mut(idx)
        else {
            return;
        };
        items = children;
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
