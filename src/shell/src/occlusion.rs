use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use gpui::{App, AsyncApp, Bounds, Context, Entity, EventEmitter, Pixels, WindowId};

/// Default fallback deadline for [`OverlayOcclusion::prepare_and_run`] when a hook stays pending.
pub const DEFAULT_OCCLUSION_PREPARE_TIMEOUT: Duration = Duration::from_millis(60);

/// Identifier for one active shell overlay occlusion entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct OcclusionId(pub u64);

/// Token handed to a pending prepare hook to signal completion via [`OverlayOcclusion::complete_prepare`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PrepareToken(pub u64);

/// Window-local area occluded by an open menu, dialog, sheet, or inline overlay.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum OcclusionRegion {
    Window,
    Rect(Bounds<Pixels>),
}

impl OcclusionRegion {
    #[inline]
    pub fn intersects(self, rect: Bounds<Pixels>) -> bool {
        match self {
            Self::Window => true,
            Self::Rect(bounds) => bounds.intersects(&rect),
        }
    }
}

/// Immediate or deferred result returned by an [`OcclusionPrepareHook`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrepareOutcome {
    Ready,
    Pending,
}

/// Event emitted by [`OverlayOcclusion`] whenever active occlusion entries change for a window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayOcclusionEvent {
    Changed { window_id: WindowId },
}

/// Hook invoked before showing an overlay so native-window hosts (such as embedded webviews) can snapshot and park.
pub type OcclusionPrepareHook =
    Arc<dyn Fn(WindowId, OcclusionRegion, PrepareToken, &mut App) -> PrepareOutcome + Send + Sync>;

type ReadyCallback = Box<dyn FnOnce(&mut App) + 'static>;

#[derive(Debug, Clone, Copy)]
struct OcclusionEntry {
    window_id: WindowId,
    region: OcclusionRegion,
}

struct PendingPrepare {
    id: u64,
    remaining_tokens: Vec<PrepareToken>,
    on_ready: Option<ReadyCallback>,
}

/// Tracks active GPUI overlays per window so native child views avoid punch-through (Q1147).
pub struct OverlayOcclusion {
    entries: HashMap<OcclusionId, OcclusionEntry>,
    prepare_hooks: Vec<(String, OcclusionPrepareHook)>,
    pending_prepares: Vec<PendingPrepare>,
    next_id: u64,
    next_token: u64,
    next_batch: u64,
}

impl EventEmitter<OverlayOcclusionEvent> for OverlayOcclusion {}

impl Default for OverlayOcclusion {
    fn default() -> Self {
        Self::new()
    }
}

impl OverlayOcclusion {
    pub fn new() -> Self {
        Self {
            entries: HashMap::new(),
            prepare_hooks: Vec::new(),
            pending_prepares: Vec::new(),
            next_id: 1,
            next_token: 1,
            next_batch: 1,
        }
    }

    pub fn acquire(
        &mut self,
        window_id: WindowId,
        region: OcclusionRegion,
        cx: &mut Context<Self>,
    ) -> OcclusionId {
        let id = OcclusionId(self.next_id);
        self.next_id = self.next_id.wrapping_add(1).max(1);
        self.entries
            .insert(id, OcclusionEntry { window_id, region });
        cx.emit(OverlayOcclusionEvent::Changed { window_id });
        cx.notify();
        id
    }

    pub fn update(
        &mut self,
        id: OcclusionId,
        region: OcclusionRegion,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(entry) = self.entries.get_mut(&id) else {
            return false;
        };
        if entry.region == region {
            return true;
        }
        entry.region = region;
        let window_id = entry.window_id;
        cx.emit(OverlayOcclusionEvent::Changed { window_id });
        cx.notify();
        true
    }

    pub fn release(&mut self, id: OcclusionId, cx: &mut Context<Self>) -> bool {
        let Some(removed) = self.entries.remove(&id) else {
            return false;
        };
        cx.emit(OverlayOcclusionEvent::Changed {
            window_id: removed.window_id,
        });
        cx.notify();
        true
    }

    pub fn is_occluded(&self, window_id: WindowId, rect: Bounds<Pixels>) -> bool {
        self.entries
            .values()
            .any(|entry| entry.window_id == window_id && entry.region.intersects(rect))
    }

    pub fn active_count(&self, window_id: WindowId) -> usize {
        self.entries
            .values()
            .filter(|entry| entry.window_id == window_id)
            .count()
    }

    /// Removes all occlusion entries belonging to `window_id` (for example when a secondary window closes).
    pub fn clear_window(&mut self, window_id: WindowId, cx: &mut Context<Self>) -> usize {
        let before = self.entries.len();
        self.entries.retain(|_, entry| entry.window_id != window_id);
        let removed = before - self.entries.len();
        if removed > 0 {
            cx.emit(OverlayOcclusionEvent::Changed { window_id });
            cx.notify();
        }
        removed
    }

    pub fn register_prepare_hook(&mut self, key: impl Into<String>, hook: OcclusionPrepareHook) {
        let key = key.into();
        if let Some((_, existing)) = self.prepare_hooks.iter_mut().find(|(k, _)| k == &key) {
            *existing = hook;
        } else {
            self.prepare_hooks.push((key, hook));
        }
    }

    pub fn unregister_prepare_hook(&mut self, key: &str) -> bool {
        let before = self.prepare_hooks.len();
        self.prepare_hooks.retain(|(k, _)| k != key);
        self.prepare_hooks.len() != before
    }

    pub fn prepare_hook_count(&self) -> usize {
        self.prepare_hooks.len()
    }

