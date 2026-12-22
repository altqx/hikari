use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use gpui::{App, Entity, EntityId};
use hikari_ass::{SaveOptions, encode_ass};
use hikari_document::{
    Command, CommandRefusal, DocumentSession, InvalidCommitPolicy, Selection, SubtitleDocument,
};
use hikari_seams::{TextMeasurePort, VideoPreviewOverride};
use hikari_settings::{SettingValue, WindowId, ids};
use hikari_shell::{
    DocumentSessionEntity, LogSeverity, MediaSessionEntity, MediaSessionHandle,
    ServiceRegistryGlobal, SettingsHandle, SharedSessionHandle, WorkspaceHandle, active_theme,
    log_notice,
};
use hikari_subtitle::{Line, LineId, SharedLine, SubtitleFormat};
use hikari_visual_tools::{
    AllTagsSetting, BatchPicker, Family, Gesture, HandleColours, LegacyTimebase, PointerShape,
    ShapePreset, ToolNotice, VideoView, VisualHost, VisualTool as LogicVisualTool,
};

use crate::grid_lines::{ShownLines, filter_ignored_in_actions};
use crate::preset_lists::PresetList;
use crate::views::{family_tooltip_ftl, notice_text, translate};

pub(crate) struct CachedPreviewBase {
    session_entity: EntityId,
    document_gen: u64,
    video_time_ms: i64,
    playing: bool,
    targets: Vec<LineId>,
    doc: SubtitleDocument,
}

pub(crate) struct VisualHostState {
    pub view: VideoView,
    pub gesture: Option<Gesture>,
    pub committed_revision: Option<u64>,
    pub preview_base_cache: Option<CachedPreviewBase>,
    pub picker: BatchPicker,
    pub pointer_shape: PointerShape,
    pub handle_colours: HandleColours,
    pub timebase: LegacyTimebase,
    pub timeline_generation: u64,
    pub video_time_ms: i64,
    pub has_video: bool,
    pub playing: bool,
    pub font_reloads: u64,
    pub dirty_overlay: bool,
    pub dirty_preview: bool,
    pub preview_revision: u64,
    pub preview_active: bool,
    pub bells: u64,
    pub pending_notices: Vec<ToolNotice>,
    pub freehand_smoothing: BTreeMap<Family, i32>,
    pub shape_presets: PresetList<ShapePreset>,
    pub all_tags_settings: PresetList<AllTagsSetting>,
    pub editor_selection: (usize, usize),
    pub ignore_filtered: bool,
    pub handle_scale: f32,
    pub hide_original_on_video: bool,
    pub warnings_off: bool,
    pub blocked_refusal: Option<CommandRefusal>,
}

