use std::collections::HashMap;
use std::sync::Arc;

use gpui::{App, BorrowAppContext as _, Entity, Global, Subscription};
use hikari_document::DocumentId;
use hikari_grid_core::LineComparison as GridLineComparison;
use hikari_panel_grid::set_grid_comparison;
use hikari_settings::{SettingValue, WindowId};
use hikari_shell::{
    CommandAvailability, CommandError, CommandRegistry, DocumentSessionChanged,
    DocumentSessionEntity, SettingsHandle, WorkspaceChanged, WorkspaceEntity, WorkspaceHandle,
};
use hikari_tools::subtitle_comparison::{
    ComparedDocument, SubtitleComparison, common_styles, compare_by,
};
use serde_json::{Value, json};

pub(crate) const COMPARE_WITH_REFERENCE: &str = "GLOBAL_COMPARE_WITH_REFERENCE";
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
    revisions: HashMap<DocumentId, u64>,
    watched: Vec<Subscription>,
    tables: HashMap<DocumentId, Arc<[GridLineComparison]>>,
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
    workspace(cx).map_or_else(Vec::new, |ws| ws.read(cx).open_documents().to_vec())
}

// MUST KILL: no reference Document until W9's reference slot lands; then this reads it.
fn reference(_cx: &App) -> Option<DocumentId> {
    None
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

fn note_revisions(ids: [DocumentId; 2], cx: &mut App) {
    let revisions: Vec<(DocumentId, u64)> = ids
        .into_iter()
        .filter_map(|id| Some((id, session(id, cx)?.read(cx).session().revision())))
        .collect();
    cx.update_global::<Comparison, _>(|c, _| c.revisions.extend(revisions));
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
    note_revisions([first, second], cx);
    watch([first, second], cx);
    publish(cx);
    true
}

/// qt-final `refreshComparison`: recompares once either compared Document has a new revision.
fn refresh(cx: &mut App) {
    let (Some(first), Some(second)) = (
        cx.global::<Comparison>().model.first(),
        cx.global::<Comparison>().model.second(),
    ) else {
        return;
    };
    let (first, second) = (DocumentId(first), DocumentId(second));
    let (Some(a), Some(b)) = (session(first, cx), session(second, cx)) else {
        return;
    };
    let edited = [(first, &a), (second, &b)].iter().any(|(id, entity)| {
        cx.global::<Comparison>().revisions.get(id).copied()
            != Some(entity.read(cx).session().revision())
    });
    if !edited {
        return;
    }
    let by = compare_type(cx);
    cx.update_global::<Comparison, _>(|c, cx| {
        let (a, b) = (a.read(cx), b.read(cx));
        c.model.recompare(&compared(a), &compared(b), by);
    });
    note_revisions([first, second], cx);
    publish(cx);
}

fn turn_off(cx: &mut App) {
    cx.update_global::<Comparison, _>(|c, _| {
        c.model.remove();
        c.revisions.clear();
        c.watched.clear();
    });
    publish(cx);
}

fn forget(id: DocumentId, cx: &mut App) {
    cx.update_global::<Comparison, _>(|c, _| {
        c.model.remove();
        c.model.forget(id.0);
        c.revisions.clear();
        c.watched.clear();
    });
    publish(cx);
}

pub(crate) fn compare_with_reference(cx: &mut App) -> bool {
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

impl Comparison {
    /// The Document compared with `target`, when `target` is one side of the compared pair.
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

pub(crate) fn compared_partner(cx: &App) -> Option<DocumentId> {
    cx.try_global::<Comparison>()?.partner(editing_target(cx)?)
}

/// qt-final `LineComparison::matchedRow` of `row` in `document`'s table.
pub(crate) fn matched_row(document: DocumentId, row: usize, cx: &App) -> Option<usize> {
    cx.try_global::<Comparison>()?
        .table(document)?
        .get(row)?
        .matched_row
}

/// qt-final `comparedReferenceRow`: the reference row the editing target's Document row is paired with.
pub(crate) fn compared_reference_row(document_row: usize, cx: &App) -> Option<usize> {
    let reference = reference(cx)?;
    if compared_partner(cx)? != reference {
        return None;
    }
    matched_row(editing_target(cx)?, document_row, cx)
}

/// qt-final `openComparisonMenu`: the tab menu's Subtitle comparison submenu for tab `index`.
fn menu_state(index: Option<usize>, cx: &mut App) -> Value {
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
                json!({ "name": String::from_utf8_lossy(&item.name), "checked": item.checked })
            })
            .collect();
    }
    let by = compare_type(cx);
    let comparison = &cx.global::<Comparison>().model;
    json!({
        "enabled": can_compare || comparison.active(),
        "canCompare": can_compare,
        "active": comparison.active(),
        "times": by & compare_by::TIMES != 0,
        "visible": by & compare_by::VISIBLE != 0,
        "selections": by & compare_by::SELECTIONS != 0,
        "selectionsEnabled": selections_enabled,
        "styles": by & compare_by::STYLES != 0,
        "chosenStyles": comparison.chosen_styles_shown(),
        "styleItems": style_items,
    })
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

fn toggle_style(name: &str, checked: bool, cx: &mut App) -> bool {
    let by = compare_type(cx);
    let (by, styles, shown) = cx.update_global::<Comparison, _>(|c, _| {
        let by = c.model.toggle_style(by, name.as_bytes(), checked);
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
        reg.register_handler(COMPARE_WITH_REFERENCE, |_, _, cx| {
            Ok(json!({ "compared": compare_with_reference(cx) }))
        });
        reg.set_availability(COMPARE_WITH_REFERENCE, |cx| {
            if editing_target(cx).is_some() {
                CommandAvailability::Enabled
            } else {
                CommandAvailability::Disabled(None)
            }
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
            Ok(menu_state(index_arg(args), cx))
        });
        reg.register_handler(TOGGLE_BIT, |args, _, cx| {
            let bit = args.get("bit").and_then(Value::as_i64).unwrap_or(0) as i32;
            Ok(json!({ "type": toggle_bit(bit, cx) }))
        });
        reg.register_handler(TOGGLE_STYLE, |args, _, cx| {
            let name = args.get("name").and_then(Value::as_str).unwrap_or_default();
            let checked = args
                .get("checked")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            Ok(json!({ "chosenStyles": toggle_style(name, checked, cx) }))
        });
    });
}

/// Installs the comparison state, its commands, and the Document close rule (closing either turns it off).
pub(crate) fn install(cx: &mut App) {
    cx.set_global(Comparison::default());
    register_commands(cx);
    if let Some(ws) = workspace(cx) {
        cx.subscribe(&ws, |_, ev: &WorkspaceChanged, cx| {
            if let WorkspaceChanged::Closed(id) = ev {
                forget(*id, cx);
            }
        })
        .detach();
    }
}
