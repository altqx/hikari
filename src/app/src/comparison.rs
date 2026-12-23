use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use gpui::{App, BorrowAppContext as _, Entity, Global, Subscription, Window};
use hikari_document::DocumentId;
use hikari_grid_core::LineComparison as GridLineComparison;
use hikari_panel_grid::set_grid_comparison;
use hikari_panel_reference::{
    COMPARE_WITH_REFERENCE_COMMAND_ID, ReferenceComparison, can_compare_with_reference,
};
use hikari_settings::{SettingValue, WindowId};
use hikari_shell::{
    CommandAvailability, CommandError, CommandRegistry, DocumentSessionChanged,
    DocumentSessionEntity, I18nHandle, LiteralMenuItem, MenuItem, SettingsHandle, TabId,
    WorkspaceChanged, WorkspaceEntity, WorkspaceHandle, shell_window_of, update_context_menu,
};
use hikari_tools::subtitle_comparison::{
    ComparedDocument, SubtitleComparison, common_styles, compare_by,
};
use hikari_workspace::OpenEntryPoint;
use serde_json::{Value, json};

use crate::background_open::BackgroundOpenHandle;
use crate::tab_menu::{tab_from, tab_json};

pub(crate) const COMPARE_WITH_FILE_ON_DISK: &str = "comparison.compare_with_file_on_disk";
const COMPARE_WITH_TAB: &str = "comparison.compare_with_tab";
const TURN_OFF: &str = "comparison.turn_off";
const TOGGLE_BIT: &str = "comparison.toggle_bit";
const TOGGLE_STYLE: &str = "comparison.toggle_style";
const MENU_STATE: &str = "comparison.menu_state";
const TYPE: &str = "comparison.type";
const STYLES: &str = "comparison.styles";
const MAIN: WindowId = WindowId(0);

/// qt-final `Application::m_comparison`: one compared pair of open Documents and its row tables.
#[derive(Default)]
struct Comparison {
    model: SubtitleComparison,
    watched: Vec<Subscription>,
    tables: HashMap<DocumentId, Arc<[GridLineComparison]>>,
    disk_compare: Option<(DocumentId, PathBuf)>,
    replaced: Option<DocumentId>,
}

impl Global for Comparison {}

fn workspace(cx: &App) -> Option<Entity<WorkspaceEntity>> {
    cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone())
}

fn session(id: DocumentId, cx: &App) -> Option<Entity<DocumentSessionEntity>> {
    workspace(cx)?.read(cx).session_entity(id)
}

fn editing_target(cx: &App) -> Option<DocumentId> {
    workspace(cx)?.read(cx).active_document()
}

fn tabs(cx: &App) -> Vec<DocumentId> {
    workspace(cx).map_or_else(Vec::new, |ws| {
        let ws = ws.read(cx);
        ws.documents_in(ws.active_window()).collect()
    })
}

fn reference(cx: &App) -> Option<DocumentId> {
    workspace(cx)?.read(cx).reference()
}

fn compare_type(cx: &App) -> i32 {
    cx.try_global::<SettingsHandle>()
        .map_or(0, |s| s.0.read(cx).integer(TYPE, MAIN) as i32)
}

fn set_setting(id: &str, value: SettingValue, cx: &mut App) {
    if let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
        settings.update(cx, |s, cx| {
            let _ = s.set(id, value, cx);
        });
    }
}

fn compared<'a>(entity: &'a DocumentSessionEntity) -> ComparedDocument<'a> {
    let document = entity.document();
    ComparedDocument {
        document,
        selected: entity.selection().selected.clone(),
        translation_mode: document.script_info(b"TLMode") == Some(b"Yes"),
    }
}

fn publish(cx: &mut App) {
    let model = &cx.global::<Comparison>().model;
    let tables: HashMap<DocumentId, Arc<[GridLineComparison]>> = model
        .tabled()
        .into_iter()
        .filter_map(|id| {
            let rows = model
                .table(id)?
                .iter()
                .map(|r| GridLineComparison {
                    matched_row: r.matched_row,
                    differences: r.differences,
                    marks: r.marks.clone(),
                })
                .collect();
            Some((DocumentId(id), rows))
        })
        .collect();
    cx.update_global::<Comparison, _>(|c, _| c.tables = tables.clone());
    set_grid_comparison(tables, cx);
}