    /// Runs registered pre-show hooks and invokes `on_ready` immediately on the 0 ms zero-alloc fast path
    /// when no hooks are registered or all return [`PrepareOutcome::Ready`], or once all pending hooks
    /// call [`Self::complete_prepare`] (bounded by `timeout`).
    pub fn prepare_and_run(
        entity: &Entity<Self>,
        window_id: WindowId,
        region: OcclusionRegion,
        timeout: Duration,
        cx: &mut App,
        on_ready: impl FnOnce(&mut App) + 'static,
    ) {
        if entity.read(cx).prepare_hooks.is_empty() {
            on_ready(cx);
            return;
        }

        let (batch_id, hooks): (u64, Vec<(PrepareToken, OcclusionPrepareHook)>) =
            entity.update(cx, |this, _| {
                let batch_id = this.next_batch;
                this.next_batch = this.next_batch.wrapping_add(1).max(1);
                let hooks: Vec<(PrepareToken, OcclusionPrepareHook)> = this
                    .prepare_hooks
                    .iter()
                    .map(|(_, hook)| {
                        let token = PrepareToken(this.next_token);
                        this.next_token = this.next_token.wrapping_add(1).max(1);
                        (token, Arc::clone(hook))
                    })
                    .collect();
                let remaining_tokens: Vec<PrepareToken> =
                    hooks.iter().map(|(token, _)| *token).collect();
                this.pending_prepares.push(PendingPrepare {
                    id: batch_id,
                    remaining_tokens,
                    on_ready: None,
                });
                (batch_id, hooks)
            });

        for (token, hook) in hooks {
            if hook(window_id, region, token, cx) == PrepareOutcome::Ready {
                entity.update(cx, |this, _| {
                    let _ = this.resolve_token(token);
                });
            }
        }

        let mut on_ready_slot: Option<ReadyCallback> = Some(Box::new(on_ready));
        let ready_now = entity.update(cx, |this, _| {
            if let Some(pos) = this
                .pending_prepares
                .iter()
                .position(|batch| batch.id == batch_id)
            {
                if this.pending_prepares[pos].remaining_tokens.is_empty() {
                    this.pending_prepares.swap_remove(pos);
                    true
                } else {
                    this.pending_prepares[pos].on_ready = on_ready_slot.take();
                    false
                }
            } else {
                true
            }
        });

        if ready_now {
            if let Some(cb) = on_ready_slot.take() {
                cb(cx);
            }
            return;
        }

        let weak = entity.downgrade();
        cx.spawn(async move |cx: &mut AsyncApp| {
            cx.background_executor().timer(timeout).await;
            cx.update(|cx| {
                let Some(entity) = weak.upgrade() else {
                    return;
                };
                let cb = entity.update(cx, |this, _| this.take_pending_batch(batch_id));
                if let Some(on_ready) = cb {
                    on_ready(cx);
                }
            });
        })
        .detach();
    }

    /// Marks `token` finished and schedules the associated `on_ready` callback when it was the last pending hook.
    pub fn complete_prepare(&mut self, token: PrepareToken, cx: &mut Context<Self>) -> bool {
        let Some((matched, cb)) = self.resolve_token(token) else {
            return false;
        };
        if let Some(on_ready) = cb {
            cx.defer(move |cx| on_ready(cx));
        }
        matched
    }

    /// Synchronous variant of [`Self::complete_prepare`] running `on_ready` immediately after releasing the entity borrow.
    pub fn complete_prepare_now(entity: &Entity<Self>, token: PrepareToken, cx: &mut App) -> bool {
        let Some((matched, cb)) = entity.update(cx, |this, _| this.resolve_token(token)) else {
            return false;
        };
        if let Some(on_ready) = cb {
            on_ready(cx);
        }
        matched
    }

    fn resolve_token(&mut self, token: PrepareToken) -> Option<(bool, Option<ReadyCallback>)> {
        let idx = self
            .pending_prepares
            .iter()
            .position(|batch| batch.remaining_tokens.contains(&token))?;
        let batch = &mut self.pending_prepares[idx];
        batch.remaining_tokens.retain(|&t| t != token);
        if batch.remaining_tokens.is_empty() {
            let mut finished = self.pending_prepares.swap_remove(idx);
            Some((true, finished.on_ready.take()))
        } else {
            Some((true, None))
        }
    }

    fn take_pending_batch(&mut self, batch_id: u64) -> Option<ReadyCallback> {
        let idx = self
            .pending_prepares
            .iter()
            .position(|batch| batch.id == batch_id)?;
        let mut expired = self.pending_prepares.swap_remove(idx);
        expired.on_ready.take()
    }
}

pub(crate) fn acquire_global_occlusion(
    window_id: Option<WindowId>,
    region: OcclusionRegion,
    cx: &mut App,
) -> Option<OcclusionId> {
    let window_id = window_id?;
    let entity = cx
        .try_global::<crate::seams_adapters::OverlayOcclusionHandle>()?
        .0
        .clone();
    Some(entity.update(cx, |occ, cx| occ.acquire(window_id, region, cx)))
}

pub(crate) fn update_global_occlusion(
    id: Option<OcclusionId>,
    region: OcclusionRegion,
    cx: &mut App,
) {
    let Some(id) = id else {
        return;
    };
    let Some(entity) = cx
        .try_global::<crate::seams_adapters::OverlayOcclusionHandle>()
        .map(|h| h.0.clone())
    else {
        return;
    };
    entity.update(cx, |occ, cx| {
        occ.update(id, region, cx);
    });
}

pub(crate) fn release_global_occlusion(id: &mut Option<OcclusionId>, cx: &mut App) {
    let Some(occ_id) = id.take() else {
        return;
    };
    let Some(entity) = cx
        .try_global::<crate::seams_adapters::OverlayOcclusionHandle>()
        .map(|h| h.0.clone())
    else {
        return;
    };
    entity.update(cx, |occ, cx| {
        occ.release(occ_id, cx);
    });
}
