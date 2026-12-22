use std::sync::Arc;

use gpui::App;
use hikari_document::DocumentSession;
use hikari_seams::Timecodes;
use hikari_shell::{
    GuideSurface, MediaSessionHandle, ServiceRegistryGlobal, UserGuideRouter, guide_url,
};
use hikari_visual_tools::perspective::{Reader, StyleCache, read_tags};
use hikari_visual_tools::script_resolution::script_resolution;
use hikari_visual_tools::{
    AllTagsEdition, Family, LegacyTimebase, OrgMode, PerspectiveTextMeasure, PowerPinProblem,
    ShapesEdition, Tier, TrackedFrames, TrackingOptions, TrackingProblem, apply_tracking,
    check_tracking, derive_power_pin_track, parse_power_pin, tracked_frames,
};

use crate::controller::VisualToolsHandle;
use crate::grid_lines::ShownLines;
use crate::host::{editable_session_entity, session_supports_visual_tools};
use crate::motion_window::{Kind, Status, general, tr};
use crate::views::{family_hint_ftl, family_tooltip_ftl, translate, translate_count};

/// Returns the `hikari_shell::GUIDE_LINKS` panel surface ID for `family`.
pub const fn family_guide_id(family: Family) -> &'static str {
    match family {
        Family::Crosshair => "Video.pointer",
        Family::Position => "Video.position",
        Family::Move => "Video.move",
        Family::Scale => "Video.scale",
        Family::RotationZ => "Video.rotate",
        Family::RotationXY => "Video.tilt",
        Family::RectangleClip => "Video.rectangleClip",
        Family::VectorClip => "Video.vectorClip",
        Family::Drawing => "Video.drawing",
        Family::PositionShifter => "Video.shiftPositions",
        Family::Hydra => "Video.allTags",
        Family::Perspective => "Video.perspective",
        Family::Gradient => "Video.gradient",
        Family::TextOnPath => "Video.textOnPath",
    }
}

/// Interactive state for the "Apply Power-Pin data" perspective tracking dialog.
#[derive(Clone, Debug)]
pub struct PerspectiveTrackingDialogState {
    pub visible: bool,
    pub data: String,
    pub fit_flat: bool,
    pub move_clips: bool,
    pub scale_borders: bool,
    pub org_mode: OrgMode,
    pub relative_frame: i32,
    status: Status,
    pub frame_count: i32,
    pub first_frame: i32,
    pub lines: String,
}

impl Default for PerspectiveTrackingDialogState {
    fn default() -> Self {
        Self {
            visible: false,
            data: String::new(),
            fit_flat: true,
            move_clips: true,
            scale_borders: true,
            org_mode: OrgMode::Keep,
            relative_frame: 1,
            status: Status::idle(),
            frame_count: 0,
            first_frame: 0,
            lines: String::new(),
        }
    }
}

fn shown_frame_of(frames: TrackedFrames, cx: &App) -> i32 {
    cx.try_global::<MediaSessionHandle>()
        .and_then(|h| h.0.read(cx).current_frame())
        .and_then(|frame| i32::try_from(frame - i64::from(frames.first)).ok())
        .filter(|index| (0..frames.count).contains(index))
        .map_or(1, |index| index + 1)
}

fn active_line_is_flat(session: &DocumentSession, shown: &ShownLines) -> bool {
    let selection = session.selection();
    let document = session.document();
    let Some(line) = selection
        .active
        .filter(|id| selection.selected.contains(id) && shown.contains(*id))
        .and_then(|id| document.line(id))
    else {
        return true;
    };
    let resolution = script_resolution(document);
    let reader = Reader {
        document: Some(document),
        width: resolution.width,
        height: resolution.height,
        ..Reader::default()
    };
    let transform = read_tags(&reader, line, &mut StyleCache::default()).transform;
    transform.frx == 0.0 && transform.fry == 0.0
}

fn exact_timebase_from_timecodes(tc: &Timecodes) -> LegacyTimebase {
    match tc {
        Timecodes::Cfr {
            fps_num,
            fps_den,
            frame_count,
        } if *fps_num > 0 && *fps_den > 0 && *frame_count > 0 => {
            let count = (*frame_count).min(1_000_000) as usize;
            let mut pts = Vec::with_capacity(count);
            for i in 0..count {
                pts.push(tc.ms_at_frame(i as i64).unwrap_or(0) as i32);
            }
            LegacyTimebase::new(pts, *fps_num as f64 / *fps_den as f64)
        }
        _ => LegacyTimebase::from_timecodes(tc),
    }
}

