//! Which open `.hss` files may run the Lua of their templates and graphs.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::sync::Arc;

use gpui::{App, BorrowAppContext as _, Global};
use hikari_document::DocumentId;
use hikari_hss::HssBlock;
use hikari_hss_generate::{LuaCodeId, LuaPermission, graph_code, lua_codes};
use hikari_hss_session::HssBinding;
use hikari_settings::{SettingValue, WindowId, ids};

use crate::{SettingsHandle, WorkspaceHandle};

const MAIN: WindowId = WindowId(0);
const REMEMBERED: usize = 1000;

type FolderTrusted = fn(&Path, &App) -> bool;

/// Observe it to hear when the user allows a file's Lua.
#[derive(Default)]
pub struct HssLua {
    folder_trusted: Option<FolderTrusted>,
    allowed: HashMap<DocumentId, BTreeSet<LuaCodeId>>,
    closed: HashMap<DocumentId, BTreeSet<LuaCodeId>>,
    held: RefCell<HashMap<DocumentId, (u64, Arc<HeldLua>)>>,
}

impl Global for HssLua {}

/// The Lua in a file as it is now.
#[derive(Debug, Default, PartialEq, Eq)]
struct HeldLua {
    codes: BTreeSet<LuaCodeId>,
    graph_codes: Vec<LuaCodeId>,
    templates: usize,
}

/// What waits for the user's yes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WaitingLua {
    pub templates: usize,
    pub graphs: usize,
}

pub fn install_hss_lua(folder_trusted: FolderTrusted, cx: &mut App) {
    cx.default_global::<HssLua>().folder_trusted = Some(folder_trusted);
}

fn held(document: DocumentId, cx: &App) -> Option<Arc<HeldLua>> {
    let session = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
    let session = session.session(document, cx)?;
    let binding = HssBinding::of(session.document())?;
    let version = session.version();
    let state = cx.try_global::<HssLua>();
    if let Some((of, held)) = state.and_then(|s| s.held.borrow().get(&document).cloned())
        && of == version
    {
        return Some(held);
    }
    let graph_codes = binding.blocks().filter_map(|block| match block {
        HssBlock::Graph(graph) => graph_code(graph),
        _ => None,
    });
    let is_template = |block: &&HssBlock| matches!(block, HssBlock::Template(_));
    let held = Arc::new(HeldLua {
        codes: lua_codes(binding.blocks()),
        graph_codes: graph_codes.collect(),
        templates: binding.blocks().filter(is_template).count(),
    });
    if let Some(state) = state {
        let entry = (version, Arc::clone(&held));
        state.held.borrow_mut().insert(document, entry);
    }
    Some(held)
}

fn entry(code: &LuaCodeId, file: &Path) -> String {
    format!("{} {}", code.as_str(), file.to_string_lossy())
}

/// The Lua that the user allowed in saved files, as the settings have it now.
#[derive(Debug, Clone, Default)]
pub struct RememberedLua(Vec<String>);

impl RememberedLua {
    pub fn of(cx: &App) -> Self {
        let settings = cx.try_global::<SettingsHandle>();
        let entries = settings.map(|s| s.0.read(cx).list(ids::TRUST_HSS_LUA, MAIN));
        Self(entries.unwrap_or_default())
    }

    pub fn in_file(&self, file: &Path) -> BTreeSet<LuaCodeId> {
        let file = file.to_string_lossy();
        let codes = self.0.iter().filter_map(|entry| {
            let (code, of) = entry.split_once(' ')?;
            (of == file).then(|| LuaCodeId::parse(code)).flatten()
        });
        codes.collect()
    }
}

/// Which of `document`'s Lua may run. Changed code isn't in it, and code that was undone back is.
pub fn hss_lua_permission(document: DocumentId, cx: &App) -> LuaPermission {
    let Some(workspace) = cx.try_global::<WorkspaceHandle>() else {
        return LuaPermission::Denied;
    };
    let file = workspace.0.read(cx).destination(document);
    let folder = file.and_then(Path::parent);
    let folder_trusted = cx.try_global::<HssLua>().and_then(|s| s.folder_trusted);
    if folder
        .zip(folder_trusted)
        .is_some_and(|(folder, trusted)| trusted(folder, cx))
    {
        return LuaPermission::Allowed;
    }
    LuaPermission::Only(Arc::new(codes_with_a_yes(document, file, cx)))
}

/// The codes that the user said yes to, in this session or before.
fn codes_with_a_yes(document: DocumentId, file: Option<&Path>, cx: &App) -> BTreeSet<LuaCodeId> {
    let state = cx.try_global::<HssLua>();
    let mut codes = state
        .and_then(|state| state.allowed.get(&document))
        .cloned()
        .unwrap_or_default();
    let remembered = file.map(|file| RememberedLua::of(cx).in_file(file));
    codes.extend(remembered.into_iter().flatten());
    codes
}