fn watch(ids: [DocumentId; 2], cx: &mut App) {
    let entities: Vec<_> = ids.into_iter().filter_map(|id| session(id, cx)).collect();
    let watched = entities
        .iter()
        .map(|entity| {
            cx.subscribe(entity, |_, ev: &DocumentSessionChanged, cx| {
                if ev.diff.document {
                    refresh(cx);
                }
            })
        })
        .collect();
    cx.update_global::<Comparison, _>(|c, _| c.watched = watched);
}

/// qt-final `comparePair`.
fn compare_pair(first: DocumentId, second: DocumentId, cx: &mut App) -> bool {
    if first == second {
        return false;
    }
    let (Some(a), Some(b)) = (session(first, cx), session(second, cx)) else {
        return false;
    };
    let by = compare_type(cx);
    cx.update_global::<Comparison, _>(|c, cx| {
        let (a, b) = (a.read(cx), b.read(cx));
        c.model
            .compare(first.0, second.0, &compared(a), &compared(b), by);
    });
    watch([first, second], cx);
    publish(cx);
    true
}

/// qt-final `refreshComparison`: compares the pair again after either Document changed or was reloaded.
fn refresh(cx: &mut App) {
    let model = &cx.global::<Comparison>().model;
    let (Some(first), Some(second)) = (model.first(), model.second()) else {
        return;
    };
    let (Some(a), Some(b)) = (
        session(DocumentId(first), cx),
        session(DocumentId(second), cx),
    ) else {
        return;
    };
    let by = compare_type(cx);
    cx.update_global::<Comparison, _>(|c, cx| {
        let (a, b) = (a.read(cx), b.read(cx));
        c.model.recompare(&compared(a), &compared(b), by);
    });
    publish(cx);
}

fn turn_off(cx: &mut App) {
    cx.update_global::<Comparison, _>(|c, _| {
        c.model.remove();
        c.watched.clear();
    });
    publish(cx);
}

/// Keeps the comparison when `new` takes `old`'s tab, with `new` in `old`'s place in the pair.
fn on_replaced(old: DocumentId, new: DocumentId, cx: &mut App) {
    let pair = cx.update_global::<Comparison, _>(|c, _| {
        c.replaced = Some(old);
        c.model.replaced(old.0, new.0);
        c.model.first().zip(c.model.second())
    });
    match pair {
        Some((first, second)) if first == second => turn_off(cx),
        Some((first, second)) => {
            watch([DocumentId(first), DocumentId(second)], cx);
            refresh(cx);
        }
        None => {}
    }
}

fn on_closed(id: DocumentId, cx: &mut App) {
    let was_replaced =
        cx.update_global::<Comparison, _>(|c, _| c.replaced.take_if(|old| *old == id).is_some());
    if !was_replaced {
        forget(id, cx);
    }
}

fn forget(id: DocumentId, cx: &mut App) {
    cx.update_global::<Comparison, _>(|c, _| {
        c.model.remove();
        c.model.forget(id.0);
        c.watched.clear();
    });
    publish(cx);
}

fn compare_with_reference(cx: &mut App) -> bool {
    match (editing_target(cx), reference(cx)) {
        (Some(target), Some(reference)) => compare_pair(target, reference, cx),
        _ => false,
    }
}

fn compare_with_tab(index: usize, cx: &mut App) -> bool {
    let tabs = tabs(cx);
    match (editing_target(cx), tabs.get(index)) {
        (Some(target), Some(&other)) if tabs.len() > 1 => compare_pair(target, other, cx),
        _ => false,
    }
}

impl ReferenceComparison for Comparison {
    fn partner(&self, target: DocumentId) -> Option<DocumentId> {
        self.tables.get(&target)?;
        match (self.model.first(), self.model.second()) {
            (Some(first), Some(second)) if first == target.0 => Some(DocumentId(second)),
            (Some(first), Some(second)) if second == target.0 => Some(DocumentId(first)),
            _ => None,
        }
    }

