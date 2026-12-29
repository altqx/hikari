use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::Arc;

use gpui::{App, Entity};
use hikari_document::{Command, CommandRefusal, DocumentSession, InvalidCommitPolicy, Selection};
use hikari_hss_generate::{kept_gradients, motion_shift, set_gradient};
use hikari_hss_session::HssBinding;
use hikari_motion_data::FrameTimes;
use hikari_seams::{FontEnvironment, TextMeasurePort};
use hikari_settings::{SettingValue, WindowId, ids};
use hikari_shell::{
    DocumentSessionEntity, LineSpan, LineText, LogSeverity, PreviewSource, ServiceRegistryGlobal,
    SettingsHandle, VideoChange, WorkspaceHandle, active_theme, generated_lines, hide_from_video,
    line_selection, log_notice, media_session_in, picture_shows_generated_lines, select_in_line,
    show_on_video, unseen_generated_sources,
};
use hikari_subtitle::{Line, LineId, SharedLine, SubtitleFormat};
use hikari_visual_tools::{
    AllTagsSetting, BatchPicker, Family, Gesture, GradientRefusal, GradientSpec, HandleColours,
    KeptGradient, LegacyTimebase, PointF, PointerShape, PreviewLines, ShapePreset, ToolNotice,
    VideoView, VisualHost, VisualTool as LogicVisualTool, family_info,
};

use crate::grid_lines::{ShownLines, filter_ignored_in_actions};
use crate::motion_window::motion_times;
use crate::paint::LabelFont;
use crate::preset_lists::PresetList;
use crate::views::{family_tooltip_ftl, notice_text, translate};

pub(crate) fn line_texts(texts: Vec<(LineId, Vec<u8>)>) -> VideoChange {
    Rc::new(move |document, _| {
        let mut changed = document.clone();
        for (id, text) in &texts {
            if let Some(line) = document.line(*id) {
                let mut line: Line = (**line).clone();
                line.text.clone_from(text);
                let _ = changed.replace_line(SharedLine::new(line));
            }
        }
        changed
    })
}

pub(crate) struct VisualHostState {
    pub shell: WindowId,
    pub family: Family,
    pub view: VideoView,
    /// How far the picture shows the active Line from its own place, in script pixels. A gesture keeps it.
    pub motion: PointF,
    pub gesture: Option<Gesture>,
    pub committed_revision: Option<u64>,
    pub picker: BatchPicker,
    pub pointer_shape: PointerShape,
    pub handle_colours: HandleColours,
    pub timebase: LegacyTimebase,
    pub timeline_generation: u64,
    frame_times: OnceCell<Option<FrameTimes>>,
    pub video_time_ms: i64,
    pub has_video: bool,
    pub playing: bool,
    pub fonts: FontEnvironment,
    pub dirty_overlay: bool,
    pub dirty_preview: bool,
    pub preview_active: bool,
    preview_lines: Rc<RefCell<PreviewLines>>,
    pub bells: u64,
    pub pending_notices: Vec<ToolNotice>,
    pub freehand_smoothing: BTreeMap<Family, i32>,
    pub shape_presets: PresetList<ShapePreset>,
    pub all_tags_settings: PresetList<AllTagsSetting>,
    pub ignore_filtered: bool,
    pub handle_scale: f32,
    pub warnings_off: bool,
    pub blocked_refusal: Option<CommandRefusal>,
}

impl VisualHostState {
    pub fn new(shell: WindowId) -> Self {
        Self {
            shell,
            family: Family::Crosshair,
            view: VideoView::default(),
            motion: PointF::default(),
            gesture: None,
            committed_revision: None,
            picker: BatchPicker::default(),
            pointer_shape: PointerShape::Arrow,
            handle_colours: HandleColours::default(),
            timebase: LegacyTimebase::default(),
            timeline_generation: 0,
            frame_times: OnceCell::new(),
            video_time_ms: 0,
            has_video: false,
            playing: false,
            fonts: FontEnvironment::default(),
            dirty_overlay: true,
            dirty_preview: false,
            preview_active: false,
            preview_lines: Rc::default(),
            bells: 0,
            pending_notices: Vec::new(),
            freehand_smoothing: BTreeMap::new(),
            shape_presets: PresetList::default(),
            all_tags_settings: PresetList::default(),
            ignore_filtered: false,
            handle_scale: 1.0,
            warnings_off: false,
            blocked_refusal: None,
        }
    }
}

