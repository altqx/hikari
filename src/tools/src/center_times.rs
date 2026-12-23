use crate::retime::{US_PER_MS, ms_of};
use crate::timebase::LegacyTimebase;
use hikari_document::{Command, CommandRefusal, DocumentSession};
use hikari_subtitle::{DocumentTime, LineId, SharedLine};
use std::collections::BTreeSet;

/// The centisecond nearest the middle between the start of the frame at or after `ms` and the
/// frame before it; `ms` itself when no centisecond lies inside that frame; 0 for frame 0.
pub fn centered_time(timebase: &LegacyTimebase, ms: i32) -> i32 {
    let frame = timebase.frame_at(ms);
    if frame <= 0 {
        return 0;
    }
    let before = timebase.ms_at(frame - 1);
    let start = timebase.ms_at(frame);
    let centered = (before + (start - before) / 2 + 5) / 10 * 10;
    if centered > before && centered <= start {
        centered
    } else {
        ms
    }
}

/// Centers the start and end times of every selected line in one undo step.
pub fn center_times_in_frames(
    session: &mut DocumentSession,
    timebase: &LegacyTimebase,
) -> Result<(), CommandRefusal> {
    if session.draft_line().is_some() {
        session.commit_draft();
    }
    let selected = &session.selection().selected;
    let chosen: BTreeSet<LineId> = session
        .document()
        .lines()
        .filter(|l| selected.contains(&l.id))
        .map(|l| l.id)
        .collect();
    if chosen.is_empty() || timebase.is_empty() {
        return Err(CommandRefusal::Invalid);
    }
    let selection = session.selection().clone();
    let version = session.next_change_version();
    let mut changed = false;
    let command = Command::new(
        b"Centring times".to_vec(),
        session.revision(),
        chosen.clone(),
        false,
        |doc| {
            for &id in &chosen {
                let Some(existing) = doc.line(id) else {
                    return false;
                };
                let new_start = DocumentTime::from_microseconds(
                    i64::from(centered_time(timebase, ms_of(existing.start.value))) * US_PER_MS,
                );
                let new_end = DocumentTime::from_microseconds(
                    i64::from(centered_time(timebase, ms_of(existing.end.value))) * US_PER_MS,
                );
                if new_start != existing.start.value || new_end != existing.end.value {
                    changed = true;
                    let mut updated = (**existing).clone();
                    updated.start.value = new_start;
                    updated.end.value = new_end;
                    updated.edited = true;
                    updated.change_version = version;
                    doc.replace_line(SharedLine::new(updated));
                }
            }
            changed
        },
    );
    let ran = session.run_on_unlocked(command);
    if !changed {
        return Ok(());
    }
    ran?;
    session.set_selection(selection);
    Ok(())
}
