use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const UI_FOCUS_METHOD: &str = "_hikari/ui.focus";
pub const FOLLOW_MIN_INTERVAL: Duration = Duration::from_millis(250);

/// Monotonic clock returning elapsed time from an arbitrary fixed origin.
pub type FollowClock = Arc<dyn Fn() -> Duration + Send + Sync>;

pub fn system_follow_clock() -> FollowClock {
    let origin = Instant::now();
    Arc::new(move || origin.elapsed())
}

/// Typed focus hint emitted by the AI sidecar as tools inspect or edit project targets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum UiFocusHint {
    #[serde(rename_all = "camelCase")]
    SeekVideo {
        #[serde(default)]
        time_ms: i64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        frame: Option<i64>,
        label: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        worker: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        document: Option<u64>,
    },
    #[serde(rename_all = "camelCase")]
    HighlightLines {
        line_ids: Vec<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scroll_to: Option<i64>,
        label: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        worker: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        document: Option<u64>,
    },
    #[serde(rename_all = "camelCase")]
    FocusAudioRange {
        start_ms: i64,
        end_ms: i64,
        label: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        worker: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        document: Option<u64>,
    },
    #[serde(rename_all = "camelCase")]
    FocusNodeGraph {
        graph_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        node_id: Option<String>,
        label: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        worker: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        document: Option<u64>,
    },
    #[serde(rename_all = "camelCase")]
    FocusStyle {
        style_name: String,
        label: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        worker: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        document: Option<u64>,
    },
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct UiFocusParams {
    #[serde(default)]
    session_id: Option<String>,
    hint: UiFocusHint,
}

impl UiFocusHint {
    /// Parses a `_hikari/ui.focus` JSON-RPC notification payload into `(session_id, hint)`.
    pub fn parse_notification(params: &Value) -> Option<(Option<String>, Self)> {
        let parsed: UiFocusParams = serde_json::from_value(params.clone()).ok()?;
        Some((parsed.session_id, parsed.hint))
    }

    pub fn worker(&self) -> Option<&str> {
        match self {
            Self::SeekVideo { worker, .. }
            | Self::HighlightLines { worker, .. }
            | Self::FocusAudioRange { worker, .. }
            | Self::FocusNodeGraph { worker, .. }
            | Self::FocusStyle { worker, .. } => worker.as_deref(),
        }
    }

    pub fn document(&self) -> Option<u64> {
        match self {
            Self::SeekVideo { document, .. }
            | Self::HighlightLines { document, .. }
            | Self::FocusAudioRange { document, .. }
            | Self::FocusNodeGraph { document, .. }
            | Self::FocusStyle { document, .. } => *document,
        }
    }

    pub fn label(&self) -> &str {
        match self {
            Self::SeekVideo { label, .. }
            | Self::HighlightLines { label, .. }
            | Self::FocusAudioRange { label, .. }
            | Self::FocusNodeGraph { label, .. }
            | Self::FocusStyle { label, .. } => label,
        }
    }