fn colour_to_argb(c: hikari_theme::Colour) -> u32 {
    ((u32::from(c.a())) << 24)
        | ((u32::from(c.r())) << 16)
        | ((u32::from(c.g())) << 8)
        | u32::from(c.b())
}

pub(crate) fn session_entity(shell: WindowId, cx: &App) -> Option<Entity<DocumentSessionEntity>> {
    cx.try_global::<WorkspaceHandle>()?
        .0
        .read(cx)
        .active_session_in(shell)
}

pub(crate) fn commit_typed_text(shell: WindowId, cx: &mut App) {
    if let Some(entity) = editable_session_entity(shell, cx) {
        entity.update(cx, |doc, dcx| doc.commit_draft(dcx));
    }
}

pub(crate) fn editable_session_entity(
    shell: WindowId,
    cx: &App,
) -> Option<Entity<DocumentSessionEntity>> {
    let entity = session_entity(shell, cx)?;
    let session = entity.read(cx).session();
    if session.is_protected() || session.is_read_only() {
        return None;
    }
    Some(entity)
}

pub(crate) fn session_format(shell: WindowId, cx: &App) -> Option<SubtitleFormat> {
    let entity = editable_session_entity(shell, cx)?;
    Some(entity.read(cx).document().parts().format)
}

pub(crate) fn session_supports_visual_tools(shell: WindowId, cx: &App) -> bool {
    session_format(shell, cx) == Some(SubtitleFormat::Ass)
}

impl VisualHostState {
    pub fn sync_from_app(&mut self, cx: &App) {
        self.ignore_filtered = filter_ignored_in_actions(cx);
        let theme = active_theme(cx);
        let handles = theme.content.visual_tools;
        self.handle_colours = HandleColours {
            fill: colour_to_argb(handles.handle),
            selected_fill: colour_to_argb(handles.handle_selected),
            border: colour_to_argb(handles.handle_border),
        };

        let media = media_session_in(self.shell, cx);
        self.has_video = false;
        self.playing = false;
        if let Some(media) = media.as_ref().map(|media| media.read(cx)) {
            self.video_time_ms = media.clock().anchor_ms();
            self.has_video = media.timeline().video().is_some();
            self.playing = media.is_playing();
            let generation = media.timeline().generation();
            if generation != self.timeline_generation {
                self.timebase = LegacyTimebase::from_timecodes(media.timeline().timecodes());
                self.timeline_generation = generation;
                self.frame_times.take();
            }
            if self.fonts.generation != media.font_environment().generation {
                self.fonts = media.font_environment().clone();
            }
        }

        if let Some(settings_handle) = cx.try_global::<SettingsHandle>() {
            let settings = settings_handle.0.read(cx);
            let win = WindowId(0);
            self.handle_scale =
                (settings.integer(ids::VIDEO_HANDLE_SIZE, win).clamp(50, 400) as f32) / 100.0;
            self.freehand_smoothing.insert(
                Family::VectorClip,
                settings
                    .integer(ids::VIDEO_VECTOR_CLIP_SMOOTHING, win)
                    .clamp(0, 100) as i32,
            );
            self.freehand_smoothing.insert(
                Family::Drawing,
                settings
                    .integer(ids::VIDEO_DRAWING_SMOOTHING, win)
                    .clamp(0, 100) as i32,
            );
        }

        if self.gesture.is_none() {
            let active = session_entity(self.shell, cx)
                .and_then(|session| session.read(cx).session().selection().active);
            self.motion = active.map_or_else(PointF::default, |line| self.motion_of(line, cx));
        }
    }

    fn motion_of(&self, line: LineId, cx: &App) -> PointF {
        let motion = || {
            let turns = matches!(self.family, Family::RotationZ | Family::RotationXY);
            if !turns && !matches!(self.family, Family::Position | Family::Move | Family::Scale) {
                return None;
            }
            let workspace = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
            let id = workspace.active_in(self.shell)?;
            let made = generated_lines(id, cx).filter(|_| picture_shows_generated_lines(id, cx))?;
            let session = workspace.session(id, cx)?;
            let document = session.document();
            let source = HssBinding::of(document)?.hss_id(line)?;
            if !made.is_replaced(&source) || unseen_generated_sources(id, cx).contains(&source) {
                return None;
            }
            let draft = session.draft_record().filter(|draft| draft.id == line);
            let line = draft.as_ref().or(document.line(line).map(|line| &**line))?;
            if turns && line.text.windows(5).any(|tag| tag == b"\\org(") {
                return None;
            }
            let times = self
                .frame_times
                .get_or_init(|| motion_times(self.shell, cx));
            motion_shift(document, line, times.as_ref()?, self.video_time_ms)
        };
        motion().map_or_else(PointF::default, |[x, y]| PointF::new(x as f32, y as f32))
    }
}

