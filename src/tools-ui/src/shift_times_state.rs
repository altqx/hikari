use std::collections::HashMap;

use gpui::{App, AppContext as _, Context, Entity, Global, SharedString, Subscription};
use hikari_i18n::{FluentArgs, FluentValue};
use hikari_settings::{SettingsStorage as _, WindowId, find_setting, ids};
use hikari_shell::{
    LogSeverity, MediaSessionHandle, ProjectChanged, ProjectsHandle, SettingsChanged,
    SettingsEntity, SettingsHandle, WorkspaceHandle, log_notice, shown_lines,
};
use hikari_tools::shift_times::{
    ShiftContext, ShiftFailure, ShiftOutcome, ShiftProblem, ShiftTimesSettings, plan_shift,
    shift_times,
};
use hikari_tools::{ShiftPreview, ShiftSettingsSource, ShiftTimesState, ShiftTool};

use crate::shift_times_panel::{build_shift_timebase, has_shift_timebase};

pub(crate) struct StoredSettings<'a>(pub &'a SettingsEntity);

impl ShiftSettingsSource for StoredSettings<'_> {
    fn integer(&self, id: &str) -> i64 {
        self.0.integer(id, WindowId(0))
    }

    fn text(&self, id: &str) -> String {
        self.0.text(id, WindowId(0))
    }

    fn list(&self, id: &str) -> Vec<String> {
        self.0.list(id, WindowId(0))
    }

    fn stored(&self, id: &str) -> bool {
        find_setting(id).is_some_and(|def| self.0.hub().user().read(def).is_some())
    }
}

/// One shell window's Shift times and Timing postprocessor values and presets, kept in the
/// user's settings and the window's Project.
pub struct ShiftTimesStateEntity {
    window: WindowId,
    settings: Entity<SettingsEntity>,
    state: ShiftTimesState,
    _subs: Vec<Subscription>,
}

#[derive(Default)]
struct ShiftTimesStates(HashMap<WindowId, Entity<ShiftTimesStateEntity>>);

impl Global for ShiftTimesStates {}

/// The state `window`'s panels and hotkeys share; `None` before the settings are installed.
pub fn shift_times_state(window: WindowId, cx: &mut App) -> Option<Entity<ShiftTimesStateEntity>> {
    if let Some(state) = cx
        .try_global::<ShiftTimesStates>()
        .and_then(|s| s.0.get(&window))
    {
        return Some(state.clone());
    }
    let settings = cx.try_global::<SettingsHandle>()?.0.clone();
    let state = cx.new(|cx| ShiftTimesStateEntity::new(window, settings, cx));
    cx.default_global::<ShiftTimesStates>()
        .0
        .insert(window, state.clone());
    Some(state)
}

/// Applies the Timing postprocessor preset the user chose for the Timing layout, if any, in `window`.
pub fn apply_timing_layout_preset(window: WindowId, cx: &mut App) {
    if let Some(state) = shift_times_state(window, cx) {
        let name = state.read(cx).state().timing_preset().to_owned();
        if !name.is_empty() {
            state.update(cx, |state, cx| {
                state.change(cx, |state| {
                    state.apply_preset(ShiftTool::Postprocessor, &name, None)
                });
            });
        }
    }
}

impl ShiftTimesStateEntity {
    fn new(window: WindowId, settings: Entity<SettingsEntity>, cx: &mut Context<Self>) -> Self {
        let mut subs = vec![cx.subscribe(&settings, |this, _, _: &SettingsChanged, cx| {
            this.reload(cx)
        })];
        if let Some(projects) = cx.try_global::<ProjectsHandle>().map(|h| h.0.clone()) {
            subs.push(
                cx.subscribe(&projects, |this, _, event: &ProjectChanged, cx| {
                    if event.window == this.window && this.follow_project(cx) {
                        cx.notify();
                    }
                }),
            );
        }
        let state = ShiftTimesState::load(&StoredSettings(settings.read(cx)));
        let mut this = Self {
            window,
            settings,
            state,
            _subs: subs,
        };
        this.follow_project(cx);
        if this.state.converted_profiles() {
            this.save(cx);
            this.settings
                .update(cx, |s, cx| s.reset(ids::SHIFT_TIMES_PROFILES, cx));
        }
        this
    }

    pub fn state(&self) -> &ShiftTimesState {
        &self.state
    }