    pub fn with_default_worker(mut self, fallback: Option<String>) -> Self {
        let slot = match &mut self {
            Self::SeekVideo { worker, .. }
            | Self::HighlightLines { worker, .. }
            | Self::FocusAudioRange { worker, .. }
            | Self::FocusNodeGraph { worker, .. }
            | Self::FocusStyle { worker, .. } => worker,
        };
        if slot.is_none() {
            *slot = fallback;
        }
        self
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum FollowMode {
    #[default]
    Off,
    Following {
        worker_filter: Option<String>,
    },
    PausedByUser {
        worker_filter: Option<String>,
        last_hint: Option<UiFocusHint>,
    },
}

impl FollowMode {
    pub fn worker_filter(&self) -> Option<&str> {
        match self {
            Self::Off => None,
            Self::Following { worker_filter } | Self::PausedByUser { worker_filter, .. } => {
                worker_filter.as_deref()
            }
        }
    }

    pub fn is_following(&self) -> bool {
        matches!(self, Self::Following { .. })
    }

    pub fn is_paused(&self) -> bool {
        matches!(self, Self::PausedByUser { .. })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FollowDispatch {
    Focus(UiFocusHint),
    Clear,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FollowOutcome {
    pub mode_changed: bool,
    pub dispatch: Option<FollowDispatch>,
}

impl FollowOutcome {
    fn none() -> Self {
        Self::default()
    }
}

fn worker_matches(filter: Option<&str>, hint_worker: Option<&str>) -> bool {
    match filter {
        None => hint_worker.is_none(),
        Some(target) => hint_worker == Some(target),
    }
}

/// Deterministic state machine and ≤ 4 Hz throttler for Live "Follow AI" UI spotlight mode.
pub struct FollowController {
    mode: FollowMode,
    clock: FollowClock,
    min_interval: Duration,
    last_dispatched_at: Option<Duration>,
    last_dispatched_hint: Option<UiFocusHint>,
    active_hint: Option<UiFocusHint>,
}

impl Default for FollowController {
    fn default() -> Self {
        Self::new()
    }
}

impl FollowController {
    pub fn new() -> Self {
        Self::with_clock(system_follow_clock())
    }

    pub fn with_clock(clock: FollowClock) -> Self {
        Self::with_clock_and_interval(clock, FOLLOW_MIN_INTERVAL)
    }

    pub fn with_clock_and_interval(clock: FollowClock, min_interval: Duration) -> Self {
        Self {
            mode: FollowMode::Off,
            clock,
            min_interval,
            last_dispatched_at: None,
            last_dispatched_hint: None,
            active_hint: None,
        }
    }

    pub fn set_clock(&mut self, clock: FollowClock) {
        self.clock = clock;
        self.last_dispatched_at = None;
    }

    pub fn mode(&self) -> &FollowMode {
        &self.mode
    }

    pub fn active_hint(&self) -> Option<&UiFocusHint> {
        self.active_hint.as_ref()
    }

    pub fn toggle(&mut self) -> FollowOutcome {
        match &self.mode {
            FollowMode::Off => {
                self.mode = FollowMode::Following {
                    worker_filter: None,
                };
                self.last_dispatched_at = None;
                self.last_dispatched_hint = None;
                FollowOutcome {
                    mode_changed: true,
                    dispatch: None,
                }
            }
            FollowMode::Following { .. } | FollowMode::PausedByUser { .. } => self.set_off(),
        }
    }

    pub fn set_off(&mut self) -> FollowOutcome {
        if matches!(self.mode, FollowMode::Off) {
            return FollowOutcome::none();
        }
        self.mode = FollowMode::Off;
        self.last_dispatched_at = None;
        self.last_dispatched_hint = None;
        let had_active = self.active_hint.take().is_some();
        FollowOutcome {
            mode_changed: true,
            dispatch: had_active.then_some(FollowDispatch::Clear),
        }
    }

    /// Switches Follow AI to track either the active/coordinator AI (`None`) or a Swarm worker.
    pub fn follow_worker(&mut self, worker_filter: Option<String>) -> FollowOutcome {
        if matches!(&self.mode, FollowMode::Following { worker_filter: cur } if *cur == worker_filter)
        {
            return FollowOutcome::none();
        }
        self.mode = FollowMode::Following { worker_filter };
        self.last_dispatched_at = None;
        self.last_dispatched_hint = None;
        let had_active = self.active_hint.take().is_some();
        FollowOutcome {
            mode_changed: true,
            dispatch: had_active.then_some(FollowDispatch::Clear),
        }
    }

    /// Auto-yields to manual user input when actively following. No-op when `Off` or already paused.
    pub fn pause_by_user(&mut self) -> FollowOutcome {
        let worker_filter = match &self.mode {
            FollowMode::Following { worker_filter } => worker_filter.clone(),
            FollowMode::Off | FollowMode::PausedByUser { .. } => return FollowOutcome::none(),
        };
        let last_hint = self.active_hint.take();
        let had_active = last_hint.is_some();
        self.mode = FollowMode::PausedByUser {
            worker_filter,
            last_hint,
        };
        self.last_dispatched_hint = None;
        FollowOutcome {
            mode_changed: true,
            dispatch: had_active.then_some(FollowDispatch::Clear),
        }
    }

    /// Resumes from `PausedByUser`, immediately re-dispatching the latest held hint if any.
    pub fn resume(&mut self) -> FollowOutcome {
        let (worker_filter, last_hint) = match &mut self.mode {
            FollowMode::PausedByUser {
                worker_filter,
                last_hint,
            } => (worker_filter.clone(), last_hint.take()),
            FollowMode::Off | FollowMode::Following { .. } => return FollowOutcome::none(),
        };
        self.mode = FollowMode::Following { worker_filter };
        let dispatch = if let Some(hint) = last_hint {
            let now = (self.clock)();
            self.last_dispatched_at = Some(now);
            self.last_dispatched_hint = Some(hint.clone());
            self.active_hint = Some(hint.clone());
            Some(FollowDispatch::Focus(hint))
        } else {
            self.last_dispatched_at = None;
            self.last_dispatched_hint = None;
            None
        };
        FollowOutcome {
            mode_changed: true,
            dispatch,
        }
    }

    /// Consumes an incoming focus hint, applying worker filtering, deduplication, and ≤ 4 Hz throttling.
    pub fn on_hint(&mut self, hint: UiFocusHint) -> FollowOutcome {
        match &mut self.mode {
            FollowMode::Off => FollowOutcome::none(),
            FollowMode::PausedByUser {
                worker_filter,
                last_hint,
            } => {
                if worker_matches(worker_filter.as_deref(), hint.worker()) {
                    *last_hint = Some(hint);
                }
                FollowOutcome::none()
            }
            FollowMode::Following { worker_filter } => {
                if !worker_matches(worker_filter.as_deref(), hint.worker()) {
                    return FollowOutcome::none();
                }
                if self.last_dispatched_hint.as_ref() == Some(&hint) {
                    return FollowOutcome::none();
                }
                let now = (self.clock)();
                if self
                    .last_dispatched_at
                    .is_some_and(|prev| now.saturating_sub(prev) < self.min_interval)
                {
                    return FollowOutcome::none();
                }
                self.last_dispatched_at = Some(now);
                self.last_dispatched_hint = Some(hint.clone());
                self.active_hint = Some(hint.clone());
                FollowOutcome {
                    mode_changed: false,
                    dispatch: Some(FollowDispatch::Focus(hint)),
                }
            }
        }
    }

    /// Clears active spotlight state when an AI run finishes while keeping Follow mode intact.
    pub fn on_run_ended(&mut self) -> Option<FollowDispatch> {
        self.last_dispatched_hint = None;
        if let FollowMode::PausedByUser { last_hint, .. } = &mut self.mode {
            *last_hint = None;
        }
        self.active_hint.take().map(|_| FollowDispatch::Clear)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn fake_clock() -> (Arc<AtomicU64>, FollowClock) {
        let now_ms = Arc::new(AtomicU64::new(0));
        let tick = Arc::clone(&now_ms);
        let clock: FollowClock =
            Arc::new(move || Duration::from_millis(tick.load(Ordering::SeqCst)));
        (now_ms, clock)
    }

    fn seek(time_ms: i64, worker: Option<&str>) -> UiFocusHint {
        UiFocusHint::SeekVideo {
            time_ms,
            frame: None,
            label: "video.frame_at_time".to_owned(),
            worker: worker.map(str::to_owned),
            document: None,
        }
    }

    fn lines(ids: &[i64], worker: Option<&str>) -> UiFocusHint {
        UiFocusHint::HighlightLines {
            line_ids: ids.to_vec(),
            scroll_to: ids.first().copied(),
            label: "lines.get".to_owned(),
            worker: worker.map(str::to_owned),
            document: None,
        }
    }

    #[test]
    fn parses_all_ui_focus_hint_variants_from_wire_notifications() {
        let cases = [
            (
                json!({
                    "sessionId": "s1",
                    "hint": { "kind": "seekVideo", "timeMs": 12500, "label": "video.frame_at_time" }
                }),
                UiFocusHint::SeekVideo {
                    time_ms: 12500,
                    frame: None,
                    label: "video.frame_at_time".to_owned(),
                    worker: None,
                    document: None,
                },
            ),
            (
                json!({
                    "sessionId": "s1",
                    "hint": { "kind": "seekVideo", "timeMs": 0, "frame": 240, "label": "video.frame" }
                }),
                UiFocusHint::SeekVideo {
                    time_ms: 0,
                    frame: Some(240),
                    label: "video.frame".to_owned(),
                    worker: None,
                    document: None,
                },
            ),
            (
                json!({
                    "sessionId": "s2",
                    "hint": {
                        "kind": "highlightLines",
                        "lineIds": [10, 11],
                        "scrollTo": 10,
                        "label": "lines.get",
                        "worker": "typesetter-1",
                        "document": 3
                    }
                }),
                UiFocusHint::HighlightLines {
                    line_ids: vec![10, 11],
                    scroll_to: Some(10),
                    label: "lines.get".to_owned(),
                    worker: Some("typesetter-1".to_owned()),
                    document: Some(3),
                },
            ),
            (
                json!({
                    "hint": { "kind": "focusAudioRange", "startMs": 500, "endMs": 2100, "label": "audio.peaks" }
                }),
                UiFocusHint::FocusAudioRange {
                    start_ms: 500,
                    end_ms: 2100,
                    label: "audio.peaks".to_owned(),
                    worker: None,
                    document: None,
                },
            ),
            (
                json!({
                    "hint": { "kind": "focusNodeGraph", "graphId": "SignFX", "nodeId": "blur-1", "label": "effects.edit" }
                }),
                UiFocusHint::FocusNodeGraph {
                    graph_id: "SignFX".to_owned(),
                    node_id: Some("blur-1".to_owned()),
                    label: "effects.edit".to_owned(),
                    worker: None,
                    document: None,
                },
            ),
            (
                json!({
                    "hint": { "kind": "focusStyle", "styleName": "OP_Sign", "label": "styles.list" }
                }),
                UiFocusHint::FocusStyle {
                    style_name: "OP_Sign".to_owned(),
                    label: "styles.list".to_owned(),
                    worker: None,
                    document: None,
                },
            ),
        ];

        for (payload, expected) in cases {
            let (_, parsed) = UiFocusHint::parse_notification(&payload).expect("valid hint");
            assert_eq!(parsed, expected);
        }
    }

    #[test]
    fn enforces_four_hz_throttle_and_deduplicates_consecutive_hints() {
        let (now, clock) = fake_clock();
        let mut follow = FollowController::with_clock(clock);

        assert_eq!(follow.on_hint(seek(1000, None)), FollowOutcome::none());
        assert!(follow.toggle().mode_changed);

        let h1 = seek(1000, None);
        assert_eq!(
            follow.on_hint(h1.clone()).dispatch,
            Some(FollowDispatch::Focus(h1))
        );

        now.store(100, Ordering::SeqCst);
        assert_eq!(follow.on_hint(seek(2000, None)).dispatch, None);

        now.store(249, Ordering::SeqCst);
        assert_eq!(follow.on_hint(seek(2000, None)).dispatch, None);

        now.store(250, Ordering::SeqCst);
        let h2 = seek(2000, None);
        assert_eq!(
            follow.on_hint(h2.clone()).dispatch,
            Some(FollowDispatch::Focus(h2.clone()))
        );

        now.store(1000, Ordering::SeqCst);
        assert_eq!(follow.on_hint(h2).dispatch, None);
    }

    #[test]
    fn filters_by_worker_and_auto_yields_on_manual_input_then_resumes() {
        let (now, clock) = fake_clock();
        let mut follow = FollowController::with_clock(clock);

        assert_eq!(follow.pause_by_user(), FollowOutcome::none());

        follow.toggle();
        assert_eq!(
            follow.on_hint(lines(&[5], Some("typesetter-1"))).dispatch,
            None
        );

        let coord = lines(&[1, 2], None);
        assert_eq!(
            follow.on_hint(coord.clone()).dispatch,
            Some(FollowDispatch::Focus(coord))
        );

        let switched = follow.follow_worker(Some("typesetter-1".to_owned()));
        assert!(switched.mode_changed);
        assert_eq!(switched.dispatch, Some(FollowDispatch::Clear));

        assert_eq!(follow.on_hint(lines(&[3], None)).dispatch, None);
        let w1 = lines(&[10, 11], Some("typesetter-1"));
        assert_eq!(
            follow.on_hint(w1.clone()).dispatch,
            Some(FollowDispatch::Focus(w1))
        );

        let paused = follow.pause_by_user();
        assert!(paused.mode_changed);
        assert_eq!(paused.dispatch, Some(FollowDispatch::Clear));
        assert!(follow.mode().is_paused());
        assert_eq!(follow.pause_by_user(), FollowOutcome::none());

        now.store(500, Ordering::SeqCst);
        let w2 = seek(42_000, Some("typesetter-1"));
        assert_eq!(follow.on_hint(w2.clone()), FollowOutcome::none());

        let resumed = follow.resume();
        assert!(resumed.mode_changed);
        assert_eq!(resumed.dispatch, Some(FollowDispatch::Focus(w2)));
        assert!(follow.mode().is_following());

        assert_eq!(follow.on_run_ended(), Some(FollowDispatch::Clear));
        assert_eq!(follow.on_run_ended(), None);
        assert!(follow.mode().is_following());
    }
}
