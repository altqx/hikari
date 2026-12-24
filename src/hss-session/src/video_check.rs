//! The video a `.hss` was timed to, and what differs in another one.

use crate::binding::HssBinding;
use hikari_document::{DocumentSession, SubtitleDocument};
use hikari_hss::{VideoCheck, parse_hss_number};
use hikari_subtitle::{DocumentTime, NativeSource};
use std::sync::Arc;

const CLOSEST_RATES: f64 = 0.0005;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum VideoDifference {
    Frames {
        now: u64,
        was: u64,
    },
    Rate {
        now: f64,
        was: f64,
    },
    Length {
        now: DocumentTime,
        was: DocumentTime,
    },
}

fn rate_of(check: &VideoCheck) -> Option<f64> {
    let rate = match check.fps.split_once('/') {
        Some((frames, seconds)) => parse_hss_number(frames)? / parse_hss_number(seconds)?,
        None => parse_hss_number(&check.fps)?,
    };
    (rate.is_finite() && rate > 0.0).then_some(rate)
}

/// The first of the frames, the frame rate and the length that isn't as `was` says.
pub fn video_difference(was: &VideoCheck, now: &VideoCheck) -> Option<VideoDifference> {
    if was.frames != now.frames {
        return Some(VideoDifference::Frames {
            now: now.frames,
            was: was.frames,
        });
    }
    let (rate_was, rate_now) = (rate_of(was)?, rate_of(now)?);
    let rounding = CLOSEST_RATES.max(2.0 / was.frames.max(1) as f64);
    if (rate_now / rate_was - 1.0).abs() > rounding {
        return Some(VideoDifference::Rate {
            now: rate_now,
            was: rate_was,
        });
    }
    let apart = now.duration.microseconds() - was.duration.microseconds();
    let two_frames = 2_000_000.0 / rate_was;
    (apart.abs() as f64 > two_frames).then_some(VideoDifference::Length {
        now: now.duration,
        was: was.duration,
    })
}

fn with_check(binding: &HssBinding, check: &VideoCheck) -> Option<HssBinding> {
    let held = binding.hss.header.video_check.as_ref();
    if binding.hss.is_read_only() || held == Some(check) {
        return None;
    }
    let mut changed = binding.clone();
    let header = &mut Arc::make_mut(&mut changed.hss).header;
    header.video_check = Some(check.clone());
    header.meta.edited = true;
    Some(changed)
}

impl HssBinding {
    pub fn video_check(&self) -> Option<&VideoCheck> {
        self.hss.header.video_check.as_ref()
    }
}

/// Times the `.hss` Document to another video. Run it in a Command, so that undo brings the earlier one back.
pub fn set_video_check(document: &mut SubtitleDocument, check: &VideoCheck) -> bool {
    let changed = HssBinding::of(document).and_then(|binding| with_check(binding, check));
    let is_changed = changed.is_some();
    if let Some(changed) = changed {
        document.set_native(Some(NativeSource::new(changed)));
    }
    is_changed
}

/// Notes the first video opened with a `.hss`, without an undo step. The next save writes it.
pub fn note_first_video(session: &mut DocumentSession, check: &VideoCheck) -> bool {
    let is_first =
        HssBinding::of(session.document()).is_some_and(|binding| binding.video_check().is_none());
    is_first
        && session.amend_native(|native| {
            let binding = native.get::<HssBinding>()?;
            let without = binding.video_check().is_none().then_some(binding)?;
            Some(NativeSource::new(with_check(without, check)?))
        })
}
