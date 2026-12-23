use std::rc::Rc;

use gpui::{
    Context, Div, IntoElement, KeyDownEvent, Pixels, Point, SharedString, Window, div, prelude::*,
};
use hikari_settings::{self as settings, WindowId, ids, remember_save_tier, remembered_save_tier};
use hikari_shell::controls::{
    TierSaveButton, TierTransfer, ToolButton, tier_transfer_items, tier_transfer_menu,
};
use hikari_shell::{
    ClashAction as Answer, ClashReviewSpec, ClashRow, ContextMenuSpec, I18nHandle, LiteralMenuItem,
    MenuItem, SettingsHandle, open_clash_review, show_context_menu,
};
use hikari_visual_tools::{
    ClashAction, ClashChoice, Tier, TieredItem, items_in, landing_name_by, other_tier,
    other_tier_clash, same_name_ignoring_case,
};

use crate::motion_window::tr;
use crate::views::translate;
use crate::widgets::{BoundsCell, MenuButton, bounds_probe, click_menu_button};

const RESTORE: &str = "restore-defaults";
const UNDO_ALL: &str = "undo-all";

pub(crate) struct EditorWords {
    pub(crate) clash_dialog: &'static str,
    /// The list's name in the `workspace.saveTiers` setting.
    pub(crate) save_list: &'static str,
    pub(crate) copy_title: &'static str,
    pub(crate) move_title: &'static str,
    pub(crate) project_has_it: &'static str,
    pub(crate) you_have_it: &'static str,
    pub(crate) restore: &'static str,
}

/// An editor of a list whose items are the user's own or, with a project open, the project's.
pub(crate) trait TieredEditor: Sized + 'static {
    type Item: TieredItem + Clone;
    const WORDS: EditorWords;

    fn items(&self) -> &[Self::Item];
    fn selection(&self) -> i32;
    fn more_menu(&mut self) -> &mut MenuButton;
    /// Asks about a refused name first; `false` while that question is open.
    fn name_settled(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool;
    fn add_to(&mut self, tier: Tier, window: &mut Window, cx: &mut Context<Self>);
    fn send(&mut self, transfer: TierTransfer, clash: &ClashChoice, cx: &mut Context<Self>);
    fn ask_restore(&mut self, window: &mut Window, cx: &mut Context<Self>);
    fn undo_all(&mut self, cx: &mut Context<Self>);
}

pub(crate) const fn settings_tier(tier: Tier) -> settings::Tier {
    match tier {
        Tier::Project => settings::Tier::Project,
        Tier::Mine => settings::Tier::Mine,
    }
}

const fn tier_of(tier: settings::Tier) -> Tier {
    match tier {
        settings::Tier::Project => Tier::Project,
        settings::Tier::Mine => Tier::Mine,
    }
}

fn selected<V: TieredEditor>(editor: &V) -> Option<(usize, &V::Item)> {
    let at = usize::try_from(editor.selection()).ok()?;
    Some((at, editor.items().get(at)?))
}

fn clash_of<T: TieredItem + Clone>(items: &[T], at: usize) -> Option<ClashRow> {
    other_tier_clash(items, at, same_name_ignoring_case)?;
    let item = items.get(at)?;
    let taken: Vec<String> = items_in(items, other_tier(item.tier_mark().tier))
        .iter()
        .map(|other| other.item_name().to_owned())
        .collect();
    let rename = ClashChoice {
        action: ClashAction::Rename,
        new_name: String::new(),
    };
    let name = item.item_name();
    let free = landing_name_by(&taken, name, &rename, "", same_name_ignoring_case)?;
    Some(ClashRow {
        name: name.to_owned().into(),
        suggestion: free.into(),
        ..ClashRow::default()
    })
}