    /// Changes the state and saves it.
    pub fn change<R>(
        &mut self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut ShiftTimesState) -> R,
    ) -> R {
        let result = change(&mut self.state);
        self.save(cx);
        cx.notify();
        result
    }

    /// The values a run of `tool` uses.
    pub fn run_settings(&self, tool: ShiftTool, cx: &App) -> ShiftTimesSettings {
        ShiftTimesSettings {
            time_per_character: self
                .settings
                .read(cx)
                .integer(ids::CONVERT_TIME_PER_CHARACTER, self.window)
                as i32,
            ..self.state.run_settings(tool)
        }
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        if !self.state.save_project() {
            let title = text("time-shift-shift-times", cx);
            let mut args = FluentArgs::new();
            args.set("arg1", FluentValue::from("presets.toml"));
            let reason = crate::with_app_i18n(cx, |i18n| {
                i18n.format("documents-could-not-be-saved-d32f0e79", &args)
            });
            log_notice(cx, LogSeverity::Error, title, reason);
        }
        let stored_options =
            StoredSettings(self.settings.read(cx)).integer(ids::SHIFT_TIMES_OPTIONS);
        let mut updates = self.state.setting_updates(stored_options);
        updates.extend(self.state.preset_updates());
        let _ = self
            .settings
            .update(cx, |settings, cx| settings.apply_batch(updates, cx));
    }

    fn follow_project(&mut self, cx: &App) -> bool {
        let root = cx
            .try_global::<ProjectsHandle>()
            .and_then(|p| p.0.read(cx).root(self.window).map(ToOwned::to_owned))
            .unwrap_or_default();
        self.state.set_project_root(&root)
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        let stored = ShiftTimesState::load(&StoredSettings(self.settings.read(cx)));
        if stored.setting_updates(0) == self.state.setting_updates(0)
            && stored.preset_updates() == self.state.preset_updates()
        {
            return;
        }
        self.state = stored;
        self.follow_project(cx);
        cx.notify();
    }
}

#[derive(Default)]
pub(crate) struct AudioMarks(HashMap<WindowId, i32>);

impl Global for AudioMarks {}

/// The mark of `window`'s Audio panel in milliseconds.
pub(crate) fn audio_mark(window: WindowId, cx: &App) -> Option<i32> {
    cx.try_global::<AudioMarks>()?.0.get(&window).copied()
}

/// Tells `window`'s Shift times where the mark of its Audio panel is now.
pub fn set_audio_mark(window: WindowId, mark: Option<i32>, cx: &mut App) {
    if audio_mark(window, cx) == mark {
        return;
    }
    let marks = &mut cx.default_global::<AudioMarks>().0;
    match mark {
        Some(mark) => marks.insert(window, mark),
        None => marks.remove(&window),
    };
}

/// Where a run of Shift times moves the active line to, when it moves to the video or the mark.
pub fn shift_target(window: WindowId, cx: &mut App) -> Option<i32> {
    let settings = run_settings(ShiftTool::Shift, window, cx);
    with_shift_context(window, cx, |context, _| {
        if settings.move_to_video_time && context.video_frame.is_some() {
            if settings.from_start_time {
                context.video_frame_start_ms
            } else {
                context.video_frame_end_ms
            }
        } else if settings.move_to_audio_time {
            context.audio_mark_ms
        } else {
            None
        }
    })
}

pub fn has_exact_timebase(cx: &App) -> bool {
    cx.try_global::<MediaSessionHandle>()
        .is_some_and(|m| has_shift_timebase(m.0.read(cx)))
}

pub fn has_keyframes(cx: &App) -> bool {
    cx.try_global::<MediaSessionHandle>()
        .is_some_and(|m| !m.0.read(cx).timeline().keyframes().is_empty())
}

