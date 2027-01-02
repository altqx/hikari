use std::rc::Rc;

use gpui::App;
use hikari_grid_core::{set_line_details, shared_detail, speakers};
use hikari_settings::WindowId;
use hikari_shell::{InputRequest, PickRequest, QuickPickItem, ask_for, pick_from, shown_lines};
use hikari_subtitle::DetailsChange;

use super::kit::{self, tr};
use super::{active_session, with_active_session};

const ASKER: &str = "lineSpeaker";
const TITLE: &str = "grid-speaker";
const NONE: &str = "none";
const NEW: &str = "new";
const NAMED: &str = "named:";

pub(super) fn open(shell: WindowId, cx: &mut App) {
    let shown = shown_lines(cx);
    let (names, current) = with_active_session(shell, cx, |session| {
        let visible = |id| shown.as_ref().is_none_or(|lines| lines.contains(&id));
        let current = shared_detail(session, Some(&visible), |line| line.details.speaker.clone());
        (speakers(session.document()), current)
    })
    .unwrap_or_default();
    let named = |name: &str| format!("{NAMED}{name}");
    let mut items: Vec<_> = names
        .iter()
        .map(|name| QuickPickItem::new(named(name), name))
        .collect();
    items.push(QuickPickItem {
        always_show: true,
        ..QuickPickItem::new(NEW, tr(cx, "grid-new-speaker"))
    });
    items.push(QuickPickItem {
        description: tr(cx, "grid-uses-the-actor").into(),
        ..QuickPickItem::new(NONE, tr(cx, "grid-none"))
    });
    let request = PickRequest {
        asker: ASKER,
        title: tr(cx, TITLE).into(),
        placeholder: tr(cx, "grid-line-speaker").into(),
        items,
        selected: current.map(|speaker| speaker.as_deref().map_or(NONE.to_owned(), named)),
        window: Some(shell),
    };
    let chosen = move |id: Option<String>, cx: &mut App| match id.as_deref() {
        Some(NEW) => ask_new(shell, cx),
        Some(NONE) => set_speaker("", shell, cx),
        Some(id) => set_speaker(id.strip_prefix(NAMED).unwrap_or(id), shell, cx),
        None => {}
    };
    pick_from(request, chosen, cx);
}

fn ask_new(shell: WindowId, cx: &mut App) {
    let request = InputRequest {
        asker: ASKER,
        title: tr(cx, TITLE).into(),
        prompt: tr(cx, "grid-line-speaker").into(),
        check: Some(Rc::new(|name, cx| {
            let is_empty = name.trim().is_empty();
            is_empty.then(|| tr(cx, "explorer-type-a-name").into())
        })),
        window: Some(shell),
        ..InputRequest::default()
    };
    let typed = move |name: Option<String>, cx: &mut App| {
        if let Some(name) = name {
            set_speaker(name.trim(), shell, cx);
        }
    };
    ask_for(request, typed, cx);
}

fn set_speaker(speaker: &str, shell: WindowId, cx: &mut App) {
    let Some((_, session)) = active_session(shell, cx) else {
        return;
    };
    let shown = shown_lines(cx);
    let visible = |id| shown.as_ref().is_none_or(|lines| lines.contains(&id));
    let change = DetailsChange::speaker(speaker);
    let done = session.update(cx, |session, cx| {
        session.update_session(cx, |session| {
            set_line_details(session, &change, Some(&visible))
        })
    });
    kit::accepted(done, TITLE, &session, cx);
}