    fn table(&self, document: DocumentId) -> Option<&[GridLineComparison]> {
        self.tables.get(&document).map(|rows| &**rows)
    }
}

/// The comparison the Reference panel's linked navigation reads (`LinkedSource::comparison`).
pub(crate) fn reference_comparison(cx: &App) -> Option<&dyn ReferenceComparison> {
    cx.try_global::<Comparison>()
        .map(|c| c as &dyn ReferenceComparison)
}

/// qt-final `compareWithFileOnDisk`: reopens the editing target's file as the reference, then compares with it.
fn compare_with_file_on_disk(cx: &mut App) -> bool {
    let (Some(ws), Some(target)) = (workspace(cx), editing_target(cx)) else {
        return false;
    };
    let Some(path) = ws.read(cx).destination(target).map(PathBuf::from) else {
        return false;
    };
    let Some(open) = cx.try_global::<BackgroundOpenHandle>().map(|h| h.0.clone()) else {
        return false;
    };
    let held = ws.read(cx).reference().filter(|&held| {
        !ws.read(cx).reference_is_tab() && ws.read(cx).destination(held) == Some(path.as_path())
    });
    if let Some(held) = held {
        ws.update(cx, |w, cx| w.close(held, cx));
    }
    cx.update_global::<Comparison, _>(|c, _| c.disk_compare = Some((target, path.clone())));
    open.update(cx, |svc, cx| {
        svc.open_file(path, OpenEntryPoint::OpenReference, cx);
    });
    true
}

fn on_reference(reference: DocumentId, cx: &mut App) {
    let Some((target, path)) = cx.update_global::<Comparison, _>(|c, _| c.disk_compare.take())
    else {
        return;
    };
    let opened_from_disk =
        workspace(cx).is_some_and(|ws| ws.read(cx).destination(reference) == Some(path.as_path()));
    if opened_from_disk && editing_target(cx) == Some(target) {
        compare_pair(target, reference, cx);
    }
}

struct ComparisonMenuState {
    enabled: bool,
    can_compare: bool,
    active: bool,
    times: bool,
    visible: bool,
    selections: bool,
    selections_enabled: bool,
    styles: bool,
    chosen_styles: bool,
    style_items: Vec<(String, bool)>,
}

impl ComparisonMenuState {
    fn into_json(self) -> Value {
        let style_items: Vec<Value> = self
            .style_items
            .into_iter()
            .map(|(name, checked)| json!({ "name": name, "checked": checked }))
            .collect();
        json!({
            "enabled": self.enabled,
            "canCompare": self.can_compare,
            "active": self.active,
            "times": self.times,
            "visible": self.visible,
            "selections": self.selections,
            "selectionsEnabled": self.selections_enabled,
            "styles": self.styles,
            "chosenStyles": self.chosen_styles,
            "styleItems": style_items,
        })
    }
}

/// qt-final `openComparisonMenu`: the tab menu's Subtitle comparison submenu for tab `index`.
fn menu_state(index: Option<usize>, cx: &mut App) -> ComparisonMenuState {
    let tabs = tabs(cx);
    let target = editing_target(cx);
    let other = index.and_then(|i| tabs.get(i).copied());
    let can_compare = tabs.len() > 1 && target.is_some() && other.is_some() && other != target;
    let mut style_items = Vec::new();
    let mut selections_enabled = false;
    if can_compare
        && let (Some(first), Some(second)) = (
            target.and_then(|t| session(t, cx)),
            other.and_then(|o| session(o, cx)),
        )
    {
        let option: Vec<Vec<u8>> = cx
            .try_global::<SettingsHandle>()
            .map_or_else(Vec::new, |s| {
                s.0.read(cx)
                    .list(STYLES, MAIN)
                    .into_iter()
                    .map(String::into_bytes)
                    .collect()
            });
        let common = common_styles(first.read(cx).document(), second.read(cx).document());
        selections_enabled = !first.read(cx).selection().selected.is_empty()
            && !second.read(cx).selection().selected.is_empty();
        let items = cx.update_global::<Comparison, _>(|c, _| c.model.open_menu(&common, &option));
        style_items = items
            .into_iter()
            .map(|item| {
                (
                    String::from_utf8_lossy(&item.name).into_owned(),
                    item.checked,
                )
            })
            .collect();
    }
    let by = compare_type(cx);
    let comparison = &cx.global::<Comparison>().model;
    ComparisonMenuState {
        enabled: can_compare || comparison.active(),
        can_compare,
        active: comparison.active(),
        times: by & compare_by::TIMES != 0,
        visible: by & compare_by::VISIBLE != 0,
        selections: by & compare_by::SELECTIONS != 0,
        selections_enabled,
        styles: by & compare_by::STYLES != 0,
        chosen_styles: comparison.chosen_styles_shown(),
        style_items,
    }
}

