use gpui::{
    App, AppContext as _, BorrowAppContext as _, Context, Entity, EventEmitter, FocusHandle,
    Focusable, Global, IntoElement, ParentElement as _, Render, SharedString, Styled as _, Window,
    div, px, size,
};
use hikari_dock::{
    BasePanel, DockPanelEntry, DockPlacement, Panel, PanelEvent, PanelInfo, PanelState,
};
use hikari_settings::WindowId;
use hikari_shell::{
    I18nEntity, MediaSessionEntity, MediaSessionHandle, PanelDescriptor, PanelRegistration,
    SettingsEntity, SettingsHandle, WorkspaceEntity, WorkspaceHandle, active_theme, colour_to_rgba,
};
use hikari_tools::shift_times::{
    ShiftContext, ShiftOutcome, ShiftPlan, ShiftTimesSettings, apply_shift_profile, plan_shift,
    shift_profile_name, shift_profile_text, shift_times,
};
use hikari_tools::timebase::LegacyTimebase;
use serde_json::json;

pub const SHIFT_TIMES_PANEL_NAME: &str = "timing";
pub const SHIFT_TIMES_HOTKEY_COMMAND_ID: &str = "GLOBAL_SHIFT_TIMES";
pub const TIMING_POSTPROCESSOR_HOTKEY_COMMAND_ID: &str = "GLOBAL_TIMING_POSTPROCESSOR";
pub const SHOW_SHIFT_TIMES_COMMAND_ID: &str = "GLOBAL_SHOW_SHIFT_TIMES";
pub const SHOW_TIMING_POSTPROCESSOR_COMMAND_ID: &str = "GLOBAL_SHOW_TIMING_POSTPROCESSOR";

/// Shared Shift Times settings global used by both the Shift Times panel and the
/// `GLOBAL_SHIFT_TIMES` / `GLOBAL_TIMING_POSTPROCESSOR` hotkey handlers.
#[derive(Clone, Debug)]
pub struct ShiftTimesStateGlobal {
    pub settings: ShiftTimesSettings,
    pub active_shift_preset: String,
    pub active_postprocessor_preset: String,
    pub shift_presets: Vec<String>,
    pub postprocessor_presets: Vec<String>,
}

impl Default for ShiftTimesStateGlobal {
    fn default() -> Self {
        Self {
            settings: ShiftTimesSettings {
                time_ms: 2000,
                forward: false,
                ..ShiftTimesSettings::default()
            },
            active_shift_preset: String::new(),
            active_postprocessor_preset: String::new(),
            shift_presets: Vec::new(),
            postprocessor_presets: Vec::new(),
        }
    }
}

impl Global for ShiftTimesStateGlobal {}

impl ShiftTimesStateGlobal {
    pub fn shift_preset_names(&self) -> Vec<String> {
        self.shift_presets
            .iter()
            .map(|p| shift_profile_name(p).to_owned())
            .collect()
    }

    pub fn postprocessor_preset_names(&self) -> Vec<String> {
        self.postprocessor_presets
            .iter()
            .map(|p| shift_profile_name(p).to_owned())
            .collect()
    }

    pub fn preset_display_text(&self, postprocessor: bool) -> String {
        let active = if postprocessor {
            &self.active_postprocessor_preset
        } else {
            &self.active_shift_preset
        };
        if active.is_empty() {
            "Preset: last used".to_owned()
        } else {
            format!("Preset: {active}")
        }
    }

