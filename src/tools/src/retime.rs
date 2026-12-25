use hikari_document::{Command, CommandRefusal, DocumentSession, SubtitleDocument};
use hikari_subtitle::{DocumentTime, LineId, SharedLine, SubtitleFormat, TimeField};
use std::collections::{BTreeMap, BTreeSet};

pub const US_PER_MS: i64 = 1000;

pub fn ms_of(t: DocumentTime) -> i32 {
    (t.microseconds() / US_PER_MS) as i32
}

pub fn zero_it(ms: i32) -> i32 {
    (ms / 10) * 10
}

pub fn micro_dvd_fps(document: &SubtitleDocument) -> Option<f64> {
    if document.parts().format != SubtitleFormat::MicroDvd {
        return None;
    }
    let Some(rate) = document.parts().frame_rate else {
        return Some(0.0);
    };
    Some(rate.numerator as f64 / rate.denominator as f64)
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Retime {
    pub start_ms: Option<i32>,
    pub end_ms: Option<i32>,
}

fn apply_time(field: &mut TimeField, frame: &mut Option<i64>, ms: i32, fps: Option<f64>) {
    let clamped = ms.max(0);
    field.value = DocumentTime::from_microseconds(i64::from(clamped) * US_PER_MS);
    if let Some(fps) = fps
        && fps > 0.0
    {
        *frame = Some(((clamped as f32) * ((fps as f32) / 1000.0)).ceil() as i64);
    }
}

pub fn retime(
    session: &mut DocumentSession,
    name: &[u8],
    times: &BTreeMap<LineId, Retime>,
) -> Result<bool, CommandRefusal> {
    let touches: BTreeSet<LineId> = times.keys().copied().collect();
    let fps = micro_dvd_fps(session.document());
    let selection = session.selection().clone();
    let version = session.next_change_version();
    let mut changed = false;
    let mut unchanged = false;
    let command = Command::new(name.to_vec(), session.revision(), touches, false, |doc| {
        for (&id, t) in times {
            let Some(existing) = doc.line(id) else {
                return false;
            };
            let before = (
                existing.start.value,
                existing.end.value,
                existing.start_frame(),
                existing.end_frame(),
            );
            let mut updated = (**existing).clone();
            if let Some(start) = t.start_ms {
                let mut frame = updated.start_frame();
                apply_time(&mut updated.start, &mut frame, start, fps);
                updated.set_start_frame(frame);
            }
            if let Some(end) = t.end_ms {
                let mut frame = updated.end_frame();
                apply_time(&mut updated.end, &mut frame, end, fps);
                updated.set_end_frame(frame);
            }
            let after = (
                updated.start.value,
                updated.end.value,
                updated.start_frame(),
                updated.end_frame(),
            );
            if before != after {
                changed = true;
                updated.edited = true;
                updated.change_version = version;
                doc.replace_line(SharedLine::new(updated));
            }
        }
        unchanged = !changed;
        changed
    });
    let ran = session.run_on_unlocked(command);
    if unchanged {
        return Ok(false);
    }
    ran?;
    session.set_selection(selection);
    Ok(true)
}
