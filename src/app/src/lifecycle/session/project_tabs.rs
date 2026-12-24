use super::*;

/// qt-final `ProjectWindows::keepTabs`: writes `window`'s tabs to `file`, for its project at `root`.
pub(crate) fn keep(window: WindowId, root: &str, file: &Path, cx: &mut App) {
    if let Some(session) = tabs_in(window, root, cx) {
        write_session(file, &session);
    }
}

/// [`keep`] for an app that closes.
pub(crate) fn keep_before_exit(window: WindowId, root: &str, file: PathBuf, cx: &mut App) {
    if let Some(session) = tabs_in(window, root, cx) {
        crate::background_writes::write(move || {
            write_session(&file, &session);
        });
    }
}

fn tabs_in(window: WindowId, root: &str, cx: &mut App) -> Option<SessionJson> {
    let documents = session_documents(cx);
    let mut session = current_session(cx);
    let ws = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
    let shown = ws.last_document_in(window);
    session.tabs = documents
        .into_iter()
        .zip(session.tabs)
        .filter(|(document, _)| ws.window_of(*document) == Some(window))
        .map(|(document, mut tab)| {
            forget_arrangement(&mut tab);
            tab.active = shown == Some(document);
            tab
        })
        .collect();
    if session.tabs.is_empty() {
        return None;
    }
    session.windows = vec![json!({ "project": root })];
    Some(session)
}

fn read(root: &str, file: &Path, cx: &App) -> Option<SessionJson> {
    let session = read_session_at(file, cx)?;
    let ours = session.windows.first()?["project"].as_str() == Some(root);
    (ours && !session.tabs.is_empty()).then_some(session)
}

/// The names of the tabs kept in `file` for the project at `root`.
pub(crate) fn names(root: &str, file: &Path, cx: &App) -> Vec<String> {
    read(root, file, cx).map_or_else(Vec::new, |session| session.names())
}

/// qt-final `reopenProjectTabs`: opens the tabs kept in `file` in `window`, as a restored session does.
pub(crate) fn reopen(window: WindowId, root: &str, file: &Path, cx: &mut App) -> usize {
    let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) else {
        return 0;
    };
    let Some(session) = read(root, file, cx).filter(|_| cx.has_global::<SessionState>()) else {
        return 0;
    };
    ws.update(cx, |ws, cx| ws.activate_window(window, cx));
    let count = session.tabs.len();
    let mut shown: Option<(DocumentId, bool)> = None;
    let mut loading = Vec::new();
    for mut tab in session.tabs {
        forget_arrangement(&mut tab);
        let document = open_saved_tab(&tab, &mut loading, cx);
        if tab.active || shown.is_none_or(|(_, active)| !active) {
            shown = Some((document, tab.active));
        }
        carry(tab, cx);
    }
    if let Some((document, _)) = shown {
        ws.update(cx, |ws, cx| ws.set_active(document, cx));
        loading.sort_by_key(|&id| id != document);
    }
    for document in loading {
        load_subtitles(document, Asked::WithTheSession, cx);
    }
    crate::banners::changed(cx);
    save_last_session_soon(cx);
    count
}