    pub fn save_preset(&mut self, postprocessor: bool, name: &str) -> bool {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return false;
        }
        let encoded = shift_profile_text(trimmed, &self.settings);
        let list = if postprocessor {
            &mut self.postprocessor_presets
        } else {
            &mut self.shift_presets
        };
        list.retain(|p| shift_profile_name(p) != trimmed);
        list.push(encoded);
        if postprocessor {
            self.active_postprocessor_preset = trimmed.to_owned();
        } else {
            self.active_shift_preset = trimmed.to_owned();
        }
        true
    }

    pub fn apply_preset(&mut self, postprocessor: bool, name: &str) -> bool {
        let list = if postprocessor {
            &self.postprocessor_presets
        } else {
            &self.shift_presets
        };
        let Some(encoded) = list.iter().find(|p| shift_profile_name(p) == name).cloned() else {
            return false;
        };
        self.settings = apply_shift_profile(&encoded, self.settings.clone());
        if postprocessor {
            self.active_postprocessor_preset = name.to_owned();
        } else {
            self.active_shift_preset = name.to_owned();
        }
        true
    }

    pub fn rename_preset(&mut self, postprocessor: bool, old: &str, new: &str) -> bool {
        let trimmed = new.trim();
        if trimmed.is_empty() {
            return false;
        }
        let list = if postprocessor {
            &mut self.postprocessor_presets
        } else {
            &mut self.shift_presets
        };
        let Some(pos) = list.iter().position(|p| shift_profile_name(p) == old) else {
            return false;
        };
        let loaded = apply_shift_profile(&list[pos], self.settings.clone());
        list[pos] = shift_profile_text(trimmed, &loaded);
        if postprocessor {
            if self.active_postprocessor_preset == old {
                self.active_postprocessor_preset = trimmed.to_owned();
            }
        } else if self.active_shift_preset == old {
            self.active_shift_preset = trimmed.to_owned();
        }
        true
    }

    pub fn delete_preset(&mut self, postprocessor: bool, name: &str) -> bool {
        let list = if postprocessor {
            &mut self.postprocessor_presets
        } else {
            &mut self.shift_presets
        };
        let before = list.len();
        list.retain(|p| shift_profile_name(p) != name);
        if list.len() == before {
            return false;
        }
        if postprocessor {
            if self.active_postprocessor_preset == name {
                self.active_postprocessor_preset.clear();
            }
        } else if self.active_shift_preset == name {
            self.active_shift_preset.clear();
        }
        true
    }
}

pub fn parse_ass_time_ms(text: &str) -> Option<i32> {
    let trimmed = text.trim();
    let mut parts = trimmed.split(':');
    let h: i64 = parts.next()?.parse().ok()?;
    let m: i64 = parts.next()?.parse().ok()?;
    let sec_part = parts.next()?;
    let (s_str, cs_str) = sec_part.split_once('.').unwrap_or((sec_part, "0"));
    let s: i64 = s_str.parse().ok()?;
    let cs: i64 = if cs_str.len() == 1 {
        cs_str.parse::<i64>().ok()? * 10
    } else {
        cs_str[..2.min(cs_str.len())].parse().ok()?
    };
    Some((((h * 60 + m) * 60 + s) * 1000 + cs * 10) as i32)
}

fn build_shift_timebase(media: Option<&MediaSessionEntity>) -> Option<LegacyTimebase> {
    let media = media?;
    let tl = media.timeline();
    if !tl.has_exact_timebase() {
        return None;
    }
    let count = tl.timecodes().frame_count();
    if count <= 0 {
        return None;
    }
    let (fps, pts): (f64, Vec<i32>) = match tl.frame_bounds_ms(0) {
        Some((s, e)) if e > s => {
            let fps = 1000.0 / (e - s) as f64;
            let mut pts = Vec::with_capacity(count as usize);
            for f in 0..count {
                pts.push(tl.ms_at_frame(f).unwrap_or(0) as i32);
            }
            (fps, pts)
        }
        _ => return None,
    };
    Some(LegacyTimebase::new(pts, fps))
}

/// Runs Shift Times or Timing Postprocessor directly on the active document using the
/// current [`ShiftTimesStateGlobal`] and `convert.timePerCharacter` setting.
pub fn run_shift_command(postprocessor: bool, cx: &mut App) -> Result<ShiftOutcome, String> {
    let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) else {
        return Err("No workspace available.".to_owned());
    };
    let Some(session_entity) = ws.read(cx).active_session_entity() else {
        return Err("No open subtitle file.".to_owned());
    };
    let mut settings = cx
        .try_global::<ShiftTimesStateGlobal>()
        .map(|g| g.settings.clone())
        .unwrap_or_default();
    if let Some(store) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
        settings.time_per_character = store
            .read(cx)
            .integer("convert.timePerCharacter", WindowId(0))
            as i32;
    }
    if !postprocessor {
        settings.postprocessor = 0;
    } else if settings.postprocessor == 0 {
        return Ok(ShiftOutcome::default());
    }

    let media_handle = cx.try_global::<MediaSessionHandle>().map(|h| h.0.clone());
    let (timebase, keyframes, video_frame) = match media_handle.as_ref() {
        Some(handle) => {
            let m = handle.read(cx);
            let tb = build_shift_timebase(Some(m));
            let kf = m.timeline().keyframes().to_vec();
            let vf = m.current_frame().map(|f| f as i32);
            (tb, kf, vf)
        }
        None => (None, Vec::new(), None),
    };
    let video_start_ms = timebase
        .as_ref()
        .and_then(|tb| video_frame.map(|f| tb.start_time_for(f)));
    let video_end_ms = timebase
        .as_ref()
        .and_then(|tb| video_frame.map(|f| tb.end_time_for(f)));

    let step_name: &[u8] = if postprocessor {
        b"Timing postprocessor"
    } else {
        b"Shift times"
    };
    let ctx = ShiftContext {
        timebase: timebase.as_ref(),
        video_frame,
        video_frame_start_ms: video_start_ms,
        video_frame_end_ms: video_end_ms,
        audio_mark_ms: None,
        keyframes: &keyframes,
    };

    session_entity
        .update(cx, |ent, cx| {
            ent.update_session(cx, |session| {
                shift_times(session, &settings, &ctx, None, step_name)
            })
        })
        .map_err(|e| format!("{e:?}"))
}

