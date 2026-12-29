use hikari_document::{Command, CommandRefusal, DocumentSession, SubtitleDocument};
use hikari_editor_core::micro_dvd_field_time;
use hikari_subtitle::{DocumentTime, FrameRate, LineId, SharedLine, SubtitleFormat, TimeField};
use std::collections::{BTreeMap, BTreeSet};

pub const US_PER_MS: i64 = 1000;

pub fn ms_of(t: DocumentTime) -> i32 {
    (t.microseconds() / US_PER_MS) as i32
}

pub fn zero_it(ms: i32) -> i32 {
    (ms / 10) * 10
}

pub fn micro_dvd_rate(document: &SubtitleDocument) -> Result<Option<FrameRate>, CommandRefusal> {
    if document.parts().format != SubtitleFormat::MicroDvd {
        return Ok(None);
    }
    match document.parts().frame_rate {
        Some(rate) if rate.numerator > 0 && rate.denominator > 0 => Ok(Some(rate)),
        _ => Err(CommandRefusal::Invalid),
    }
}

pub fn micro_dvd_frame(ms: i32, rate: Option<FrameRate>) -> Option<i64> {
    micro_dvd_field_time(i64::from(ms), rate).map(|time| time.frame)
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Retime {
    pub start_ms: Option<i32>,
    pub end_ms: Option<i32>,
}

fn apply_time(field: &mut TimeField, frame: &mut Option<i64>, ms: i32, rate: Option<FrameRate>) {
    let clamped = ms.max(0);
    field.value = DocumentTime::from_microseconds(i64::from(clamped) * US_PER_MS);
    *frame = micro_dvd_frame(clamped, rate).or(*frame);
}

pub fn retime(
    session: &mut DocumentSession,
    name: &[u8],
    times: &BTreeMap<LineId, Retime>,
) -> Result<bool, CommandRefusal> {
    let touches: BTreeSet<LineId> = times.keys().copied().collect();
    let rate = micro_dvd_rate(session.document()).unwrap_or_default();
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
                apply_time(&mut updated.start, &mut frame, start, rate);
                updated.set_start_frame(frame);
            }
            if let Some(end) = t.end_ms {
                let mut frame = updated.end_frame();
                apply_time(&mut updated.end, &mut frame, end, rate);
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