impl PerspectiveTrackingDialogState {
    /// Checks whether the perspective tracking action is enabled, returning the localized reason if not.
    pub fn availability(cx: &App) -> Result<TrackedFrames, String> {
        if !session_supports_visual_tools(cx) {
            return Err(translate(cx, "main-window-open-a-video-first").to_string());
        }
        let Some(media_handle) = cx.try_global::<MediaSessionHandle>() else {
            return Err(translate(cx, "main-window-open-a-video-first").to_string());
        };
        let media = media_handle.0.read(cx);
        let Some(video) = media.timeline().video() else {
            return Err(translate(cx, "main-window-open-a-video-first").to_string());
        };
        if video.width <= 0 || video.height <= 0 || video.frame_count <= 0 {
            return Err(translate(cx, "main-window-open-a-video-first").to_string());
        }
        let timebase = exact_timebase_from_timecodes(media.timeline().timecodes());
        let Some(session_ent) = editable_session_entity(cx) else {
            return Err(translate(cx, "main-window-open-a-video-first").to_string());
        };
        let filter = ShownLines::now(cx);
        let shown = |id| filter.contains(id);
        Ok(
            tracked_frames(session_ent.read(cx).session(), &timebase, Some(&shown))
                .unwrap_or_default(),
        )
    }

    /// Opens the dialog and fills in the Power-Pin data of `clipboard_text` when it has as many
    /// frames as the selected lines.
    pub fn open_with_clipboard_text(&mut self, clipboard_text: Option<&str>, cx: &App) -> bool {
        let Ok(frames) = Self::availability(cx) else {
            return false;
        };
        self.visible = true;
        self.frame_count = frames.count;
        self.first_frame = frames.first;
        self.relative_frame = shown_frame_of(frames, cx);
        if let Some(entity) = editable_session_entity(cx) {
            let session = entity.read(cx).session();
            self.lines = crate::motion_window::lines_label(session, cx);
            self.fit_flat = active_line_is_flat(session, &ShownLines::now(cx));
        }
        self.data = clipboard_text
            .filter(|text| {
                parse_power_pin(text.as_bytes())
                    .is_some_and(|pin| pin.frames.len() as i64 == i64::from(frames.count))
            })
            .unwrap_or_default()
            .to_owned();
        self.revalidate(cx);
        true
    }

    /// Opens the dialog and auto-fills Power-Pin data from the platform clipboard when valid.
    pub fn open_from_clipboard(&mut self, cx: &App) -> bool {
        let clip_text = cx.read_from_clipboard().and_then(|item| item.text());
        self.open_with_clipboard_text(clip_text.as_deref(), cx)
    }

    pub fn set_data(&mut self, data: impl Into<String>, cx: &App) {
        self.data = data.into();
        self.revalidate(cx);
    }

    pub fn close(&mut self) {
        self.visible = false;
    }

    pub fn revalidate(&mut self, cx: &App) {
        self.status = self.check(cx);
    }

    pub(crate) fn status(&self) -> &Status {
        &self.status
    }

