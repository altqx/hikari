use hikari_document::{CommandRefusal, DocumentSession};

use crate::{
    ExtendAt, ExtendFailure, ExtendProblem, FrameTimes, MotionOptions, MotionProblem, Track,
    apply_motion, check_extend, check_motion, derive_motion, extend_track, extend_tracked_lines,
    extrapolate_moves, parse, revert_motion, write,
};

/// Availability flags for the Motion Data actions in the Subtitle menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MotionActionState {
    pub apply_enabled: bool,
    pub copy_enabled: bool,
    pub extend_enabled: bool,
    pub revert_enabled: bool,
    pub extrapolate_move_enabled: bool,
}

/// Computes action enablement from whether a video timebase and document selection are present.
pub fn motion_action_state(
    session: Option<&DocumentSession>,
    frame_times: Option<&FrameTimes>,
) -> MotionActionState {
    let has_selection = session.is_some_and(|s| !s.selection().selected.is_empty());
    let has_video = frame_times.is_some_and(|ft| ft.fps() > 0.0);
    MotionActionState {
        apply_enabled: has_selection && has_video,
        copy_enabled: has_selection && has_video,
        extend_enabled: has_selection && has_video,
        revert_enabled: has_selection,
        extrapolate_move_enabled: has_selection,
    }
}

/// Returns the frame span count of the selected lines under `frame_times`, or `0` if invalid.
pub fn selected_motion_frames(session: &DocumentSession, frame_times: &FrameTimes) -> i32 {
    check_motion(session, frame_times, 0, None).frames
}

/// Interactive state for the Apply Motion Data dialog.
#[derive(Clone, Debug)]
pub struct MotionDataDialogState {
    pub visible: bool,
    pub text: String,
    pub options: MotionOptions,
    pub extrapolate: bool,
    pub status: String,
    pub apply_enabled: bool,
    pub extrapolate_enabled: bool,
    parsed: Option<Track>,
    needed_frames: i32,
}

impl MotionDataDialogState {
    /// Opens the dialog pre-filled with `clipboard_text` when it parses as After Effects keyframe data.
    pub fn open(clipboard_text: &str, session: &DocumentSession, frame_times: &FrameTimes) -> Self {
        let initial_text = if parse(clipboard_text.as_bytes()).is_some() {
            clipboard_text.to_owned()
        } else {
            String::new()
        };
        let mut state = Self {
            visible: true,
            text: initial_text,
            options: MotionOptions::default(),
            extrapolate: false,
            status: String::new(),
            apply_enabled: false,
            extrapolate_enabled: false,
            parsed: None,
            needed_frames: 0,
        };
        state.revalidate(session, frame_times);
        state
    }

    pub fn set_text(
        &mut self,
        text: impl Into<String>,
        session: &DocumentSession,
        frame_times: &FrameTimes,
    ) {
        self.text = text.into();
        self.revalidate(session, frame_times);
    }

    pub fn set_extrapolate(
        &mut self,
        extrapolate: bool,
        session: &DocumentSession,
        frame_times: &FrameTimes,
    ) {
        self.extrapolate = extrapolate;
        self.revalidate(session, frame_times);
    }

    pub fn revalidate(&mut self, session: &DocumentSession, frame_times: &FrameTimes) {
        self.parsed = parse(self.text.as_bytes());
        let Some(ref track) = self.parsed else {
            self.apply_enabled = false;
            self.extrapolate_enabled = false;
            self.status = if self.text.trim().is_empty() {
                "Paste motion data to apply.".to_owned()
            } else {
                "Could not parse motion data.".to_owned()
            };
            return;
        };
        let check = check_motion(session, frame_times, track.frames(), None);
        self.needed_frames = check.frames;
        match check.problem {
            None => {
                self.extrapolate_enabled = false;
                self.apply_enabled = true;
                self.status = format!("Ready ({} frames).", check.frames);
            }
            Some(MotionProblem::Length) => {
                let short = track.frames() < check.frames && track.frames() >= 2;
                self.extrapolate_enabled = short;
                self.apply_enabled = short && self.extrapolate;
                self.status = if short {
                    format!(
                        "Data has {} frames, selection needs {}; enable extrapolate to extend.",
                        track.frames(),
                        check.frames
                    )
                } else {
                    format!(
                        "Data has {} frames, selection needs {}.",
                        track.frames(),
                        check.frames
                    )
                };
            }
            Some(MotionProblem::NoLines) => {
                self.extrapolate_enabled = false;
                self.apply_enabled = false;
                self.status = "Select at least one line.".to_owned();
            }
            Some(MotionProblem::NotTracked) => {
                self.extrapolate_enabled = false;
                self.apply_enabled = false;
                self.status = "Selection has no tracked lines.".to_owned();
            }
        }
    }