pub(crate) fn smoothing_setting_id(family: Family) -> Option<&'static str> {
    match family {
        Family::Drawing => Some(ids::VIDEO_DRAWING_SMOOTHING),
        Family::VectorClip => Some(ids::VIDEO_VECTOR_CLIP_SMOOTHING),
        _ => None,
    }
}

pub(crate) struct VisualHostBridge<'a> {
    pub state: &'a mut VisualHostState,
    view: VideoView,
    session_entity: Option<Entity<DocumentSessionEntity>>,
    text_measure: Option<Arc<dyn TextMeasurePort>>,
    shown: OnceCell<ShownLines>,
    cx: &'a mut App,
}

impl<'a> VisualHostBridge<'a> {
    pub fn new(state: &'a mut VisualHostState, cx: &'a mut App) -> Self {
        state.sync_from_app(cx);
        let session_entity = editable_session_entity(state.shell, cx);
        let text_measure = cx
            .try_global::<ServiceRegistryGlobal>()
            .map(|reg| Arc::clone(reg.text_measure()))
            .filter(|tm| !tm.is_noop());
        Self {
            view: state.view.moved_by(state.motion),
            state,
            session_entity,
            text_measure,
            shown: OnceCell::new(),
            cx,
        }
    }

    fn post_notices(&mut self, family: Family) {
        for notice in std::mem::take(&mut self.state.pending_notices) {
            let title = translate(self.cx, family_tooltip_ftl(family));
            let text = notice_text(&notice, self.cx);
            log_notice(self.cx, LogSeverity::Warning, title.to_string(), text);
        }
    }

    pub fn flush_preview(&mut self, tool: Option<&dyn LogicVisualTool>) {
        if let Some(tool) = tool {
            self.post_notices(tool.family());
        }
        let extra_lines: Vec<Line> = tool.map(|t| t.preview_lines(self)).unwrap_or_default();
        let hidden_lines: BTreeSet<LineId> = tool
            .map(|t| t.hidden_lines(self).into_iter().collect())
            .unwrap_or_default();
        let has_tool_preview = !extra_lines.is_empty() || !hidden_lines.is_empty();
        if !self.state.dirty_preview && !has_tool_preview && !self.state.preview_active {
            return;
        }
        self.state.dirty_preview = false;
        let source = PreviewSource::VisualTool(self.state.shell);
        let gesture = self
            .state
            .gesture
            .as_ref()
            .filter(|gesture| gesture.has_changes())
            .cloned();
        let session = self
            .session_entity
            .clone()
            .filter(|_| gesture.is_some() || has_tool_preview);
        let Some(session) = session else {
            if std::mem::take(&mut self.state.preview_active) {
                self.state.preview_lines.take();
                hide_from_video(source, self.cx);
            }
            return;
        };
        self.state.preview_active = true;
        let (time_ms, playing) = (self.state.video_time_ms, self.state.playing);
        let kept = Rc::clone(&self.state.preview_lines);
        let change: VideoChange = Rc::new(move |document, _| {
            let mut shown = match &gesture {
                Some(gesture) => {
                    gesture.preview(document, time_ms, playing, &mut kept.borrow_mut())
                }
                None => document.clone(),
            };
            if !hidden_lines.is_empty() {
                shown.remove_lines_if(|line| hidden_lines.contains(&line.id));
            }
            for line in &extra_lines {
                let _ = shown.append_line(&SharedLine::new(line.clone()));
            }
            shown
        });
        show_on_video(source, &session, change, self.cx);
    }
}