/// qt-final `SubtitleComparisonMenu`: the "Subtitle comparison" row of `document`'s tab menu.
/// The toggles rebuild that menu, so they carry its `first_visible` tab along.
pub(crate) fn comparison_submenu(
    document: DocumentId,
    first_visible: Option<TabId>,
    cx: &mut App,
) -> MenuItem {
    let first_visible = first_visible.map(tab_json);
    let tab = tabs(cx).iter().position(|&id| id == document);
    let state = menu_state(tab, cx);
    let tr = |id: &str| cx.global::<I18nHandle>().0.read(cx).get(id).into_owned();
    let toggle_bit_row = |ftl: &str, bit: i32, checked: bool, enabled: bool| {
        LiteralMenuItem::new(TOGGLE_BIT, tr(ftl))
            .args(json!({ "bit": bit, "document": document.0, "first_visible": first_visible }))
            .enabled(enabled)
            .checked(checked)
            .into()
    };
    let style_rows = state
        .style_items
        .iter()
        .map(|(name, checked)| {
            LiteralMenuItem::new(TOGGLE_STYLE, name.clone())
                .args(
                    json!({ "name": name, "document": document.0, "first_visible": first_visible }),
                )
                .enabled(state.can_compare)
                .checked(*checked)
                .into()
        })
        .collect();
    let rows = vec![
        LiteralMenuItem::new(COMPARE_WITH_TAB, tr("tabs-compare"))
            .args(json!({ "tab": tab }))
            .icon("compare")
            .enabled(state.can_compare)
            .into(),
        LiteralMenuItem::new(TURN_OFF, tr("tabs-turn-off-comparison"))
            .icon("compare-off")
            .enabled(state.active)
            .into(),
        MenuItem::Separator,
        toggle_bit_row(
            "tabs-compare-by-times",
            compare_by::TIMES,
            state.times,
            state.can_compare,
        ),
        toggle_bit_row(
            "tabs-compare-by-visible-lines",
            compare_by::VISIBLE,
            state.visible,
            state.can_compare,
        ),
        toggle_bit_row(
            "tabs-compare-by-selections",
            compare_by::SELECTIONS,
            state.selections,
            state.selections_enabled,
        ),
        toggle_bit_row(
            "tabs-compare-by-styles",
            compare_by::STYLES,
            state.styles,
            state.can_compare,
        ),
        MenuItem::submenu(
            "compareStylesMenu",
            "tabs-compare-by-selected-styles",
            style_rows,
        )
        .submenu_icon("styles")
        .submenu_enabled(state.can_compare)
        .submenu_checked(state.chosen_styles),
    ];
    MenuItem::submenu("subtitleComparisonMenu", "tabs-subtitle-comparison", rows)
        .submenu_icon("compare")
        .submenu_enabled(state.enabled)
}

/// Checkable rows keep the tab menu open, so it takes new rows once the toggle has run.
fn refresh_tab_menu(args: &Value, window: Option<&mut Window>, cx: &mut App) {
    let (Some(tab), Some(window)) = (tab_from(args), window) else {
        return;
    };
    let Some(shell) = shell_window_of(window.window_handle().window_id(), cx) else {
        return;
    };
    let first_visible = tab_from(&args["first_visible"]);
    window.defer(cx, move |window, cx| {
        let rows = crate::tab_menu::tab_menu_items(shell, Some(tab), first_visible, cx);
        update_context_menu(window, cx, rows);
    });
}