    fn check(&self, cx: &App) -> Status {
        let error = |text: String| Status::new(Kind::Error, text, false);
        if self.data.trim().is_empty() {
            let text = translate(cx, "tracking-paste-the-power-pin-data");
            return Status::new(Kind::Idle, text, false);
        }
        let media = cx.try_global::<MediaSessionHandle>().map(|h| h.0.read(cx));
        let Some((media, video)) = media.and_then(|m| Some((m, m.timeline().video()?))) else {
            return error(translate(cx, "tracking-open-a-video-first-tracking").to_string());
        };
        let Some(session) = editable_session_entity(cx) else {
            return Status::idle();
        };
        let Some(pin) = parse_power_pin(self.data.as_bytes()) else {
            return error(translate(cx, "tracking-this-isn-t-power-pin").to_string());
        };
        let timebase = exact_timebase_from_timecodes(media.timeline().timecodes());
        let filter = ShownLines::now(cx);
        let check = check_tracking(
            session.read(cx).session(),
            &timebase,
            &pin,
            self.relative_frame,
            Some(&|id| filter.contains(id)),
        );
        let count = Some(pin.frames.len() as i64);
        let first = check.frames.first.to_string();
        let last = (check.frames.first + check.frames.count - 1).to_string();
        let relative = self.relative_frame.to_string();
        let size = |width: i32, height: i32| [width.to_string(), height.to_string()];
        let [pin_width, pin_height] = size(pin.width, pin.height);
        let sized = pin.width > 0 && pin.height > 0;
        match check.problem {
            Some(TrackingProblem::NoLines) => {
                error(translate(cx, "tracking-select-the-lines-to-track").to_string())
            }
            Some(TrackingProblem::Length) => error(tr(
                cx,
                "tracking-the-data-has-frame-s-0ec48f10",
                count,
                &[
                    ("arg1", check.frames.count.to_string()),
                    ("arg2", first),
                    ("arg3", last),
                ],
            )),
            Some(TrackingProblem::NoLineAtFrame) => error(tr(
                cx,
                "tracking-no-selected-line-is-shown",
                None,
                &[("arg1", relative)],
            )),
            Some(TrackingProblem::Overlap) => error(tr(
                cx,
                "tracking-lines-overlap-but-line-isn",
                None,
                &[("arg1", check.row.to_string()), ("arg2", relative)],
            )),
            None if sized && (pin.width != video.width || pin.height != video.height) => {
                let [width, height] = size(video.width, video.height);
                let text = tr(
                    cx,
                    "tracking-tracked-at-but-the-video",
                    None,
                    &[
                        ("arg1", pin_width),
                        ("arg2", pin_height),
                        ("arg3", width),
                        ("arg4", height),
                    ],
                );
                Status::new(Kind::Warning, text, true)
            }
            None if sized && pin.fps > 0.0 => {
                let text = tr(
                    cx,
                    "tracking-frame-s-at-fps-tracked",
                    count,
                    &[
                        ("arg1", general(pin.fps, 6)),
                        ("arg2", pin_width),
                        ("arg3", pin_height),
                        ("arg4", first),
                        ("arg5", last),
                    ],
                );
                Status::new(Kind::Ok, text, true)
            }
            None => {
                let text = tr(
                    cx,
                    "tracking-frame-s-covers-the-selection",
                    count,
                    &[("arg1", first), ("arg2", last)],
                );
                Status::new(Kind::Ok, text, true)
            }
        }
    }

    /// Applies the parsed Power-Pin data to the active session in one `"Perspective tracking"` undo step.
    pub fn apply(&mut self, cx: &mut App) -> bool {
        if let Some(session) = editable_session_entity(cx) {
            session.update(cx, |doc, dcx| doc.commit_draft(dcx));
        }
        self.revalidate(cx);
        if !self.status.can_apply {
            return false;
        }
        let Some(pin) = parse_power_pin(self.data.as_bytes()) else {
            return false;
        };
        let Some(session_ent) = editable_session_entity(cx) else {
            return false;
        };
        let Some(media_handle) = cx.try_global::<MediaSessionHandle>().cloned() else {
            return false;
        };
        let (video_width, video_height, timebase) = {
            let media = media_handle.0.read(cx);
            let Some(video) = media.timeline().video() else {
                return false;
            };
            (
                video.width,
                video.height,
                exact_timebase_from_timecodes(media.timeline().timecodes()),
            )
        };
        let text_measure = cx
            .try_global::<ServiceRegistryGlobal>()
            .map(|reg| Arc::clone(reg.text_measure()))
            .filter(|tm| !tm.is_noop());

        let opts = TrackingOptions {
            relative_frame: self.relative_frame,
            org_mode: self.org_mode,
            fit_flat: self.fit_flat,
            move_clips: self.move_clips,
            scale_borders: self.scale_borders,
            video_width,
            video_height,
            measure: PerspectiveTextMeasure {
                port: text_measure.as_deref(),
                leased: None,
                falls_back_to_leased: None,
            },
        };

        let filter = ShownLines::now(cx);
        let shown = |id| filter.contains(id);
        let result = session_ent.update(cx, |doc_ent, doc_cx| {
            doc_ent.update_session(doc_cx, |session| {
                apply_tracking(session, &timebase, &pin, &opts, Some(&shown))
            })
        });
        if result.is_ok() {
            self.visible = false;
            true
        } else {
            let text = translate(cx, "tracking-a-line-can-t-be");
            self.status = Status::new(Kind::Error, text, true);
            false
        }
    }
}