impl VisualHost for VisualHostBridge<'_> {
    fn view(&self) -> &VideoView {
        &self.view
    }

    fn session(&self) -> Option<&DocumentSession> {
        self.session_entity
            .as_ref()
            .map(|e| e.read(self.cx).session())
    }

    fn active_line(&self) -> Option<LineId> {
        self.session().and_then(|s| s.selection().active)
    }

    fn batch_targets(&self) -> Vec<LineId> {
        self.session()
            .map(|s| self.state.picker.targets(s))
            .unwrap_or_default()
    }

    fn begin_gesture(
        &mut self,
        targets: Vec<LineId>,
        history: String,
    ) -> Result<(), CommandRefusal> {
        if self.state.gesture.is_some() {
            return Err(CommandRefusal::Invalid);
        }
        let Some(session) = self.session() else {
            return Err(CommandRefusal::Invalid);
        };
        if session.document().parts().format != SubtitleFormat::Ass {
            return Err(CommandRefusal::ReadOnly);
        }
        if let Some(draft_line) = session.draft_line()
            && targets.contains(&draft_line)
            && session.draft_problem().is_some()
            && session.invalid_commit_policy() == InvalidCommitPolicy::Block
        {
            self.state.blocked_refusal = Some(CommandRefusal::InvalidDraft);
            return Err(CommandRefusal::InvalidDraft);
        }
        let gesture = Gesture::begin(session, targets, history)?;
        self.state.blocked_refusal = None;
        self.state.gesture = Some(gesture);
        self.state.dirty_preview = true;
        Ok(())
    }

    fn gesture(&self) -> Option<&Gesture> {
        self.state.gesture.as_ref()
    }

    fn gesture_mut(&mut self) -> Option<&mut Gesture> {
        self.state.dirty_preview = true;
        self.state.gesture.as_mut()
    }

    fn commit_gesture(&mut self) -> Result<(), CommandRefusal> {
        let Some(gesture) = self.state.gesture.take() else {
            return Err(CommandRefusal::Invalid);
        };
        self.state.dirty_preview = true;
        if !gesture.has_changes() {
            return Ok(());
        }
        let Some(session_entity) = self.session_entity.clone() else {
            return Err(CommandRefusal::Invalid);
        };
        let result = session_entity.update(self.cx, |doc_ent, doc_cx| {
            let s = doc_ent.session();
            if s.is_protected() {
                return Err(CommandRefusal::Protected);
            }
            if s.is_read_only() || s.document().parts().format != SubtitleFormat::Ass {
                return Err(CommandRefusal::ReadOnly);
            }
            if s.revision() != gesture.revision() {
                return Err(CommandRefusal::StaleRevision);
            }
            let touches: BTreeSet<LineId> = gesture.targets().iter().copied().collect();
            if let Some(draft_line) = s.draft_line()
                && touches.contains(&draft_line)
            {
                if s.draft_problem().is_some()
                    && s.invalid_commit_policy() == InvalidCommitPolicy::Block
                {
                    return Err(CommandRefusal::InvalidDraft);
                }
                if !doc_ent.commit_draft(doc_cx) && doc_ent.session().draft_line().is_some() {
                    return Err(CommandRefusal::InvalidDraft);
                }
            }
            let mut added = Vec::new();
            let expected_revision = doc_ent.session().revision();
            let res = doc_ent.run(
                Command::new(
                    gesture.history().to_vec(),
                    expected_revision,
                    touches,
                    false,
                    |document| gesture.apply_commit(document, &mut added),
                ),
                doc_cx,
            );
            if res.is_ok() && !added.is_empty() {
                doc_ent.set_selection(
                    Selection {
                        active: Some(added[0]),
                        selected: added.iter().copied().collect(),
                        anchor: Some(added[0]),
                        extent: None,
                    },
                    doc_cx,
                );
            }
            res
        });
        match result {
            Ok(()) => {
                self.state.committed_revision =
                    Some(session_entity.read(self.cx).session().revision());
            }
            Err(refusal) => self.state.blocked_refusal = Some(refusal),
        }
        result
    }

    fn settled_gradient(&self, spec: &GradientSpec, lines: usize) -> Option<GradientSpec> {
        HssBinding::of(self.session()?.document())
            .map(|_| hikari_hss_generate::settled_gradient(spec, lines))
    }

    fn kept_gradients(&self, lines: &[LineId]) -> Vec<Option<KeptGradient>> {
        self.session().map_or_else(
            || vec![None; lines.len()],
            |session| kept_gradients(session.document(), lines),
        )
    }

    fn keep_gradient(
        &mut self,
        lines: &[LineId],
        spec: &GradientSpec,
    ) -> Result<(), GradientRefusal> {
        let session = self.session_entity.clone();
        let session = session.ok_or(GradientRefusal::NotEditable)?;
        session.update(self.cx, |session, cx| {
            let has_draft = |session: &DocumentSessionEntity| {
                let draft = session.session().draft_line();
                draft.is_some_and(|line| lines.contains(&line))
            };
            if has_draft(session) && !session.commit_draft(cx) && has_draft(session) {
                return Err(GradientRefusal::NotEditable);
            }
            let name = family_info(Family::Gradient).history;
            session.update_session(cx, |session| set_gradient(session, name, lines, spec))
        })?;
        self.state.committed_revision = self.session().map(DocumentSession::revision);
        Ok(())
    }

    fn cancel_gesture(&mut self) {
        if self.state.gesture.take().is_some() {
            self.state.dirty_preview = true;
        }
    }

    fn message(&self, id: &'static str) -> String {
        translate(self.cx, id).to_string()
    }

    fn measure_label(&self, text: &str) -> (i32, i32) {
        let unit = self.state.view.device_pixel_ratio().max(1.0);
        let size = LabelFont::current(self.cx).measure(text, self.cx);
        let pixels = |length: gpui::Pixels| (f64::from(length) * unit).round() as i32;
        (pixels(size.width), pixels(size.height))
    }

    fn tool_changed(&mut self) {
        self.state.dirty_overlay = true;
        self.state.dirty_preview = true;
    }

    fn pointer_shape(&self) -> PointerShape {
        self.state.pointer_shape
    }

    fn set_pointer_shape(&mut self, shape: PointerShape) {
        self.state.pointer_shape = shape;
    }

    fn handle_colours(&self) -> HandleColours {
        self.state.handle_colours
    }

    fn undo_step(&mut self, revision: u64) -> bool {
        let Some(session_entity) = self.session_entity.clone() else {
            return false;
        };
        session_entity.update(self.cx, |doc_ent, doc_cx| {
            if doc_ent.session().revision() != revision {
                return false;
            }
            doc_ent.undo(doc_cx)
        })
    }

    fn video_time_ms(&self) -> i64 {
        self.state.video_time_ms
    }

    fn shown_beside(&self, line: LineId) -> PointF {
        if self.active_line() == Some(line) {
            return PointF::default();
        }
        let (of_line, of_view) = (self.state.motion_of(line, self.cx), self.state.motion);
        PointF::new(of_line.x - of_view.x, of_line.y - of_view.y)
    }

    fn timebase(&self) -> LegacyTimebase {
        self.state.timebase.clone()
    }

    fn text_measure(&self) -> Option<&dyn TextMeasurePort> {
        self.text_measure.as_deref()
    }

    fn font_reloads(&self) -> u64 {
        self.state.fonts.generation
    }

    fn font_leased(&self, name: &str) -> bool {
        self.state.fonts.has_face_named(name)
    }

    fn falls_back_to_leased(&self, font: &str, bold: bool, italic: bool, text: &str) -> bool {
        self.text_measure.as_deref().is_some_and(|measure| {
            self.state
                .fonts
                .may_fill_in(measure, font, bold, italic, text)
        })
    }

    fn ignore_filtered(&self) -> bool {
        self.state.ignore_filtered
    }

    fn handle_scale(&self) -> f32 {
        self.state.handle_scale
    }

    fn freehand_smoothing(&self, family: Family) -> Option<i32> {
        self.state.freehand_smoothing.get(&family).copied()
    }

    fn set_freehand_smoothing(&mut self, family: Family, smoothing: i32) {
        let clamped = smoothing.clamp(0, 100);
        self.state.freehand_smoothing.insert(family, clamped);
        if let Some(id) = smoothing_setting_id(family)
            && let Some(handle) = self.cx.try_global::<SettingsHandle>().map(|h| h.0.clone())
            && handle.read(self.cx).integer(id, WindowId(0)) != i64::from(clamped)
        {
            let _ = handle.update(self.cx, |s, scx| {
                s.set(id, SettingValue::Int(i64::from(clamped)), scx)
            });
        }
    }

    fn shape_presets(&self) -> Option<&[ShapePreset]> {
        Some(self.state.shape_presets.visible())
    }

    fn editor_selection(&self) -> (usize, usize) {
        line_selection(self.state.shell, LineText::OnVideo, self.cx).map_or((0, 0), |selection| {
            (selection.raw_utf16.start, selection.raw_utf16.end)
        })
    }

    fn set_editor_selection(&mut self, from: usize, to: usize) {
        let span = LineSpan::Raw(from.min(to)..from.max(to));
        select_in_line(self.state.shell, LineText::OnVideo, span, self.cx);
    }

    fn shown_lines(&self) -> Option<Box<dyn Fn(LineId) -> bool + '_>> {
        let shown = self
            .shown
            .get_or_init(|| ShownLines::now(self.state.shell, self.cx));
        Some(Box::new(move |id| shown.contains(id)))
    }

    fn all_tags_settings(&self) -> Option<&[AllTagsSetting]> {
        Some(self.state.all_tags_settings.visible())
    }

    fn bell(&mut self) {
        self.state.bells = self.state.bells.wrapping_add(1);
    }

    fn log(&mut self, notice: ToolNotice) {
        self.state.pending_notices.push(notice);
    }

    fn notice(&mut self, notice: ToolNotice) {
        self.state.pending_notices.push(notice);
    }
}

