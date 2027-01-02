tracking-line = Line { $arg1 }

tracking-lines = Lines { $arg1 }–{ $arg2 }

tracking-paste-the-power-pin-data = Paste Power-Pin data exported from After Effects or Blender. Apply reads the four CC Power Pin corners.

tracking-this-isn-t-power-pin = Not valid Power-Pin data: no CC Power Pin corners found.

tracking-select-the-lines-to-track = Select the lines to track.

tracking-the-data-has-frame-s-0ec48f10 =
    { $count ->
        [one] The data covers { $count } frame, but the selection covers { $arg1 } ({ $arg2 }–{ $arg3 }). Select lines that span the tracked frames.
       *[other] The data covers { $count } frames, but the selection covers { $arg1 } ({ $arg2 }–{ $arg3 }). Select lines that span the tracked frames.
    }

tracking-no-selected-line-is-shown = No selected line is visible at frame { $arg1 }.

tracking-lines-overlap-but-line-isn = Selected lines overlap, but line { $arg1 } isn’t visible at frame { $arg2 }. Pick a frame where all lines are visible, or apply them one at a time.

tracking-tracked-at-but-the-video = Tracked at { $arg1 } × { $arg2 }, while the video is { $arg3 } × { $arg4 }. Corners will be scaled to fit.

tracking-frame-s-at-fps-tracked =
    { $count ->
        [one] { $count } frame at { $arg1 } fps, tracked at { $arg2 } × { $arg3 }. Covers the selection’s frames { $arg4 }–{ $arg5 }.
       *[other] { $count } frames at { $arg1 } fps, tracked at { $arg2 } × { $arg3 }. Covers the selection’s frames { $arg4 }–{ $arg5 }.
    }

tracking-frame-s-covers-the-selection =
    { $count ->
        [one] { $count } frame. Covers the selection’s frames { $arg1 }–{ $arg2 }.
       *[other] { $count } frames. Covers the selection’s frames { $arg1 }–{ $arg2 }.
    }

tracking-a-line-can-t-be = Couldn’t track a line: its text can’t be measured or the perspective plane folds over itself.

tracking-power-pin-data = Power-Pin data

tracking-relative-to-frame = Relative to frame

tracking-of-video-frame = of { $arg1 } · video frame { $arg2 }

tracking-origin = Origin

tracking-centre = Centre

tracking-no = No { $arg1 }

tracking-keep = Keep

tracking-fit-flat-lines-to-the = Fit flat lines to the plane first

tracking-move-clips-with-the-plane = Move clips with the plane

tracking-scale-outline-and-shadow = Scale outline and shadow

tracking-the-plane-is-saved-with = The plane is saved with each line, for the Perspective tool and Derive Perspective Track.

tracking-frames-3b0f5b9f = { $arg1 } · frames { $arg2 }–{ $arg3 }

tracking-the-lines-changed = These lines changed after they were read.

tracking-the-lines-are-gone = These lines are no longer in the document.

tracking-the-video-changed = The video changed after these lines were read.

tracking-the-lines-are-in-another-tab = These lines are in a tab that isn’t shown.

tracking-read-the-lines-again = Read the lines again

tracking-use-the-selected-lines = Use the selected lines

tracking-use-the-current-frame = Use the current frame

tracking-the-video-is-on-no-frame = The video isn’t on a frame of these lines.

tracking-applied-to-line-s =
    { $count ->
        [one] Applied to { $count } line.
       *[other] Applied to { $count } lines.
    }

tracking-apply = Apply

tracking-cancel = Cancel

tracking-position = Position

tracking-scale = Scale

tracking-rotation = Rotation

tracking-select-two-or-more-lines-4fb3b220 = Select at least two consecutive single-frame lines.

tracking-line-isn-t-the-next = Line { $arg1 } doesn’t continue the sign: each line must span one frame immediately after the previous one, with matching text and layer.

tracking-line-is-animated-t-move = Line { $arg1 } is animated (\t, \move, \fad or karaoke). Only static per-frame lines can be extended.

tracking-line-has-no-pos = Line { $arg1 } has no \pos.

tracking-the-video-has-fewer-than =
    { $count ->
        [one] The video has fewer than { $count } frame before line { $arg1 }.
       *[other] The video has fewer than { $count } frames before line { $arg1 }.
    }

tracking-the-lines-can-t-be = Couldn’t extend these lines.

tracking-paste-the-after-effects-keyframe = Paste After Effects keyframe data exported from Mocha or Blender. Apply reads Position, Scale and Rotation.

tracking-this-isn-t-motion-data-6850763b = Not valid motion data: no After Effects Position, Scale and Rotation keyframes found.

tracking-the-data-starts-at-frame = Data starts at frame { $arg1 }, past the end of the selection. Choose an earlier start frame.

tracking-frame-s-of-data-for =
    { $count ->
        [one] { $count } frame of data for { $arg1 } frames: { $arg2 } extrapolated before, { $arg3 } after.
       *[other] { $count } frames of data for { $arg1 } frames: { $arg2 } extrapolated before, { $arg3 } after.
    }

tracking-fits-poorly-at-the-start = { $arg1 } fits poorly at the start; check frames { $arg2 }–{ $arg3 }.