/// Interactive L3 GPUI Shift Times & Timing Postprocessor panel.
pub struct ShiftTimesPanelView {
    focus_handle: FocusHandle,
    workspace: Entity<WorkspaceEntity>,
    settings: Entity<SettingsEntity>,
    i18n: Entity<I18nEntity>,
    media: Option<Entity<MediaSessionEntity>>,
    postprocessor_mode: bool,
    open: bool,
}

impl EventEmitter<PanelEvent> for ShiftTimesPanelView {}

impl Focusable for ShiftTimesPanelView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl ShiftTimesPanelView {
    pub fn new(
        workspace: Entity<WorkspaceEntity>,
        settings: Entity<SettingsEntity>,
        i18n: Entity<I18nEntity>,
        media: Option<Entity<MediaSessionEntity>>,
        cx: &mut Context<Self>,
    ) -> Self {
        if !cx.has_global::<ShiftTimesStateGlobal>() {
            cx.set_global(ShiftTimesStateGlobal::default());
        }
        Self {
            focus_handle: cx.focus_handle(),
            workspace,
            settings,
            i18n,
            media,
            postprocessor_mode: false,
            open: false,
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn open_shift(&mut self, cx: &mut Context<Self>) {
        self.postprocessor_mode = false;
        self.open = true;
        cx.notify();
    }

    pub fn open_postprocessor(&mut self, cx: &mut Context<Self>) {
        self.postprocessor_mode = true;
        self.open = true;
        cx.notify();
    }

    pub fn shift_settings<'a>(&self, cx: &'a App) -> &'a ShiftTimesSettings {
        &cx.global::<ShiftTimesStateGlobal>().settings
    }

    pub fn update_shift_settings(
        &mut self,
        f: impl FnOnce(&mut ShiftTimesSettings),
        cx: &mut Context<Self>,
    ) {
        cx.update_global::<ShiftTimesStateGlobal, _>(|state, _| {
            f(&mut state.settings);
            state.active_shift_preset.clear();
        });
        cx.notify();
    }

    pub fn set_time_text(&mut self, text: &str, cx: &mut Context<Self>) -> bool {
        let Some(ms) = parse_ass_time_ms(text) else {
            return false;
        };
        self.update_shift_settings(|s| s.time_ms = ms, cx);
        true
    }

    pub fn video_target_enabled(&self, cx: &App) -> bool {
        let Some(media) = &self.media else {
            return false;
        };
        build_shift_timebase(Some(media.read(cx))).is_some()
    }

    pub fn video_target_label(&self, cx: &App) -> Option<String> {
        let state = cx.global::<ShiftTimesStateGlobal>();
        if !state.settings.move_to_video_time {
            return None;
        }
        let media = self.media.as_ref()?;
        let tb = build_shift_timebase(Some(media.read(cx)))?;
        let frame = media.read(cx).current_frame().unwrap_or(0) as i32;
        let ms = tb.start_time_for(frame);
        Some(format!("To the video at {ms} ms"))
    }