#[cfg(test)]
mod tests {
    use crate::window_tools::visual_tools;
    use gpui::{App, AppContext as _, Entity, Modifiers, MouseButton};
    use hikari_document::{Selection, SubtitleDocument};
    use hikari_hss::HssId;
    use hikari_hss_session::{GeneratedView, HssBinding, open_hss};
    use hikari_seams::{Point2D, Rect2D, Timecodes, VideoMetadata, VideoViewport};
    use hikari_settings::WindowId;
    use hikari_shell::{
        DocumentSessionEntity, GeneratedLinesStore, MediaSessionEntity, MediaSessionHandle,
        VideoPointerEvent, VideoPointerKind, WorkspaceEntity, WorkspaceHandle,
        install_shell_globals,
    };
    use hikari_visual_tools::{Family, Key, keys};
    use std::sync::Arc;
    use std::time::Instant;

    const HEAD: &str = "HikariSub Source 1\nseed: a2b3c4d5\nplayres: 640 360\n\n[style Default]\nfont: 40 Arial\n\n";
    const LINES: &str =
        "@aaaaaaaa 1 5\nstyle: Default\n> Sign\n\n@bbbbbbbb 1 5\nstyle: Default\n> Post\n";

    fn saved(session: &Entity<DocumentSessionEntity>, cx: &App) -> String {
        let document = session.read(cx).document();
        let binding = HssBinding::of(document).expect("an .hss");
        let save = binding.encode(document).expect("saves");
        String::from_utf8(save.bytes).expect("UTF-8")
    }