/// Copies or moves the selected item to the other tier, asking first when its name is taken there.
fn transfer<V: TieredEditor>(
    editor: &mut V,
    transfer: TierTransfer,
    window: &mut Window,
    cx: &mut Context<V>,
) {
    if !editor.name_settled(window, cx) {
        return;
    }
    let Some((at, item)) = selected(editor) else {
        return;
    };
    let from = item.tier_mark().tier;
    let Some(clash) = clash_of(editor.items(), at) else {
        editor.send(transfer, &ClashChoice::default(), cx);
        return;
    };
    let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let (title, accept) = match transfer {
        TierTransfer::Copy => (V::WORDS.copy_title, "visual-tools-copy"),
        TierTransfer::Move => (V::WORDS.move_title, "visual-tools-move"),
    };
    let text = match from {
        Tier::Mine => V::WORDS.project_has_it,
        Tier::Project => V::WORDS.you_have_it,
    };
    let text = tr(cx, text, None, &[("arg1", clash.name.to_string())]);
    let title = translate(cx, title);
    let mut spec = ClashReviewSpec::new(V::WORDS.clash_dialog, title, text, vec![clash]);
    let accept = translate(cx, accept);
    spec.accept_text = Some(Rc::new(move |_| accept.clone()));
    spec.allow_commas = true;
    let names = cx.weak_entity();
    spec.name_taken = Some(Rc::new(move |name, _, cx| {
        names.upgrade().is_some_and(|editor| {
            editor.read(cx).items().iter().any(|item| {
                item.tier_mark().tier != from && same_name_ignoring_case(item.item_name(), name)
            })
        })
    }));
    let editor = cx.weak_entity();
    cx.defer_in(window, move |_, window, cx| {
        open_clash_review(spec, i18n, window, cx, move |answers, _, cx| {
            let Some(answer) = answers.and_then(|answers| answers.into_iter().next()) else {
                return;
            };
            let choice = ClashChoice {
                action: match answer.action {
                    Answer::Replace | Answer::Merge => ClashAction::Replace,
                    Answer::Rename => ClashAction::Rename,
                    Answer::Skip => ClashAction::Skip,
                },
                new_name: answer.new_name,
            };
            let _ = editor.update(cx, |editor, cx| editor.send(transfer, &choice, cx));
        });
    });
}

/// The menu of the selected item, for a right click or the Menu key. Only with a project.
pub(crate) fn open_tier_menu<V: TieredEditor>(
    editor: &V,
    at: Point<Pixels>,
    window: &mut Window,
    cx: &mut Context<V>,
) {
    let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let Some((_, item)) = selected(editor) else {
        return;
    };
    let from = settings_tier(item.tier_mark().tier);
    let editor = cx.weak_entity();
    let menu = tier_transfer_menu(from, true, at, &i18n, cx, move |choice, window, cx| {
        let _ = editor.update(cx, |editor, cx| transfer(editor, choice, window, cx));
    });
    show_context_menu(window, cx, menu);
}

pub(crate) fn is_menu_key(event: &KeyDownEvent) -> bool {
    let keystroke = &event.keystroke;
    keystroke.key == "menu" || keystroke.key == "f10" && keystroke.modifiers.shift
}

fn more_menu_rows<V: TieredEditor>(
    editor: &V,
    has_project: bool,
    cx: &Context<V>,
) -> Vec<MenuItem> {
    let mut rows = Vec::new();
    if has_project
        && let Some((_, item)) = selected(editor)
        && let Some(i18n) = cx.try_global::<I18nHandle>()
    {
        let from = settings_tier(item.tier_mark().tier);
        rows.extend(tier_transfer_items(from, true, i18n.0.read(cx)));
        rows.push(MenuItem::Separator);
    }
    let row = |command, text, icon| {
        LiteralMenuItem::new(command, translate(cx, text))
            .icon(icon)
            .enabled(true)
            .into()
    };
    rows.push(row(RESTORE, V::WORDS.restore, "restore-default"));
    rows.push(MenuItem::Separator);
    rows.push(row(UNDO_ALL, "visual-tools-undo-all-changes", "undo"));
    rows
}

