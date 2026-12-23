tracking-line = Line { $arg1 }

tracking-lines = Lines { $arg1 }–{ $arg2 }

tracking-paste-the-power-pin-data = Paste the Power-Pin data exported from After Effects or Blender. Apply reads the four CC Power Pin corners.

tracking-this-isn-t-power-pin = This isn’t Power-Pin data: no CC Power Pin corners were found.

tracking-select-the-lines-to-track = Select the lines to track.

tracking-the-data-has-frame-s-0ec48f10 =
    { $count ->
        [one] The data has { $count } frame, but the selected lines cover { $arg1 } ({ $arg2 }–{ $arg3 }). Select lines that span the tracked frames.
       *[other] The data has { $count } frames, but the selected lines cover { $arg1 } ({ $arg2 }–{ $arg3 }). Select lines that span the tracked frames.
    }

tracking-no-selected-line-is-shown = No selected line is shown at frame { $arg1 }.

tracking-lines-overlap-but-line-isn = Lines overlap, but line { $arg1 } isn’t shown at frame { $arg2 }. Pick a frame every line shows, or apply them one at a time.

tracking-tracked-at-but-the-video = Tracked at { $arg1 } × { $arg2 }, but the video is { $arg3 } × { $arg4 }. The corners are scaled to the video.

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

tracking-a-line-can-t-be = A line can’t be tracked: its text can’t be measured or the plane folds it.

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

tracking-apply = Apply

tracking-cancel = Cancel

tracking-position = Position

tracking-scale = Scale

tracking-rotation = Rotation

tracking-select-two-or-more-lines-4fb3b220 = Select two or more lines, one a frame.

tracking-line-isn-t-the-next = Line { $arg1 } isn’t the next frame of the sign: each line must cover one frame and follow on from the one before, with the same text and layer.

tracking-line-is-animated-t-move = Line { $arg1 } is animated (\t, \move, \fad or karaoke). Extend lines that hold still on each frame.

tracking-line-has-no-pos = Line { $arg1 } has no \pos.

tracking-the-video-has-fewer-than =
    { $count ->
        [one] The video has fewer than { $count } frame before line { $arg1 }.
       *[other] The video has fewer than { $count } frames before line { $arg1 }.
    }

tracking-the-lines-can-t-be = The lines can’t be extended.

tracking-paste-the-after-effects-keyframe = Paste the After Effects keyframe data exported from Mocha or Blender. Apply reads its Position, Scale and Rotation.

tracking-this-isn-t-motion-data-6850763b = This isn’t motion data: no After Effects keyframe data with Position, Scale and Rotation was found.

tracking-the-data-starts-at-frame = The data starts at frame { $arg1 } and runs past the selection’s last frame. Pick an earlier start.

tracking-frame-s-of-data-for =
    { $count ->
        [one] { $count } frame of data for { $arg1 } frames: { $arg2 } extrapolated before, { $arg3 } after.
       *[other] { $count } frames of data for { $arg1 } frames: { $arg2 } extrapolated before, { $arg3 } after.
    }

tracking-fits-poorly-at-the-start = { $arg1 } fits poorly at the start; check frames { $arg2 }–{ $arg3 }.

tracking-fits-poorly-at-the-end = { $arg1 } fits poorly at the end; check frames { $arg2 }–{ $arg3 }.

tracking-the-data-has-frame-s-4298a4da =
    { $count ->
        [one] The data has { $count } frame, but the selected lines cover { $arg1 } ({ $arg2 }–{ $arg3 }). Select lines that span the tracked frames, or extrapolate.
       *[other] The data has { $count } frames, but the selected lines cover { $arg1 } ({ $arg2 }–{ $arg3 }). Select lines that span the tracked frames, or extrapolate.
    }

tracking-paste-the-data-the-clips = Paste the data the clips follow.

tracking-this-isn-t-motion-data-a6dbd2ac = This isn’t motion data.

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

tracking-the-data-doesn-t-cover = The data doesn’t cover the selected lines’ frames.

tracking-a-selected-line-has-an-effect = A selected line already has an effect, such as a gradient. Bake or remove it first.

tracking-no-selected-line-has-motion = No selected line has motion data to revert.

tracking-open-a-video-first-motion = Open a video first: motion data is per frame.

tracking-select-two-or-more-lines-770875cd = Select two or more lines of one sign, frame by frame.

tracking-line-doesn-t-follow-on = Line { $arg1 } doesn’t follow on from the line before with the same text and layer.

tracking-line-has-no-pos-or = Line { $arg1 } has no \pos or \move.

tracking-copied-frame-s-of-motion =
    { $count ->
        [one] Copied { $count } frame of motion data
       *[other] Copied { $count } frames of motion data
    }

tracking-open-a-video-first-tracking = Open a video first: tracking data is per frame.

tracking-select-the-lines-to-copy = Select the lines to copy.

tracking-line-overlaps-another-selected-line = Line { $arg1 } overlaps another selected line. Copy one sign at a time.

tracking-line-has-move-which-a = Line { $arg1 } has \move, which a Power-Pin track can’t hold.

tracking-line-s-text-can-t = Line { $arg1 }’s text can’t be measured.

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

tracking-no-selected-line-has-a = No selected line has a \move with start and end times.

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

tracking-the-file-is-too-large = The file is too large to be motion data.

tracking-could-not-read-the-file = Could not read the file: { $arg1 }

tracking-paste = Paste

tracking-open-file = Open file…

tracking-open-tracking-data = Open tracking data

tracking-tracking-data-txt = Tracking data (*.txt)

tracking-all-files = All files (*)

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

tracking-blur-factor-percent = Blur factor, percent

tracking-clips = Clips

tracking-rect-clips = Rect clips

tracking-vector-clips = Vector clips

tracking-rect-to-vector = Rect to vector

tracking-clips-only = Clips only

tracking-track-clips-with-other-data = Track clips with other data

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