/// `None` when all of the file's Lua may run, or it has none.
pub fn waiting_hss_lua(document: DocumentId, cx: &App) -> Option<WaitingLua> {
    let held = held(document, cx).filter(|held| !held.codes.is_empty())?;
    let permission = hss_lua_permission(document, cx);
    let waits = |code: &&LuaCodeId| !permission.allows(code);
    let waiting = held.codes.iter().filter(waits).count();
    if waiting == 0 {
        return None;
    }
    let graphs: BTreeSet<_> = held.graph_codes.iter().filter(waits).collect();
    Some(WaitingLua {
        templates: if waiting > graphs.len() {
            held.templates
        } else {
            0
        },
        graphs: held.graph_codes.iter().filter(waits).count(),
    })
}

/// The names of all the Lua in `document` as it is now.
pub fn hss_lua_codes(document: DocumentId, cx: &App) -> BTreeSet<LuaCodeId> {
    held(document, cx).map_or_else(BTreeSet::new, |held| held.codes.clone())
}

/// The user said yes to all the Lua in `document` as it is now.
pub fn allow_hss_lua(document: DocumentId, cx: &mut App) {
    if let Some(held) = held(document, cx) {
        allow_hss_lua_codes(document, held.codes.clone(), cx);
    }
}

/// The user wrote these codes, or said yes to them.
pub fn allow_hss_lua_codes(document: DocumentId, codes: BTreeSet<LuaCodeId>, cx: &mut App) {
    remember(document, &codes, cx);
    cx.default_global::<HssLua>();
    cx.update_global::<HssLua, _>(|state, _| {
        state.allowed.entry(document).or_default().extend(codes);
    });
}

/// Runs `edit`, the user's own change of the code. A file whose Lua may run keeps that.
pub fn edit_hss_lua<R>(document: DocumentId, cx: &mut App, edit: impl FnOnce(&mut App) -> R) -> R {
    let may_run = waiting_hss_lua(document, cx).is_none();
    let result = edit(cx);
    if may_run && waiting_hss_lua(document, cx).is_some() {
        allow_hss_lua(document, cx);
    }
    result
}

/// After a save: the file under its name now may run what the user said yes to. What runs because
/// of its folder isn't remembered.
pub fn hss_lua_saved(document: DocumentId, cx: &mut App) {
    let codes = hss_lua_codes(document, cx);
    let workspace = cx.try_global::<WorkspaceHandle>().map(|ws| ws.0.read(cx));
    let file = workspace.and_then(|workspace| workspace.destination(document));
    if codes.is_subset(&codes_with_a_yes(document, file, cx)) {
        remember(document, &codes, cx);
    }
}

fn remember(document: DocumentId, codes: &BTreeSet<LuaCodeId>, cx: &mut App) {
    let workspace = cx.global::<WorkspaceHandle>().0.read(cx);
    if let Some(file) = workspace.destination(document).map(Path::to_path_buf) {
        remember_hss_lua(&file, codes, cx);
    }
}

/// Whether the user said yes to `code` in `file`, which doesn't have to be open.
pub fn is_hss_lua_remembered(file: &Path, code: &LuaCodeId, cx: &App) -> bool {
    RememberedLua::of(cx).in_file(file).contains(code)
}

/// The user said yes to `codes` in `file`, which doesn't have to be open.
pub fn remember_hss_lua(file: &Path, codes: &BTreeSet<LuaCodeId>, cx: &mut App) {
    let Some(settings) = cx.try_global::<SettingsHandle>().map(|s| s.0.clone()) else {
        return;
    };
    settings.update(cx, |settings, cx| {
        let mut entries = settings.list(ids::TRUST_HSS_LUA, MAIN);
        let new: Vec<String> = codes
            .iter()
            .map(|code| entry(code, file))
            .filter(|entry| !entries.contains(entry))
            .collect();
        if new.is_empty() {
            return;
        }
        entries.extend(new);
        entries.drain(..entries.len().saturating_sub(REMEMBERED));
        let _ = settings.set(ids::TRUST_HSS_LUA, SettingValue::List(entries), cx);
        settings.flush();
    });
}

/// The user closed the bar about `document`'s Lua. It comes back when the code changes.
pub fn close_hss_lua_bar(document: DocumentId, cx: &mut App) {
    let codes = held(document, cx).map(|held| held.codes.clone());
    let state = cx.default_global::<HssLua>();
    state.closed.insert(document, codes.unwrap_or_default());
}

pub fn is_hss_lua_bar_closed(document: DocumentId, cx: &App) -> bool {
    let closed = cx
        .try_global::<HssLua>()
        .and_then(|state| state.closed.get(&document));
    let held = held(document, cx);
    closed.is_some_and(|codes| held.is_some_and(|held| held.codes.is_subset(codes)))
}
