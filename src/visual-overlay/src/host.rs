use std::collections::BTreeSet;
use std::sync::Arc;

use gpui::{App, Entity};
use hikari_ass::{SaveOptions, encode_ass};
use hikari_document::{Command, CommandRefusal, DocumentSession, InvalidCommitPolicy, Selection};
use hikari_seams::{TextMeasurePort, VideoPreviewOverride};
use hikari_shell::{
    DocumentSessionEntity, MediaSessionEntity, MediaSessionHandle, ServiceRegistryGlobal,
    SharedSessionHandle, active_theme,
};
use hikari_subtitle::LineId;
use hikari_visual_tools::{
    BatchPicker, Gesture, HandleColours, LegacyTimebase, PointerShape, ToolNotice, VideoView,
    VisualHost,
};

pub(crate) struct VisualHostState {
    pub view: VideoView,
    pub gesture: Option<Gesture>,
    pub picker: BatchPicker,
    pub pointer_shape: PointerShape,
    pub handle_colours: HandleColours,
    pub timebase: LegacyTimebase,
    pub timeline_generation: u64,
    pub video_time_ms: i64,
    pub playing: bool,
    pub font_reloads: u64,
    pub dirty_overlay: bool,
    pub dirty_preview: bool,
    pub preview_revision: u64,
    pub bells: u64,
    pub pending_notices: Vec<ToolNotice>,
}

impl Default for VisualHostState {
    fn default() -> Self {
        Self {
            view: VideoView::default(),
            gesture: None,
            picker: BatchPicker::default(),
            pointer_shape: PointerShape::Arrow,
            handle_colours: HandleColours::default(),
            timebase: LegacyTimebase::default(),
            timeline_generation: 0,
            video_time_ms: 0,
            playing: false,
            font_reloads: 0,
            dirty_overlay: true,
            dirty_preview: false,
            preview_revision: 0,
            bells: 0,
            pending_notices: Vec::new(),
        }
    }
}

fn colour_to_argb(c: hikari_theme::Colour) -> u32 {
    ((u32::from(c.a())) << 24)
        | ((u32::from(c.r())) << 16)
        | ((u32::from(c.g())) << 8)
        | u32::from(c.b())
}

impl VisualHostState {
    pub fn sync_from_app(&mut self, cx: &App) {
        let theme = active_theme(cx);
        let roles = theme.roles;
        self.handle_colours = HandleColours {
            fill: colour_to_argb(roles.accent()),
            selected_fill: colour_to_argb(roles.warning()),
            border: colour_to_argb(roles.on_accent()),
        };

        if let Some(media_handle) = cx.try_global::<MediaSessionHandle>() {
            let media = media_handle.0.read(cx);
            let now = std::time::Instant::now();
            self.video_time_ms = media.position_ms(now);
            self.playing = media.is_playing();
            let generation = media.timeline().generation();
            if generation != self.timeline_generation {
                self.timebase = LegacyTimebase::from_timecodes(media.timeline().timecodes());
                self.timeline_generation = generation;
            }
            self.font_reloads = media.font_environment().generation;
        }
    }
}

pub(crate) struct VisualHostBridge<'a> {
    pub state: &'a mut VisualHostState,
    session_entity: Option<Entity<DocumentSessionEntity>>,
    media_entity: Option<Entity<MediaSessionEntity>>,
    text_measure: Option<Arc<dyn TextMeasurePort>>,
    cx: &'a mut App,
}

impl<'a> VisualHostBridge<'a> {
    pub fn new(state: &'a mut VisualHostState, cx: &'a mut App) -> Self {
        state.sync_from_app(cx);
        let session_entity = cx
            .try_global::<SharedSessionHandle>()
            .and_then(|h| h.0.read(cx).active_session());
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
            cx,
        }
    }

    pub fn flush_preview(&mut self) {
        if !self.state.dirty_preview {
            return;
        }
        self.state.dirty_preview = false;
        let Some(media_entity) = self.media_entity.clone() else {
            return;
        };
        if let (Some(gesture), Some(session_entity)) =
            (self.state.gesture.as_ref(), self.session_entity.as_ref())
        {
            if !gesture.has_changes() {
                media_entity.update(self.cx, |media, mcx| {
                    media.set_preview_override(VideoPreviewOverride::inactive(), mcx);
                });
                return;
            }
            let preview_doc = gesture.preview(
                session_entity.read(self.cx).document(),
                self.state.video_time_ms,
                self.state.playing,
            );
            let bytes = encode_ass(
                preview_doc.parts(),
                SaveOptions {
                    renderer: true,
                    hide_original_on_video: false,
                },
            );
            self.state.preview_revision = self.state.preview_revision.wrapping_add(1);
            let rev = self.state.preview_revision;
            media_entity.update(self.cx, |media, mcx| {
                media
                    .set_preview_override(VideoPreviewOverride::active(Arc::from(bytes), rev), mcx);
            });
        } else {
            media_entity.update(self.cx, |media, mcx| {
                media.set_preview_override(VideoPreviewOverride::inactive(), mcx);
            });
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
        let gesture = Gesture::begin(session, targets, history)?;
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
        session_entity.update(self.cx, |doc_ent, doc_cx| {
            let s = doc_ent.session();
            if s.is_protected() {
                return Err(CommandRefusal::Protected);
            }
            if s.is_read_only() {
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
        })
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

    fn bell(&mut self) {
        self.state.bells = self.state.bells.wrapping_add(1);
    }

    fn notice(&mut self, notice: ToolNotice) {
        self.state.pending_notices.push(notice);
    }
}