/// Interactive wrapper around [`ShapesEdition`] syncing edits back into [`VisualToolsController`].
pub struct ShapesEditorState {
    edition: ShapesEdition,
}

impl ShapesEditorState {
    pub fn open(cx: &App) -> Self {
        let presets = cx
            .try_global::<VisualToolsHandle>()
            .map(|h| h.0.read(cx).shape_presets().to_vec())
            .unwrap_or_else(hikari_visual_tools::default_shape_presets);
        Self {
            edition: ShapesEdition::new(presets, 0),
        }
    }

    pub fn title(cx: &App) -> String {
        translate(cx, "visual-tools-edit-shapes-ecc46347").to_string()
    }

    pub fn edition(&self) -> &ShapesEdition {
        &self.edition
    }

    pub fn edition_mut(&mut self) -> &mut ShapesEdition {
        &mut self.edition
    }

    pub fn add_shape(&mut self, line_text: &str, tier: Tier, cx: &mut App) {
        self.edition.add_shape(line_text, tier);
        self.sync_to_controller(cx);
    }

    pub fn undo(&mut self, cx: &mut App) -> bool {
        let changed = self.edition.undo();
        if changed {
            self.sync_to_controller(cx);
        }
        changed
    }

    pub fn redo(&mut self, cx: &mut App) -> bool {
        let changed = self.edition.redo();
        if changed {
            self.sync_to_controller(cx);
        }
        changed
    }

    pub fn can_undo(&self) -> bool {
        self.edition.can_undo()
    }

    pub fn sync_to_controller(&self, cx: &mut App) {
        if let Some(handle) = cx.try_global::<VisualToolsHandle>().cloned() {
            let presets = self.edition.presets().to_vec();
            handle.0.update(cx, |ctrl, ccx| {
                ctrl.apply_shape_edition(presets, self.edition.renamed(), ccx);
            });
        }
    }
}

/// Interactive wrapper around [`AllTagsEdition`] syncing edits back into [`VisualToolsController`].
pub struct AllTagsEditorState {
    edition: AllTagsEdition,
}

impl AllTagsEditorState {
    pub fn open(cx: &App) -> Self {
        let settings = cx
            .try_global::<VisualToolsHandle>()
            .map(|h| h.0.read(cx).all_tags_settings().to_vec())
            .unwrap_or_else(hikari_visual_tools::default_all_tags);
        Self {
            edition: AllTagsEdition::new(settings, 0),
        }
    }

    pub fn title(cx: &App) -> String {
        translate(cx, "visual-tools-edit-tags-57277e64").to_string()
    }

    pub fn edition(&self) -> &AllTagsEdition {
        &self.edition
    }

    pub fn edition_mut(&mut self) -> &mut AllTagsEdition {
        &mut self.edition
    }

    pub fn add_tag(&mut self, tier: Tier, cx: &mut App) {
        self.edition.add_tag(tier);
        self.sync_to_controller(cx);
    }

    pub fn undo(&mut self, cx: &mut App) -> bool {
        let changed = self.edition.undo();
        if changed {
            self.sync_to_controller(cx);
        }
        changed
    }

    pub fn redo(&mut self, cx: &mut App) -> bool {
        let changed = self.edition.redo();
        if changed {
            self.sync_to_controller(cx);
        }
        changed
    }

    pub fn can_undo(&self) -> bool {
        self.edition.can_undo()
    }

    pub fn sync_to_controller(&self, cx: &mut App) {
        if let Some(handle) = cx.try_global::<VisualToolsHandle>().cloned() {
            let settings = self.edition.usable();
            handle.0.update(cx, |ctrl, ccx| {
                ctrl.apply_tags_edition(settings, self.edition.renamed(), ccx);
            });
        }
    }
}

/// Content model for the inline and full-screen "How this tool works" visual tool guide popover.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VisualToolGuideState {
    pub family: Family,
    pub title: String,
    pub hint: String,
    pub writes_tags: Option<&'static str>,
    pub writes_note: Option<String>,
    pub bullets: Vec<String>,
    pub guide_url: String,
}

