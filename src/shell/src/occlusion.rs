use std::collections::HashMap;
use std::panic::Location;

use gpui::{
    App, Bounds, Context, ElementId, EventEmitter, IntoElement, Pixels, RenderOnce, Styled as _,
    Window, WindowId, canvas,
};

/// Identifier for one active shell overlay occlusion entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct OcclusionId(pub u64);

/// Window-local area occluded by an open menu, dialog, sheet, or inline overlay.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum OcclusionRegion {
    Window,
    Rect(Bounds<Pixels>),
    /// A toast or tooltip. It covers only its own place.
    Notice(Bounds<Pixels>),
}

impl OcclusionRegion {
    #[inline]
    pub fn covers(self, rect: Bounds<Pixels>) -> bool {
        match self {
            Self::Window => true,
            Self::Rect(bounds) => bounds.intersects(&rect),
            Self::Notice(_) => false,
        }
    }
}

/// Event emitted by [`OverlayOcclusion`] whenever active occlusion entries change for a window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayOcclusionEvent {
    Changed { window_id: WindowId },
}

#[derive(Debug, Clone, Copy)]
struct OcclusionEntry {
    window_id: WindowId,
    region: OcclusionRegion,
}

/// Tracks active GPUI overlays per window so native child views avoid punch-through (Q1147).
pub struct OverlayOcclusion {
    entries: HashMap<OcclusionId, OcclusionEntry>,
    next_id: u64,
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
            next_id: 1,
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
            .any(|entry| entry.window_id == window_id && entry.region.covers(rect))
    }

    /// The places in `area` that toasts and tooltips need.
    pub fn notices_in(&self, window_id: WindowId, area: Bounds<Pixels>) -> Vec<Bounds<Pixels>> {
        let mut notices: Vec<_> = self
            .entries
            .iter()
            .filter(|(_, entry)| entry.window_id == window_id)
            .filter_map(|(id, entry)| match entry.region {
                OcclusionRegion::Notice(notice) if notice.intersects(&area) => {
                    Some((id.0, notice.intersect(&area)))
                }
                _ => None,
            })
            .collect();
        notices.sort_unstable_by_key(|(id, _)| *id);
        notices.into_iter().map(|(_, notice)| notice).collect()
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
}

struct ShownPopup {
    window_id: WindowId,
    drawn_at: Option<Bounds<Pixels>>,
    occlusion: Option<OcclusionId>,
}

impl ShownPopup {
    fn drawn(&mut self, bounds: Bounds<Pixels>, region: RegionOf, cx: &mut Context<Self>) {
        let is_first_part = self.drawn_at.is_none();
        self.drawn_at = Some(self.drawn_at.map_or(bounds, |drawn| drawn.union(&bounds)));
        if is_first_part {
            let popup = cx.entity().downgrade();
            cx.defer(move |cx| {
                let _ = popup.update(cx, |popup, cx| popup.report(region, cx));
            });
        }
    }

    fn report(&mut self, region: RegionOf, cx: &mut App) {
        let Some(bounds) = self.drawn_at.take() else {
            return;
        };
        if self.occlusion.is_some() {
            update_global_occlusion(self.occlusion, region(bounds), cx);
        } else {
            self.occlusion = acquire_global_occlusion(Some(self.window_id), region(bounds), cx);
        }
    }
}

type RegionOf = fn(Bounds<Pixels>) -> OcclusionRegion;

#[derive(IntoElement)]
struct OverWebViews {
    key: ElementId,
    region: RegionOf,
}

impl RenderOnce for OverWebViews {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let popup = window.use_keyed_state(self.key, cx, |window, cx| {
            cx.on_release(|popup: &mut ShownPopup, cx| {
                release_global_occlusion(&mut popup.occlusion, cx);
            })
            .detach();
            ShownPopup {
                window_id: window.window_handle().window_id(),
                drawn_at: None,
                occlusion: None,
            }
        });
        canvas(
            move |bounds, _, cx| popup.update(cx, |popup, cx| popup.drawn(bounds, self.region, cx)),
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }
}

/// Add this to every menu, list or dialog that is drawn over the panels: a web view is a native
/// window above all that the app draws, so a picture of its page takes its place meanwhile.
#[track_caller]
pub fn covers_web_views() -> impl IntoElement {
    OverWebViews {
        key: ElementId::CodeLocation(*Location::caller()),
        region: OcclusionRegion::Rect,
    }
}

/// Like [`covers_web_views`] for toasts and tooltips, which leave the page around them usable.
#[track_caller]
pub fn cuts_into_web_views() -> impl IntoElement {
    OverWebViews {
        key: ElementId::CodeLocation(*Location::caller()),
        region: OcclusionRegion::Notice,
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