    fn effects(file: &str) -> Vec<String> {
        file.split("\n\n")
            .filter(|block| block.contains("[effect "))
            .map(|block| {
                let fields = block.lines().filter(|line| !line.starts_with("[effect "));
                fields.collect::<Vec<_>>().join("\n")
            })
            .collect()
    }

    fn with_open_file(
        file: String,
        check: impl FnOnce(Entity<DocumentSessionEntity>, &mut App) + 'static,
    ) {
        hikari_test_support::run_headless_no_gpu(|session| async move {
            session.update(|cx| {
                install_shell_globals(cx);
                let workspace = cx.new(|_| WorkspaceEntity::new());
                cx.set_global(WorkspaceHandle(workspace.clone()));
                let media = cx.new(|_| MediaSessionEntity::new());
                cx.set_global(MediaSessionHandle(media));
                crate::register(cx);
                let document = SubtitleDocument::new(open_hss(file.as_bytes(), None).document);
                let id = workspace.update(cx, |ws, cx| ws.create_unsaved(document, cx));
                let entity = workspace.read(cx).session_entity(id).expect("session");
                check(entity, cx);
            });
            Ok(())
        })
        .expect("headless test");
    }

    const ENTER: Key = Key {
        key: keys::RETURN,
        control: false,
        alt: false,
        auto_repeat: false,
        shift: false,
        release: false,
    };