impl VisualToolGuideState {
    /// Builds the localized guide card for `family`, resolving its online documentation link via `hikari-shell`.
    pub fn for_family(family: Family, cx: &App) -> Self {
        let title = translate(cx, family_tooltip_ftl(family)).to_string();
        let hint = translate(cx, family_hint_ftl(family)).to_string();
        let writes_tags: Option<&'static str> = match family {
            Family::Crosshair | Family::Position => Some("\\pos(x,y)"),
            Family::Move => Some("\\move(x1,y1,x2,y2,t1,t2)"),
            Family::Scale => Some("\\fscx \\fscy"),
            Family::RotationZ => Some("\\frz \\org(x,y)"),
            Family::RotationXY => Some("\\frx \\fry \\org(x,y)"),
            Family::RectangleClip => Some("\\clip(x1,y1,x2,y2) \\iclip(x1,y1,x2,y2)"),
            Family::VectorClip => Some("\\clip(m … l …)"),
            Family::Drawing => Some("{\\p1}m … l …"),
            Family::Perspective => Some("\\pos \\org \\frx \\fry \\frz \\fax \\fscx \\fscy"),
            Family::PositionShifter | Family::Hydra | Family::Gradient | Family::TextOnPath => None,
        };
        let writes_note_ftl: Option<&'static str> = match family {
            Family::Crosshair => Some("visual-tools-ctrl-click-writes-it"),
            Family::PositionShifter => Some("visual-tools-moves-the-positions-move-points"),
            Family::Hydra => Some("visual-tools-any-tag-from-its-list"),
            Family::Perspective => Some("visual-tools-and-the-border-and-shadow"),
            Family::Gradient => Some("visual-tools-copies-of-the-line-in"),
            Family::TextOnPath => Some("visual-tools-a-line-for-each-letter"),
            _ => None,
        };

        let bullet_ids: &[&'static str] = match family {
            Family::Crosshair => &[
                "visual-tools-a-cross-follows-the-pointer",
                "visual-tools-ctrl-click-or-middle-click",
            ],
            Family::Position => &[
                "visual-tools-drag-anywhere-on-the-picture",
                "visual-tools-shift-locks-the-drag-to",
                "visual-tools-a-right-click-puts-the",
                "visual-tools-set-position-by-rectangle-places",
            ],
            Family::Move => &[
                "visual-tools-the-left-button-sets-the",
                "visual-tools-start-and-end-take-their",
                "visual-tools-set-movement-using-2-points-05944a7a",
            ],
            Family::Scale => &[
                "visual-tools-left-drag-scales-the-width",
                "visual-tools-shift-drag-or-middle-drag",
                "visual-tools-set-scale-by-rectangle-scales",
            ],
            Family::RotationZ => &[
                "visual-tools-drag-round-the-origin-cross",
                "visual-tools-drag-the-cross-itself-to",
                "visual-tools-set-angle-from-2-points-a4d29775",
            ],
            Family::RotationXY => &[
                "visual-tools-left-drag-turns-the-text",
                "visual-tools-right-drag-turns-it-round",
                "visual-tools-drag-the-origin-cross-to",
            ],
            Family::RectangleClip => &[
                "visual-tools-drag-a-rectangle-on-the",
                "visual-tools-drag-its-edges-or-corners",
                "visual-tools-invert-clip-switches-between-showing",
            ],
            Family::VectorClip => &[
                "visual-tools-choose-a-mode-move-points",
                "visual-tools-click-to-add-points-and",
                "visual-tools-ctrl-click-selects-several-points",
                "visual-tools-in-freehand-hold-the-button",
                "visual-tools-invert-clip-switches-between-showing",
            ],
            Family::Drawing => &[
                "visual-tools-choose-a-mode-move-points",
                "visual-tools-click-to-add-points-and",
                "visual-tools-ctrl-click-selects-several-points",
                "visual-tools-in-freehand-hold-the-button",
                "visual-tools-or-pick-a-shape-and",
            ],
            Family::PositionShifter => &[
                "visual-tools-drag-to-move-everything-the",
                "visual-tools-shift-locks-the-drag-to",
                "visual-tools-or-type-an-amount-in",
            ],
            Family::Hydra => &[
                "visual-tools-choose-a-tag-in-the",
                "visual-tools-drag-sideways-on-the-picture",
                "visual-tools-set-add-multiply-and-gradient",
            ],
            Family::Perspective => &[
                "visual-tools-drag-a-square-corner-to",
                "visual-tools-drag-inside-the-text-to",
                "visual-tools-while-dragging-a-corner-shift",
                "visual-tools-a-double-click-brings-the",
            ],
            Family::Gradient => &[
                "visual-tools-choose-a-mode-then-drag",
                "visual-tools-drag-the-ends-and-the",
                "visual-tools-enter-applies-the-gradient-as",
            ],
            Family::TextOnPath => &[
                "visual-tools-give-the-line-a-vector",
                "visual-tools-drag-the-points-to-shape",
                "visual-tools-enter-applies-each-letter-becomes",
            ],
        };

        let bullets = bullet_ids
            .iter()
            .map(|id| translate(cx, id).to_string())
            .collect();
        let writes_note = writes_note_ftl.map(|id| translate(cx, id).to_string());
        let url = guide_url(GuideSurface::Panel, family_guide_id(family));

        Self {
            family,
            title,
            hint,
            writes_tags,
            writes_note,
            bullets,
            guide_url: url,
        }
    }

    /// Opens the tool's online guide URL via [`UserGuideRouter`] if installed.
    pub fn open_online_guide(&self, cx: &App) -> String {
        if let Some(router) = cx.try_global::<UserGuideRouter>() {
            router.open_surface(GuideSurface::Panel, family_guide_id(self.family))
        } else {
            self.guide_url.clone()
        }
    }
}