fn toggle_bit(bit: i32, cx: &mut App) -> i32 {
    let mut by = compare_type(cx);
    if [
        compare_by::TIMES,
        compare_by::VISIBLE,
        compare_by::SELECTIONS,
        compare_by::STYLES,
    ]
    .contains(&bit)
    {
        by = SubtitleComparison::toggle_bit(by, bit);
        set_setting(TYPE, SettingValue::Int(i64::from(by)), cx);
    }
    by
}

fn toggle_style(name: &str, cx: &mut App) -> bool {
    let by = compare_type(cx);
    let (by, styles, shown) = cx.update_global::<Comparison, _>(|c, _| {
        let chosen = c.model.chosen_styles().iter().any(|s| s == name.as_bytes());
        let by = c.model.toggle_style(by, name.as_bytes(), !chosen);
        let styles = c
            .model
            .chosen_styles()
            .iter()
            .map(|s| String::from_utf8_lossy(s).into_owned())
            .collect();
        (by, styles, c.model.chosen_styles_shown())
    });
    set_setting(STYLES, SettingValue::List(styles), cx);
    set_setting(TYPE, SettingValue::Int(i64::from(by)), cx);
    shown
}

fn index_arg(args: &Value) -> Option<usize> {
    args.get("tab")
        .and_then(Value::as_u64)
        .and_then(|i| usize::try_from(i).ok())
}

fn register_commands(cx: &mut App) {
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        reg.register_handler(COMPARE_WITH_REFERENCE_COMMAND_ID, |_, _, cx| {
            Ok(json!({ "compared": compare_with_reference(cx) }))
        });
        reg.set_availability(COMPARE_WITH_REFERENCE_COMMAND_ID, |cx| {
            if can_compare_with_reference(editing_target(cx)) {
                CommandAvailability::Enabled
            } else {
                CommandAvailability::Disabled(None)
            }
        });
        reg.register_handler(COMPARE_WITH_FILE_ON_DISK, |_, _, cx| {
            Ok(json!({ "compared": compare_with_file_on_disk(cx) }))
        });
        reg.register_handler(COMPARE_WITH_TAB, |args, _, cx| {
            let index = index_arg(args).ok_or_else(|| CommandError::InvalidArgs("tab".into()))?;
            Ok(json!({ "compared": compare_with_tab(index, cx) }))
        });
        reg.register_handler(TURN_OFF, |_, _, cx| {
            turn_off(cx);
            Ok(Value::Null)
        });
        reg.register_handler(MENU_STATE, |args, _, cx| {
            Ok(menu_state(index_arg(args), cx).into_json())
        });
        reg.register_handler(TOGGLE_BIT, |args, window, cx| {
            let bit = args.get("bit").and_then(Value::as_i64).unwrap_or(0) as i32;
            let by = toggle_bit(bit, cx);
            refresh_tab_menu(args, window, cx);
            Ok(json!({ "type": by }))
        });
        reg.register_handler(TOGGLE_STYLE, |args, window, cx| {
            let name = args.get("name").and_then(Value::as_str).unwrap_or_default();
            let shown = toggle_style(name, cx);
            refresh_tab_menu(args, window, cx);
            Ok(json!({ "chosenStyles": shown }))
        });
    });
}