tracking-fits-poorly-at-the-end = { $arg1 } fits poorly at the end; check frames { $arg2 }–{ $arg3 }.

tracking-the-data-has-frame-s-4298a4da =
    { $count ->
        [one] The data covers { $count } frame, but the selection covers { $arg1 } ({ $arg2 }–{ $arg3 }). Select lines spanning the tracked frames, or enable extrapolation.
       *[other] The data covers { $count } frames, but the selection covers { $arg1 } ({ $arg2 }–{ $arg3 }). Select lines spanning the tracked frames, or enable extrapolation.
    }

tracking-paste-the-data-the-clips = Paste separate tracking data for clips.

tracking-this-isn-t-motion-data-a6dbd2ac = Not valid motion data.

tracking-the-clip-data-has-frame =
    { $count ->
        [one] The clip data has { $count } frame; the motion data has { $arg1 }.
       *[other] The clip data has { $count } frames; the motion data has { $arg1 }.
    }

tracking-frame-s-moves-the-clips =
    { $count ->
        [one] { $count } frame. Moves the clips from frame { $arg1 }.
       *[other] { $count } frames. Moves the clips from frame { $arg1 }.
    }

tracking-the-data-doesn-t-cover = The data doesn’t cover all frames of the selected lines.


tracking-no-selected-line-has-motion = No selected line has motion data to revert.

tracking-open-a-video-first-motion = Open a video first (motion data is per frame).

tracking-select-two-or-more-lines-770875cd = Select at least two frame-by-frame lines of the same sign.

tracking-line-doesn-t-follow-on = Line { $arg1 } doesn’t follow the previous line with the same text and layer.

tracking-line-has-no-pos-or = Line { $arg1 } has no \pos or \move.

tracking-copied-frame-s-of-motion =
    { $count ->
        [one] Copied { $count } frame of motion data
       *[other] Copied { $count } frames of motion data
    }

tracking-open-a-video-first-tracking = Open a video first (tracking data is per frame).

tracking-select-the-lines-to-copy = Select the lines to copy.

tracking-line-overlaps-another-selected-line = Line { $arg1 } overlaps another selected line. Copy one sign at a time.

tracking-line-has-move-which-a = Line { $arg1 } uses \move, which isn’t supported in a Power-Pin track.

tracking-line-s-text-can-t = Couldn’t measure text on line { $arg1 }.

tracking-copied-frame-s-of-power =
    { $count ->
        [one] Copied { $count } frame of Power-Pin data
       *[other] Copied { $count } frames of Power-Pin data
    }

tracking-extrapolated-move-on-line-s =
    { $count ->
        [one] Extrapolated \move on { $count } line
       *[other] Extrapolated \move on { $count } lines
    }

tracking-no-selected-line-has-a = No selected line has a timed \move tag.

tracking-fits-the-frames-of-the-track =
    { $count ->
        [one] Fits position, scale and rotation over the { $count } frame of the motion data (degree { $arg1 }, error { $arg2 } px).
       *[other] Fits position, scale and rotation over the { $count } frames of the motion data (degree { $arg1 }, error { $arg2 } px).
    }

tracking-fits-position-scale-and-rotation =
    { $count ->
        [one] Fits position, scale and rotation over the { $count } selected line (degree { $arg1 }, error { $arg2 } px).
       *[other] Fits position, scale and rotation over the { $count } selected lines (degree { $arg1 }, error { $arg2 } px).
    }

tracking-fits-poorly-error-check-the = { $arg1 } fits poorly (error { $arg2 }); check the new frames.

tracking-the-file-is-too-large = File is too large to be motion data.

tracking-could-not-read-the-file = Couldn’t read file: { $arg1 }

tracking-paste = Paste

tracking-open-file = Open file…

tracking-open-tracking-data = Open tracking data

tracking-tracking-data-txt = Tracking data (*.txt)

tracking-apply-motion-data = Apply motion data

tracking-motion-data = Motion data

tracking-clip-data = Clip data

tracking-follow = Follow

tracking-absolute = Absolute

tracking-position-x = Position x

tracking-position-y = Position y

tracking-outline = Outline

tracking-shadow = Shadow

tracking-blur = Blur

tracking-blur-factor-percent = Blur factor (%)

tracking-clips = Clips

tracking-rect-clips = Rect clips

tracking-vector-clips = Vector clips

tracking-rect-to-vector = Rect to vector

tracking-clips-only = Clips only

tracking-track-clips-with-other-data = Use separate tracking data for clips

tracking-bake-transforms-and-fades = Bake transforms and fades

tracking-one-line-with-and = One line with { $arg1 } and { $arg2 }

tracking-extrapolate-past-the-data = Extrapolate past the data

tracking-data-starts-at-frame = Data starts at frame

tracking-extend-tracked-lines = Extend tracked lines

tracking-add = Add

tracking-frames-to-add = Frames to add

tracking-frames-00d2b19d = frames

tracking-before-the-first-line = before the first line

tracking-after-the-last-line = after the last line

tracking-where-to-add-them = Where to add them

tracking-move-the-origin = Move the origin ({ $arg1 })

tracking-extend = Extend

tracking-apply-power-pin-data = Apply Power-Pin data