    #[test]
    fn the_tool_writes_reopens_and_changes_its_block_one_undo_step_each() {
        with_open_file(format!("{HEAD}{LINES}"), |session, cx| {
            let before = saved(&session, cx);
            let lines: Vec<_> = session.read(cx).document().lines().map(|l| l.id).collect();
            session.update(cx, |s, cx| s.set_selection(Selection::single(lines[0]), cx));
            let tools = visual_tools(WindowId(0), cx);
            let by_char = |cx: &mut App| {
                tools.update(cx, |tools, cx| {
                    tools.select_family(Family::Gradient, cx);
                    tools.set_option("mode5", 0, cx);
                    assert!(tools.handle_key(&ENTER, cx));
                });
            };
            let accel = |cx: &mut App| {
                tools.update(cx, |tools, cx| {
                    let values = tools.values(cx);
                    values
                        .into_iter()
                        .find(|v| v.name == "accel")
                        .map(|v| v.text)
                })
            };

            by_char(cx);
            let first = saved(&session, cx);
            let block = "source: aaaaaaaa\nmode: by-char\ntag: 1c &H00FFFFFF &H00000000\nmeasured";
            assert_eq!(effects(&first), [block]);
            assert_eq!(session.read(cx).document().lines().count(), 2);

            session.update(cx, |s, cx| s.set_selection(Selection::single(lines[1]), cx));
            assert_eq!(effects(&saved(&session, cx)).len(), 1);
            session.update(cx, |s, cx| s.set_selection(Selection::single(lines[0]), cx));
            let shown = accel(cx);
            tools.update(cx, |tools, cx| {
                tools.set_value("accel", "2", hikari_visual_tools::ValueEdit::Commit, cx);
                assert!(tools.handle_key(&ENTER, cx));
            });
            let changed = saved(&session, cx);
            assert_eq!(
                effects(&changed),
                [block.replace("measured", "accel: 2\nmeasured")]
            );
            assert_ne!(accel(cx), shown);

            session.update(cx, |s, cx| s.undo(cx));
            assert_eq!(saved(&session, cx), first);
            assert_eq!(accel(cx), shown);
            session.update(cx, |s, cx| s.undo(cx));
            assert_eq!(saved(&session, cx), before);
        });
    }