/// Installs the comparison state, its commands, and the Document close rule (closing any Document turns it off, replacing one doesn't).
pub(crate) fn install(cx: &mut App) {
    cx.set_global(Comparison::default());
    register_commands(cx);
    if let Some(ws) = workspace(cx) {
        cx.subscribe(&ws, |_, ev: &WorkspaceChanged, cx| match ev {
            WorkspaceChanged::Closed(id) => on_closed(*id, cx),
            WorkspaceChanged::Replaced { old, new, .. } => on_replaced(*old, *new, cx),
            WorkspaceChanged::Reference(Some(reference)) => on_reference(*reference, cx),
            _ => {}
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use gpui::{AppContext as _, TestAppContext};
    use hikari_document::{ReloadTarget, load_ass_file_sync};
    use hikari_shell::{TaskPoolGlobal, install_shell_globals};
    use hikari_task_pool::TaskPool;

    use super::*;
    use crate::background_open::install_background_open;

    fn write(path: &Path, texts: &[&str]) {
        let mut ass = String::from(
            "[Script Info]\nScriptType: v4.00+\n\n[Events]\n\
             Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
        );
        for (i, text) in texts.iter().enumerate() {
            ass += &format!("Dialogue: 0,0:00:0{i}.00,0:00:0{i}.50,Default,,0,0,0,,{text}\n");
        }
        fs::write(path, ass).unwrap();
    }

    fn differing(id: DocumentId, cx: &App) -> Option<Vec<usize>> {
        let rows = cx.global::<Comparison>().tables.get(&id)?;
        Some((0..rows.len()).filter(|&r| rows[r].mismatch()).collect())
    }

    #[gpui::test]
    fn disk_comparison_follows_edits_reloads_and_repeats(cx: &mut TestAppContext) {
        let dir = std::env::temp_dir().join(format!("hikari-comparison-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.ass");
        write(&path, &["one", "two"]);

        let pool = Arc::new(TaskPool::new(1));
        let (ws, open, target) = cx.update(|cx| {
            install_shell_globals(cx);
            cx.set_global(TaskPoolGlobal(Arc::clone(&pool)));
            let ws = cx.new(|_| WorkspaceEntity::new());
            cx.set_global(WorkspaceHandle(ws.clone()));
            install_background_open(cx);
            install(cx);
            let staged = load_ass_file_sync(&path, None).unwrap();
            let target = ws
                .update(cx, |w, cx| w.activate_staged(staged, cx))
                .unwrap();
            (ws, cx.global::<BackgroundOpenHandle>().0.clone(), target)
        });
        let compare_with_disk = |cx: &mut TestAppContext| {
            cx.update(|cx| {
                CommandRegistry::dispatch_global(COMPARE_WITH_FILE_ON_DISK, &Value::Null, None, cx)
            })
            .unwrap();
            pool.wait_idle();
            open.update(cx, |svc, cx| svc.poll(cx));
        };

        write(&path, &["one", "2"]);
        compare_with_disk(cx);
        cx.update(|cx| {
            assert_eq!(differing(target, cx), Some(vec![1]));
            let opened = session(reference(cx).unwrap(), cx).unwrap().read(cx);
            let first = opened.document().lines().next().unwrap().id;
            assert_eq!(opened.selection().active, Some(first));
        });

        write(&path, &["1", "2"]);
        compare_with_disk(cx);
        cx.update(|cx| assert_eq!(differing(target, cx), Some(vec![0, 1])));

        cx.update(|cx| {
            let entity = session(target, cx).unwrap();
            let reload = ReloadTarget {
                document: target,
                expected_generation: ws.read(cx).generation(target),
                expected_revision: entity.read(cx).session().revision(),
            };
            let staged = load_ass_file_sync(&path, Some(reload)).unwrap();
            ws.update(cx, |w, cx| w.activate_staged(staged, cx))
                .unwrap();
        });
        cx.update(|cx| assert_eq!(differing(target, cx), Some(vec![])));

        cx.update(|cx| {
            session(target, cx).unwrap().update(cx, |s, cx| {
                let line = s.document().lines().nth(1).unwrap().id;
                assert!(s.edit_draft_text(line, b"edited".to_vec(), cx));
                assert!(s.commit_draft(cx));
            });
        });
        cx.update(|cx| assert_eq!(differing(target, cx), Some(vec![1])));

        let replacement = cx.update(|cx| {
            let document = session(target, cx).unwrap().read(cx).document().clone();
            ws.update(cx, |w, cx| w.replace_with_unsaved(target, document, cx))
                .unwrap()
        });
        cx.update(|cx| {
            assert_eq!(differing(target, cx), None);
            assert_eq!(differing(replacement, cx), Some(vec![1]));
            let reference = reference(cx).unwrap();
            ws.update(cx, |w, cx| w.close(reference, cx));
        });
        cx.update(|cx| assert_eq!(differing(replacement, cx), None));
        let _ = fs::remove_dir_all(&dir);
    }
}