    pub fn apply(
        &mut self,
        session: &mut DocumentSession,
        frame_times: &FrameTimes,
    ) -> Result<(), CommandRefusal> {
        self.revalidate(session, frame_times);
        if !self.apply_enabled {
            return Err(CommandRefusal::Invalid);
        }
        let Some(ref track) = self.parsed else {
            return Err(CommandRefusal::Invalid);
        };
        let effective = if self.extrapolate && track.frames() < self.needed_frames {
            extend_track(track, 0, self.needed_frames - track.frames()).track
        } else {
            track.clone()
        };
        apply_motion(session, frame_times, &effective, &self.options, None)?;
        self.visible = false;
        Ok(())
    }
}

/// Derives motion data from the selected frame-by-frame lines and encodes it as After Effects text.
pub fn copy_motion_data(session: &DocumentSession, frame_times: &FrameTimes) -> Option<String> {
    let track = derive_motion(session, frame_times, None).ok()?;
    String::from_utf8(write(&track)).ok()
}

/// Interactive state for the Extend Tracked Lines dialog.
#[derive(Clone, Debug)]
pub struct ExtendTrackingDialogState {
    pub visible: bool,
    pub frames: i32,
    pub at: ExtendAt,
    pub status: String,
    pub apply_enabled: bool,
}

impl ExtendTrackingDialogState {
    pub fn open(session: &DocumentSession, frame_times: &FrameTimes) -> Self {
        let mut state = Self {
            visible: true,
            frames: 1,
            at: ExtendAt::Start,
            status: String::new(),
            apply_enabled: false,
        };
        state.revalidate(session, frame_times);
        state
    }

    pub fn set_frames(&mut self, frames: i32, session: &DocumentSession, frame_times: &FrameTimes) {
        self.frames = frames;
        self.revalidate(session, frame_times);
    }

    pub fn set_at(&mut self, at: ExtendAt, session: &DocumentSession, frame_times: &FrameTimes) {
        self.at = at;
        self.revalidate(session, frame_times);
    }

    pub fn revalidate(&mut self, session: &DocumentSession, frame_times: &FrameTimes) {
        match check_extend(session, frame_times, self.frames, self.at, None) {
            Ok(fits) => {
                let max_deg = fits.iter().map(|f| f.degree()).max().unwrap_or(1);
                self.apply_enabled = true;
                self.status = format!("Fit degree {max_deg}.");
            }
            Err(err) => {
                self.apply_enabled = false;
                self.status = match err.problem {
                    ExtendProblem::TooFewLines => "Not enough tracked lines to fit.".to_owned(),
                    ExtendProblem::NotFrameByFrame => "Selection is not frame-by-frame.".to_owned(),
                    ExtendProblem::Animated => "Line has an animation tag.".to_owned(),
                    ExtendProblem::NoPosition => "Line has no position tag.".to_owned(),
                    ExtendProblem::BeforeVideo => "Extension reaches before the video.".to_owned(),
                    ExtendProblem::Refused => "Extension was refused.".to_owned(),
                };
            }
        }
    }

    pub fn apply(
        &mut self,
        session: &mut DocumentSession,
        frame_times: &FrameTimes,
    ) -> Result<(), ExtendFailure> {
        extend_tracked_lines(session, frame_times, self.frames, self.at, false, None)?;
        self.visible = false;
        Ok(())
    }
}

/// Reverts tracked lines in `session` back to their original pre-tracking lines.
pub fn trigger_revert_motion(session: &mut DocumentSession) -> Result<(), CommandRefusal> {
    revert_motion(session, None)
}

/// Extrapolates `\move` across the selected lines in `session`.
pub fn trigger_extrapolate_move(session: &mut DocumentSession) -> Result<i32, CommandRefusal> {
    extrapolate_moves(session, None)
}