fn translate_row(cx: &App, ftl_id: &'static str, row: i32) -> String {
    let Some(i18n) = cx.try_global::<hikari_shell::I18nHandle>() else {
        return ftl_id.to_owned();
    };
    let mut args = hikari_i18n::FluentArgs::new();
    args.set("arg1", i64::from(row));
    i18n.0.read(cx).format(ftl_id, &args)
}

/// Copies the selected lines as CC Power Pin data, returning the toast text or the refusal.
pub fn copy_power_pin_track(cx: &mut App) -> Result<String, String> {
    let open_first = || translate(cx, "tracking-open-a-video-first-tracking").to_string();
    let Some(session_ent) = editable_session_entity(cx) else {
        return Err(open_first());
    };
    let Some(media_handle) = cx.try_global::<MediaSessionHandle>() else {
        return Err(open_first());
    };
    let media = media_handle.0.read(cx);
    let Some(video) = media.timeline().video() else {
        return Err(open_first());
    };
    let height = video.height;
    let timecodes = media.timeline().timecodes();
    let fps = match timecodes {
        Timecodes::Cfr {
            fps_num, fps_den, ..
        } if *fps_num > 0 && *fps_den > 0 => *fps_num as f64 / *fps_den as f64,
        Timecodes::Vfr {
            default_frame_ms, ..
        } if *default_frame_ms > 0.0 => 1000.0 / *default_frame_ms,
        _ => 0.0,
    };
    let timebase = exact_timebase_from_timecodes(timecodes);
    let text_measure = cx
        .try_global::<ServiceRegistryGlobal>()
        .map(|reg| Arc::clone(reg.text_measure()))
        .filter(|tm| !tm.is_noop());
    let measure = PerspectiveTextMeasure {
        port: text_measure.as_deref(),
        leased: None,
        falls_back_to_leased: None,
    };
    let filter = ShownLines::now(cx);
    let shown = |id| filter.contains(id);
    let derived = derive_power_pin_track(
        session_ent.read(cx).session(),
        &timebase,
        fps,
        height,
        measure,
        Some(&shown),
    );
    let text = derived.map_err(|f| match f.problem {
        PowerPinProblem::NoLines => translate(cx, "tracking-select-the-lines-to-copy").to_string(),
        PowerPinProblem::Overlap => {
            translate_row(cx, "tracking-line-overlaps-another-selected-line", f.row)
        }
        PowerPinProblem::Move => translate_row(cx, "tracking-line-has-move-which-a", f.row),
        PowerPinProblem::Unmeasured => translate_row(cx, "tracking-line-s-text-can-t", f.row),
    })?;
    let frames = parse_power_pin(&text).map_or(0, |pin| pin.frames.len());
    cx.write_to_clipboard(gpui::ClipboardItem::new_string(
        String::from_utf8_lossy(&text).into_owned(),
    ));
    Ok(translate_count(
        cx,
        "tracking-copied-frame-s-of-power",
        frames,
    ))
}
