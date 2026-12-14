use std::sync::Arc;

use gpui::{App, AppContext as _, Entity, EntityId, Global, Subscription};
use hikari_ass::{SaveOptions, encode_ass};
use hikari_panel_video::{VideoFrameSource as _, active_video_panel};
use hikari_shell::{MediaSessionChanged, MediaSessionHandle, WorkspaceHandle};

use crate::video_wiring::LiveVideoHandle;

struct VisualPreviewSync {
    _media: Option<Subscription>,
    _workspace: Option<Subscription>,
    session: Option<(EntityId, Subscription)>,
    last: Option<(bool, u64)>,
}

struct VisualPreviewSyncHandle {
    _sync: Entity<VisualPreviewSync>,
}

impl Global for VisualPreviewSyncHandle {}

fn push_subtitles(this: &mut VisualPreviewSync, cx: &mut App) {
    let Some(live) = cx.try_global::<LiveVideoHandle>().map(|h| Arc::clone(&h.0)) else {
        return;
    };
    if live.metadata().is_none() {
        return;
    }
    let preview = cx
        .try_global::<MediaSessionHandle>()
        .map(|h| h.0.read(cx).preview_override().clone());
    let (key, bytes) = match preview {
        Some(p) if p.active => ((true, p.revision), p.ass_bytes.to_vec()),
        _ => {
            let Some(session) = cx
                .try_global::<WorkspaceHandle>()
                .and_then(|w| w.0.read(cx).active_session_entity())
            else {
                return;
            };
            let session = session.read(cx).session();
            (
                (false, session.revision()),
                encode_ass(session.parts(), SaveOptions::default()),
            )
        }
    };
    if this.last == Some(key) {
        return;
    }
    this.last = Some(key);
    if live.set_subtitles(bytes).is_ok()
        && let Some(panel) = active_video_panel(cx)
    {
        panel.update(cx, |_, cx| cx.notify());
    }
}

fn follow_active_session(this: &mut VisualPreviewSync, cx: &mut gpui::Context<VisualPreviewSync>) {
    let current = cx
        .try_global::<WorkspaceHandle>()
        .and_then(|w| w.0.read(cx).active_session_entity());
    match current {
        Some(ent)
            if this
                .session
                .as_ref()
                .is_some_and(|(id, _)| *id == ent.entity_id()) => {}
        Some(ent) => {
            let sub = cx.observe(&ent, |this, _, cx| push_subtitles(this, cx));
            this.session = Some((ent.entity_id(), sub));
        }
        None => this.session = None,
    }
}

/// Re-renders the video's subtitles while a visual tool previews a drag, and after it commits.
pub fn install_visual_preview_wiring(cx: &mut App) {
    if cx.has_global::<VisualPreviewSyncHandle>() {
        return;
    }
    let entity = cx.new(|cx| {
        let media = cx
            .try_global::<MediaSessionHandle>()
            .map(|h| h.0.clone())
            .map(|m| {
                cx.subscribe(
                    &m,
                    |this: &mut VisualPreviewSync, _, ev: &MediaSessionChanged, cx| {
                        if ev.preview_changed || ev.timeline_changed {
                            if ev.timeline_changed {
                                this.last = None;
                            }
                            push_subtitles(this, cx);
                        }
                    },
                )
            });
        let workspace = cx
            .try_global::<WorkspaceHandle>()
            .map(|h| h.0.clone())
            .map(|w| {
                cx.observe(&w, |this, _, cx| {
                    follow_active_session(this, cx);
                    push_subtitles(this, cx);
                })
            });
        let mut this = VisualPreviewSync {
            _media: media,
            _workspace: workspace,
            session: None,
            last: None,
        };
        follow_active_session(&mut this, cx);
        this
    });
    cx.set_global(VisualPreviewSyncHandle { _sync: entity });
}