    #[test]
    fn the_handle_stands_on_the_text_that_a_motion_moves_and_drags_its_source() {
        const VIDEO: Rect2D = Rect2D::new(0.0, 0.0, 640.0, 360.0);
        let viewport = VideoViewport {
            script_width: 640.0,
            script_height: 360.0,
            video_width: 640,
            video_height: 360,
            stage_rect: VIDEO,
            image_rect: VIDEO,
            ..VideoViewport::default()
        };
        let lines = "@aaaaaaaa 1 1.4\nstyle: Default\n> {\\pos(200,100)}Sign\n\n@bbbbbbbb 1 1.4\nstyle: Default\n> {\\pos(50,60)}Post\n";
        let motion = "\n[motion cccccccc]\nsource: aaaaaaaa\nfps: 10\nsize: 640 360\nframes: 10 13\nplayres: 640 360\ngenerator: 1\ntrack:\n  100 100 100 100 0\n  110 100 100 100 0\n  120 105 100 100 0\n  130 100 100 100 0\n";
        with_open_file(format!("{HEAD}{lines}{motion}"), move |session, cx| {
            let before = saved(&session, cx);
            let workspace = cx.global::<WorkspaceHandle>().0.clone();
            let id = workspace.read(cx).active_document().expect("open");
            let media = cx.global::<MediaSessionHandle>().0.clone();
            media.update(cx, |media, cx| {
                let size = VideoMetadata {
                    width: 640,
                    height: 360,
                    frame_count: 100,
                    duration_ms: 10_000,
                    ..VideoMetadata::default()
                };
                media.set_video(None, size, Timecodes::cfr(10, 1, 100), Vec::new(), cx);
                media.seek_ms(1_200, Instant::now(), cx);
            });
            let store = GeneratedLinesStore::global(cx);
            let sign = HssId::parse("aaaaaaaa").expect("an id");
            let made = GeneratedView {
                lines: Arc::new([(sign, Vec::new())].into()),
                ..GeneratedView::default()
            };
            store.update(cx, |store, cx| store.set(id, Some(made), cx));
            let lines: Vec<_> = session.read(cx).document().lines().map(|l| l.id).collect();
            session.update(cx, |s, cx| s.set_selection(Selection::single(lines[0]), cx));

            let tools = visual_tools(WindowId(0), cx);
            let handles = |family: Family, cx: &mut App| {
                tools.update(cx, |tools, cx| {
                    if tools.active_family() != family {
                        tools.select_family(family, cx);
                    }
                    let named = &tools.active_overlay(&viewport, cx).named;
                    let places = named.iter().map(|handle| handle.path[0]);
                    places.map(|at| (at.x, at.y)).collect::<Vec<_>>()
                })
            };
            let pointer = |kind, button, (x, y), cx: &mut App| {
                let event = VideoPointerEvent {
                    kind,
                    position: Point2D::new(x, y),
                    button: Some(button),
                    modifiers: Modifiers::none(),
                };
                tools.update(cx, |tools, cx| tools.handle_pointer(&event, &viewport, cx));
            };
            let has = |text: &str, cx: &App| {
                let file = saved(&session, cx);
                assert!(file.contains(text), "{file}");
            };

            assert_eq!(handles(Family::Position, cx), [(220.0, 105.0)]);
            pointer(
                VideoPointerKind::Down,
                MouseButton::Left,
                (220.0, 105.0),
                cx,
            );
            pointer(
                VideoPointerKind::Move,
                MouseButton::Left,
                (250.0, 125.0),
                cx,
            );
            assert_eq!(handles(Family::Position, cx), [(250.0, 125.0)]);
            pointer(VideoPointerKind::Up, MouseButton::Left, (250.0, 125.0), cx);
            has("{\\pos(230,120)}Sign", cx);
            assert_eq!(handles(Family::Position, cx), [(250.0, 125.0)]);
            session.update(cx, |s, cx| s.undo(cx));
            assert_eq!(saved(&session, cx), before);

            pointer(
                VideoPointerKind::Down,
                MouseButton::Right,
                (320.0, 205.0),
                cx,
            );
            pointer(VideoPointerKind::Up, MouseButton::Right, (320.0, 205.0), cx);
            has("{\\pos(300,200)}Sign", cx);
            assert_eq!(handles(Family::Scale, cx)[0], (320.0, 205.0));

            media.update(cx, |media, cx| media.seek_ms(1_300, Instant::now(), cx));
            assert_eq!(handles(Family::Scale, cx)[0], (330.0, 200.0));
            tools.update(cx, |tools, cx| tools.pick_lines(lines.clone(), cx));
            assert_eq!(
                handles(Family::Position, cx),
                [(330.0, 200.0), (50.0, 60.0)]
            );
            store.update(cx, |store, cx| store.set_shown(id, false, cx));
            assert_eq!(
                handles(Family::Position, cx),
                [(300.0, 200.0), (50.0, 60.0)]
            );
        });
    }

    #[test]
    fn another_tools_line_is_refused_and_a_shared_block_is_split() {
        let motion = "\n[effect cccccccc] layers\nsource: aaaaaaaa\nglow: 2\n";
        with_open_file(format!("{HEAD}{LINES}{motion}"), |session, cx| {
            let before = saved(&session, cx);
            let line = session.read(cx).document().lines().next().expect("line").id;
            session.update(cx, |s, cx| s.set_selection(Selection::single(line), cx));
            visual_tools(WindowId(0), cx).update(cx, |tools, cx| {
                tools.select_family(Family::Gradient, cx);
                tools.set_option("mode5", 0, cx);
                tools.handle_key(&ENTER, cx);
            });
            assert_eq!(saved(&session, cx), before);
            assert!(!session.read(cx).session().can_undo());
        });

        let shared = "\n[effect cccccccc] gradient\n# opening\nsource: aaaaaaaa\nsource: bbbbbbbb\nmode: by-line\ntag: 1c &H00FFFFFF &H00000000\n";
        with_open_file(format!("{HEAD}{LINES}{shared}"), |session, cx| {
            let line = session.read(cx).document().lines().next().expect("line").id;
            session.update(cx, |s, cx| s.set_selection(Selection::single(line), cx));
            visual_tools(WindowId(0), cx).update(cx, |tools, cx| {
                tools.select_family(Family::Gradient, cx);
                tools.set_option("mode5", 0, cx);
                tools.handle_key(&ENTER, cx);
            });
            let file = saved(&session, cx);
            assert_eq!(effects(&file).len(), 2, "{file}");
            assert!(file.contains("[effect cccccccc] gradient"), "{file}");
            assert_eq!(file.matches("source: ").count(), 2, "{file}");
            assert_eq!(file.matches("mode: by-char").count(), 2, "{file}");
        });
    }
}
