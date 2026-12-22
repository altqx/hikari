use std::collections::HashMap;

use gpui::{
    App, Bounds, Context, EventEmitter, Global, IntoElement, Pixels, Styled as _, Window, WindowId,
    canvas,
};

/// Identifier for one active shell overlay occlusion entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct OcclusionId(pub u64);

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
}

/// Where popups are in the frame that is being drawn.
#[derive(Default)]
struct PopupsInFrame(HashMap<WindowId, Vec<Bounds<Pixels>>>);

impl Global for PopupsInFrame {}

/// Add this to anything that is drawn over the panels: a web view is a native window above all that
/// the app draws, so its panel moves it away from here.
pub fn covers_web_views() -> impl IntoElement {
    canvas(
        |bounds, window, cx| {
            let id = window.window_handle().window_id();
            let popups = &mut cx.default_global::<PopupsInFrame>().0;
            let is_first = !popups.contains_key(&id);
            popups.entry(id).or_default().push(bounds);
            if is_first {
                window.defer(cx, move |_, cx| {
                    cx.default_global::<PopupsInFrame>().0.remove(&id);
                });
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// Whether a popup is over `area`. Only known while the window is painted.
pub fn is_under_popup(area: Bounds<Pixels>, window: &Window, cx: &App) -> bool {
    let id = window.window_handle().window_id();
    cx.try_global::<PopupsInFrame>()
        .and_then(|popups| popups.0.get(&id))
        .is_some_and(|popups| popups.iter().any(|popup| popup.intersects(&area)))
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