impl Default for VisualHostState {
    fn default() -> Self {
        Self {
            view: VideoView::default(),
            gesture: None,
            committed_revision: None,
            preview_base_cache: None,
            picker: BatchPicker::default(),
            pointer_shape: PointerShape::Arrow,
            handle_colours: HandleColours::default(),
            timebase: LegacyTimebase::default(),
            timeline_generation: 0,
            video_time_ms: 0,
            has_video: false,
            playing: false,
            font_reloads: 0,
            dirty_overlay: true,
            dirty_preview: false,
            preview_revision: 0,
            preview_active: false,
            bells: 0,
            pending_notices: Vec::new(),
            freehand_smoothing: BTreeMap::new(),
            shape_presets: PresetList::default(),
            all_tags_settings: PresetList::default(),
            editor_selection: (0, 0),
            ignore_filtered: false,
            handle_scale: 1.0,
            hide_original_on_video: false,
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

pub(crate) fn commit_typed_text(cx: &mut App) {
    if let Some(entity) = editable_session_entity(cx) {
        entity.update(cx, |doc, dcx| doc.commit_draft(dcx));
    }
}

pub(crate) fn editable_session_entity(cx: &App) -> Option<Entity<DocumentSessionEntity>> {
    let entity = cx
        .try_global::<WorkspaceHandle>()
        .and_then(|h| h.0.read(cx).active_session_entity())
        .or_else(|| {
            cx.try_global::<SharedSessionHandle>()
                .and_then(|h| h.0.read(cx).active_session())
        })?;
    let session = entity.read(cx).session();
    if session.is_protected() || session.is_read_only() {
        return None;
    }
    Some(entity)
}

pub(crate) fn session_format(cx: &App) -> Option<SubtitleFormat> {
    let entity = editable_session_entity(cx)?;
    Some(entity.read(cx).document().parts().format)
}

pub(crate) fn session_supports_visual_tools(cx: &App) -> bool {
    session_format(cx) == Some(SubtitleFormat::Ass)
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

        if let Some(media_handle) = cx.try_global::<MediaSessionHandle>() {
            let media = media_handle.0.read(cx);
            self.video_time_ms = media.clock().anchor_ms();
            self.has_video = media.timeline().video().is_some();
            self.playing = media.is_playing();
            let generation = media.timeline().generation();
            if generation != self.timeline_generation {
                self.timebase = LegacyTimebase::from_timecodes(media.timeline().timecodes());
                self.timeline_generation = generation;
            }
            self.font_reloads = media.font_environment().generation;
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
            self.hide_original_on_video =
                settings.boolean(ids::TRANSLATION_HIDE_ORIGINAL_ON_VIDEO, win);
        }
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
    session_entity: Option<Entity<DocumentSessionEntity>>,
    media_entity: Option<Entity<MediaSessionEntity>>,
    text_measure: Option<Arc<dyn TextMeasurePort>>,
    shown: OnceCell<ShownLines>,
    cx: &'a mut App,
}

impl<'a> VisualHostBridge<'a> {
    pub fn new(state: &'a mut VisualHostState, cx: &'a mut App) -> Self {
        state.sync_from_app(cx);
        let session_entity = editable_session_entity(cx);
        let media_entity = cx.try_global::<MediaSessionHandle>().map(|h| h.0.clone());
        let text_measure = cx
            .try_global::<ServiceRegistryGlobal>()
            .map(|reg| Arc::clone(reg.text_measure()))
            .filter(|tm| !tm.is_noop());
        Self {
            state,
            session_entity,
            media_entity,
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
        let hidden_lines: Vec<LineId> = tool.map(|t| t.hidden_lines(self)).unwrap_or_default();
        let has_tool_preview = !extra_lines.is_empty() || !hidden_lines.is_empty();
        if !self.state.dirty_preview && !has_tool_preview && !self.state.preview_active {
            return;
        }
        self.state.dirty_preview = false;
        let Some(media_entity) = self.media_entity.clone() else {
            return;
        };
        let Some(session_entity) = self.session_entity.as_ref() else {
            if self.state.preview_active {
                self.state.preview_active = false;
                media_entity.update(self.cx, |media, mcx| {
                    media.set_preview_override(VideoPreviewOverride::inactive(), mcx);
                });
            }
            return;
        };

        let gesture_has_changes = self
            .state
            .gesture
            .as_ref()
            .is_some_and(Gesture::has_changes);

        if gesture_has_changes || has_tool_preview {
            let session_entity_id = session_entity.entity_id();
            let mut preview_doc = if let Some(gesture) = self.state.gesture.as_ref()
                && gesture.has_changes()
            {
                let document_gen = session_entity
                    .read(self.cx)
                    .session()
                    .generations()
                    .document;
                let time_ms = self.state.video_time_ms;
                let playing = self.state.playing;
                let cache_hit = self.state.preview_base_cache.as_ref().is_some_and(|c| {
                    c.session_entity == session_entity_id
                        && c.document_gen == document_gen
                        && c.video_time_ms == time_ms
                        && c.playing == playing
                        && c.targets.as_slice() == gesture.targets()
                });
                if !cache_hit {
                    let base_doc = session_entity.read(self.cx).document();
                    let filtered = gesture.preview_base(base_doc, time_ms, playing);
                    self.state.preview_base_cache = Some(CachedPreviewBase {
                        session_entity: session_entity_id,
                        document_gen,
                        video_time_ms: time_ms,
                        playing,
                        targets: gesture.targets().to_vec(),
                        doc: filtered,
                    });
                }
                let cached = &self
                    .state
                    .preview_base_cache
                    .as_ref()
                    .expect("preview base cache populated")
                    .doc;
                gesture.preview_from_base(cached)
            } else {
                session_entity.read(self.cx).document().clone()
            };
            if !hidden_lines.is_empty() {
                let hidden_set: BTreeSet<LineId> = hidden_lines.into_iter().collect();
                preview_doc.remove_lines_if(|line| hidden_set.contains(&line.id));
            }
            for line in extra_lines {
                let _ = preview_doc.append_line(&SharedLine::new(line));
            }
            let bytes = encode_ass(
                preview_doc.parts(),
                SaveOptions {
                    renderer: true,
                    hide_original_on_video: self.state.hide_original_on_video,
                },
            );
            self.state.preview_revision = self.state.preview_revision.wrapping_add(1);
            self.state.preview_active = true;
            let rev = self.state.preview_revision;
            media_entity.update(self.cx, |media, mcx| {
                media
                    .set_preview_override(VideoPreviewOverride::active(Arc::from(bytes), rev), mcx);
            });
        } else {
            self.state.preview_base_cache = None;
            if self.state.preview_active {
                self.state.preview_active = false;
                media_entity.update(self.cx, |media, mcx| {
                    media.set_preview_override(VideoPreviewOverride::inactive(), mcx);
                });
            }
        }
    }
}

impl VisualHost for VisualHostBridge<'_> {
    fn view(&self) -> &VideoView {
        &self.state.view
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

    fn cancel_gesture(&mut self) {
        if self.state.gesture.take().is_some() {
            self.state.dirty_preview = true;
        }
    }

    fn measure_label(&self, text: &str) -> (i32, i32) {
        let unit = self.state.view.device_pixel_ratio().max(1.0);
        let cols = text.chars().count() as f64;
        (
            (cols * 7.0 * unit).ceil() as i32,
            (16.0 * unit).ceil() as i32,
        )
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

    fn timebase(&self) -> LegacyTimebase {
        self.state.timebase.clone()
    }

    fn text_measure(&self) -> Option<&dyn TextMeasurePort> {
        self.text_measure.as_deref()
    }

    fn font_reloads(&self) -> u64 {
        self.state.font_reloads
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
        self.state.editor_selection
    }

    fn set_editor_selection(&mut self, from: usize, to: usize) {
        self.state.editor_selection = (from, to);
    }

    fn shown_lines(&self) -> Option<Box<dyn Fn(LineId) -> bool + '_>> {
        let shown = self.shown.get_or_init(|| ShownLines::now(self.cx));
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