/// The ⋯ button under the list; `cell` keeps where it is drawn.
pub(crate) fn more_button<V: TieredEditor>(
    id: &'static str,
    editor: &mut V,
    cell: &BoundsCell,
    has_project: bool,
    cx: &Context<V>,
) -> Div {
    let (probe, cell) = (bounds_probe(cell.clone(), None), cell.clone());
    let button = ToolButton::new(id, "panel-menu", translate(cx, "visual-tools-more-options"))
        .checked(editor.more_menu().is_open())
        .on_click(cx.listener(move |editor, _, window, cx| {
            if !editor.name_settled(window, cx) {
                return;
            }
            let (at, view) = (cell.get(), cx.weak_entity());
            let menu = ContextMenuSpec::new(at.origin, more_menu_rows(editor, has_project, cx))
                .below(at)
                .on_activate(move |command, _, window, cx| {
                    let _ = view.update(cx, |editor, cx| match TierTransfer::of_command(command) {
                        Some(choice) => transfer(editor, choice, window, cx),
                        None if command == RESTORE => editor.ask_restore(window, cx),
                        None => editor.undo_all(cx),
                    });
                    true
                });
            click_menu_button(editor, V::more_menu, menu, window, cx);
        }));
    div()
        .relative()
        .capture_any_mouse_down(cx.listener(|editor, _, _, _| editor.more_menu().press()))
        .child(probe)
        .child(button)
}

/// qt-final's `TierSaveButton` for a new item. It remembers the chosen tier per list.
pub(crate) fn new_item_button<V: TieredEditor>(
    id: &'static str,
    text: SharedString,
    has_project: bool,
    cx: &Context<V>,
) -> Option<impl IntoElement + use<V>> {
    let i18n = cx.try_global::<I18nHandle>()?.0.clone();
    let remembered = cx.try_global::<SettingsHandle>().and_then(|settings| {
        let rows = settings
            .0
            .read(cx)
            .list(ids::WORKSPACE_SAVE_TIERS, WindowId(0));
        remembered_save_tier(&rows, V::WORDS.save_list)
    });
    let tier = remembered.unwrap_or(settings::Tier::Project);
    let (editor, view) = (cx.weak_entity(), cx.weak_entity());
    Some(
        TierSaveButton::new(id, &i18n, text, tier, has_project)
            .icon("add")
            .on_save(move |tier, window, cx| {
                let _ = editor.update(cx, |editor, cx| editor.add_to(tier_of(tier), window, cx));
            })
            .on_tier_change(move |tier, _, cx| {
                if let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
                    settings.update(cx, |settings, cx| {
                        let rows = settings.list(ids::WORKSPACE_SAVE_TIERS, WindowId(0));
                        let rows = remember_save_tier(rows, V::WORDS.save_list, tier);
                        let _ = settings.set(ids::WORKSPACE_SAVE_TIERS, rows, cx);
                    });
                }
                let _ = view.update(cx, |_, cx| cx.notify());
            }),
    )
}

#[cfg(test)]
mod tests {
    use hikari_visual_tools::{ShapePreset, combine_tiers};

    use super::*;

    #[test]
    fn a_name_taken_in_the_other_tier_is_asked_about_with_a_free_name() {
        let shapes = |names: &[&str]| -> Vec<ShapePreset> {
            let shape = |name: &&str| ShapePreset {
                name: (*name).to_owned(),
                ..ShapePreset::default()
            };
            names.iter().map(shape).collect()
        };
        let project = shapes(&["Star", "star (2)"]);
        let all = combine_tiers(project, shapes(&["star", "Arrow"]), same_name_ignoring_case);
        let asked = clash_of(&all, 2).expect("the project has a star");
        assert_eq!((&*asked.name, &*asked.suggestion), ("star", "star (3)"));
        assert_eq!(
            clash_of(&all, 0).expect("so have you").suggestion,
            "Star (2)"
        );
        assert!(clash_of(&all, 3).is_none());
    }
}