fn with_shift_context<R>(
    window: WindowId,
    cx: &mut App,
    run: impl FnOnce(&ShiftContext<'_>, &mut App) -> R,
) -> R {
    let media = cx.try_global::<MediaSessionHandle>().map(|h| h.0.clone());
    let (timebase, keyframes, video_frame) = match media {
        Some(media) => {
            let media = media.read(cx);
            (
                build_shift_timebase(Some(media)),
                media.timeline().keyframes().to_vec(),
                media.current_frame().map(|f| f as i32),
            )
        }
        None => (None, Vec::new(), None),
    };
    let frame_time = |of: fn(&hikari_tools::LegacyTimebase, i32) -> i32| {
        Some(of(timebase.as_ref()?, video_frame?))
    };
    let context = ShiftContext {
        timebase: timebase.as_ref(),
        video_frame,
        video_frame_start_ms: frame_time(|t, f| t.start_time_for(f)),
        video_frame_end_ms: frame_time(|t, f| t.end_time_for(f)),
        audio_mark_ms: audio_mark(window, cx),
        keyframes: &keyframes,
    };
    run(&context, cx)
}

fn text(key: &str, cx: &App) -> SharedString {
    crate::with_app_i18n(cx, |rt| rt.get(key).into_owned().into())
}

fn failure_text(failure: ShiftFailure, cx: &App) -> SharedString {
    let key = match failure {
        ShiftFailure::Problem(ShiftProblem::NoStylesChosen) => {
            "time-shift-no-styles-selected-for-time"
        }
        ShiftFailure::Problem(ShiftProblem::NoLinesSelected) => {
            "time-shift-no-lines-selected-for-shifting"
        }
        ShiftFailure::Problem(ShiftProblem::NoExactTimebase) => "time-shift-needs-a-video",
        ShiftFailure::Refusal(_) => "time-shift-the-times-could-not-be",
    };
    text(key, cx)
}

/// What a run of `tool` on the active document would change, or the reason it can't run.
pub fn preview_shift(
    tool: ShiftTool,
    window: WindowId,
    cx: &mut App,
) -> Result<ShiftPreview, SharedString> {
    let Some(session) = active_session(cx) else {
        return Err(text("time-shift-no-document-open", cx));
    };
    let settings = run_settings(tool, window, cx);
    let shown = shown_lines(cx);
    let visible = |id| shown.as_ref().is_none_or(|lines| lines.contains(&id));
    with_shift_context(window, cx, |context, cx| {
        let session = session.read(cx).session();
        plan_shift(session, &settings, context, Some(&visible))
            .map(|plan| ShiftPreview::new(session, &plan))
            .map_err(|failure| failure_text(failure, cx))
    })
}

/// Runs `tool` on the active document's shown lines as one undo step, or not at all when no line
/// would change.
pub fn run_shift(
    tool: ShiftTool,
    window: WindowId,
    cx: &mut App,
) -> Result<ShiftOutcome, SharedString> {
    let Some(session) = active_session(cx) else {
        return Err(text("time-shift-no-document-open", cx));
    };
    let settings = run_settings(tool, window, cx);
    let step = text(
        match tool {
            ShiftTool::Shift => "time-shift-shift-times",
            ShiftTool::Postprocessor => "time-shift-timing-postprocessor",
        },
        cx,
    );
    let shown = shown_lines(cx);
    let visible = |id| shown.as_ref().is_none_or(|lines| lines.contains(&id));
    let outcome = with_shift_context(window, cx, |context, cx| {
        let plan = plan_shift(
            session.read(cx).session(),
            &settings,
            context,
            Some(&visible),
        );
        if plan.is_ok_and(|plan| !plan.lines.iter().any(|line| line.changed())) {
            return Ok(ShiftOutcome::default());
        }
        session.update(cx, |document, cx| {
            document.update_session(cx, |session| {
                shift_times(session, &settings, context, Some(&visible), step.as_bytes())
            })
        })
    })
    .map_err(|failure| failure_text(failure, cx))?;
    let skipped = [
        (
            outcome.end_correction_skipped,
            "time-shift-video-was-not-loaded-using",
        ),
        (
            outcome.centering_skipped,
            "time-shift-times-were-not-centred-within",
        ),
    ];
    for (_, key) in skipped.into_iter().filter(|(skipped, _)| *skipped) {
        let title = text("time-shift-shift-times", cx);
        let reason = text(key, cx);
        log_notice(cx, LogSeverity::Warning, title, reason);
    }
    Ok(outcome)
}

fn run_settings(tool: ShiftTool, window: WindowId, cx: &mut App) -> ShiftTimesSettings {
    shift_times_state(window, cx)
        .map(|state| state.read(cx).run_settings(tool, cx))
        .unwrap_or_default()
}

fn active_session(cx: &App) -> Option<Entity<hikari_shell::DocumentSessionEntity>> {
    cx.try_global::<WorkspaceHandle>()?
        .0
        .read(cx)
        .active_session_entity()
}