    pub fn preview_plan(&self, cx: &App) -> Option<ShiftPlan> {
        let session_entity = self.workspace.read(cx).active_session_entity()?;
        let mut settings = cx.global::<ShiftTimesStateGlobal>().settings.clone();
        settings.time_per_character =
            self.settings
                .read(cx)
                .integer("convert.timePerCharacter", WindowId(0)) as i32;
        if !self.postprocessor_mode {
            settings.postprocessor = 0;
        }
        let (timebase, keyframes, video_frame) = match self.media.as_ref() {
            Some(handle) => {
                let m = handle.read(cx);
                let tb = build_shift_timebase(Some(m));
                let kf = m.timeline().keyframes().to_vec();
                let vf = m.current_frame().map(|f| f as i32);
                (tb, kf, vf)
            }
            None => (None, Vec::new(), None),
        };
        let video_start_ms = timebase
            .as_ref()
            .and_then(|tb| video_frame.map(|f| tb.start_time_for(f)));
        let video_end_ms = timebase
            .as_ref()
            .and_then(|tb| video_frame.map(|f| tb.end_time_for(f)));
        let ctx = ShiftContext {
            timebase: timebase.as_ref(),
            video_frame,
            video_frame_start_ms: video_start_ms,
            video_frame_end_ms: video_end_ms,
            audio_mark_ms: None,
            keyframes: &keyframes,
        };
        plan_shift(session_entity.read(cx).session(), &settings, &ctx, None).ok()
    }

    pub fn preview_status_text(&self, cx: &App) -> String {
        match self.preview_plan(cx) {
            Some(plan) => {
                let changed = plan.lines.iter().filter(|l| l.changed()).count();
                format!("Changes {changed} line(s)")
            }
            None => String::new(),
        }
    }

    pub fn apply_button_text(&self, cx: &App) -> String {
        if self.postprocessor_mode {
            "Apply".to_owned()
        } else {
            match self.preview_plan(cx) {
                Some(plan) => {
                    let changed = plan.lines.iter().filter(|l| l.changed()).count();
                    format!("Shift {changed} line(s)")
                }
                None => "Shift".to_owned(),
            }
        }
    }

    pub fn apply(&mut self, cx: &mut Context<Self>) -> Result<ShiftOutcome, String> {
        let res = run_shift_command(self.postprocessor_mode, cx);
        cx.notify();
        res
    }
}

impl BasePanel for ShiftTimesPanelView {
    fn panel_name(&self) -> &'static str {
        SHIFT_TIMES_PANEL_NAME
    }

    fn dump(&self, _: &App) -> PanelState {
        let mut state = PanelState::new(SHIFT_TIMES_PANEL_NAME);
        state.info = PanelInfo::panel(json!({
            "postprocessor": self.postprocessor_mode,
        }));
        state
    }
}

impl Panel for ShiftTimesPanelView {
    fn title(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        SharedString::from(
            self.i18n
                .read(cx)
                .get("main-window-shift-times")
                .into_owned(),
        )
    }
}

impl Render for ShiftTimesPanelView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = active_theme(cx).roles;
        div()
            .flex()
            .flex_col()
            .size_full()
            .p(px(8.0))
            .gap(px(6.0))
            .bg(colour_to_rgba(roles.background()))
            .text_color(colour_to_rgba(roles.text()))
            .child(div().child(self.preview_status_text(cx)))
            .child(div().child(self.apply_button_text(cx)))
    }
}

pub struct ShiftTimesPanelRegistration;

impl PanelRegistration for ShiftTimesPanelRegistration {
    fn descriptor(&self) -> PanelDescriptor {
        PanelDescriptor {
            icon: Some("shift-times".into()),
            preferred_placement: DockPlacement::Right,
            minimum_body_hint: size(px(280.0), px(220.0)),
            toggle_command: Some(SHOW_SHIFT_TIMES_COMMAND_ID.into()),
            ..PanelDescriptor::new(SHIFT_TIMES_PANEL_NAME, "main-window-shift-times")
        }
    }

    fn build_entry(
        &self,
        i18n: &Entity<I18nEntity>,
        _window: &mut Window,
        cx: &mut App,
    ) -> DockPanelEntry {
        let workspace = cx.global::<WorkspaceHandle>().0.clone();
        let settings = cx.global::<SettingsHandle>().0.clone();
        let media = cx.try_global::<MediaSessionHandle>().map(|h| h.0.clone());
        let meta = self.descriptor().to_dock_meta(i18n.read(cx).runtime());
        let entity =
            cx.new(|cx| ShiftTimesPanelView::new(workspace, settings, i18n.clone(), media, cx));
        DockPanelEntry::new(meta, entity)
    }
}
