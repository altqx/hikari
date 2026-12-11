use std::collections::BTreeSet;

use hikari_document::{Command, CommandRefusal, DocumentSession};
use hikari_settings::{Settings, SettingsStorage, ids};
use hikari_subtitle::{Document, LinePayload};

/// Shared reading-speed and line-length thresholds for Grid, Editor, AI Shorten, and Problems.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReadingLimits {
    pub cps_warning: i32,
    pub cps_error: i32,
    pub line_length: i32,
    pub max_lines: i32,
}

impl Default for ReadingLimits {
    fn default() -> Self {
        Self {
            cps_warning: 15,
            cps_error: 30,
            line_length: 43,
            max_lines: 2,
        }
    }
}

/// Per-document Script Info overrides (`Hikari CPS Warning`, `Hikari CPS Error`, `Hikari Line Length`, `Hikari Max Lines`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScriptReadingLimits {
    pub cps_warning: Option<i32>,
    pub cps_error: Option<i32>,
    pub line_length: Option<i32>,
    pub max_lines: Option<i32>,
}

impl ScriptReadingLimits {
    pub const fn is_empty(&self) -> bool {
        self.cps_warning.is_none()
            && self.cps_error.is_none()
            && self.line_length.is_none()
            && self.max_lines.is_none()
    }

    /// Overlays any positive Script Info overrides onto `profile`.
    pub const fn over(&self, profile: ReadingLimits) -> ReadingLimits {
        ReadingLimits {
            cps_warning: match self.cps_warning {
                Some(v) => v,
                None => profile.cps_warning,
            },
            cps_error: match self.cps_error {
                Some(v) => v,
                None => profile.cps_error,
            },
            line_length: match self.line_length {
                Some(v) => v,
                None => profile.line_length,
            },
            max_lines: match self.max_lines {
                Some(v) => v,
                None => profile.max_lines,
            },
        }
    }
}

/// One Script Info key update (`None` removes the key).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScriptInfoWrite {
    pub key: Vec<u8>,
    pub value: Option<Vec<u8>>,
}

const KEY_CPS_WARNING: &[u8] = b"Hikari CPS Warning";
const KEY_CPS_ERROR: &[u8] = b"Hikari CPS Error";
const KEY_LINE_LENGTH: &[u8] = b"Hikari Line Length";
const KEY_MAX_LINES: &[u8] = b"Hikari Max Lines";

fn parse_positive_int(bytes: Option<&[u8]>) -> Option<i32> {
    let text = std::str::from_utf8(bytes?).ok()?;
    let value: i32 = text.parse().ok()?;
    (value > 0).then_some(value)
}

/// Returns a severity in `[0.0, 1.0]` matching Aegisub 3.5's Grid CPS tint gradient.
pub fn cps_severity(limits: &ReadingLimits, cps: i32) -> f64 {
    let from = limits.cps_warning;
    let to = from.max(limits.cps_error);
    if cps <= from {
        return 0.0;
    }
    (f64::from(cps - from + 1) / f64::from(to - from + 1)).min(1.0)
}

/// Reads the profile-level reading limits from [`Settings`], clamped to `1..=1000`.
pub fn profile_reading_limits<S: SettingsStorage>(settings: &Settings<S>) -> ReadingLimits {
    let clamp = |id: &str| settings.integer(id).clamp(1, 1000) as i32;
    ReadingLimits {
        cps_warning: clamp(ids::GRID_CPS_WARNING),
        cps_error: clamp(ids::GRID_CPS_ERROR),
        line_length: clamp(ids::GRID_LINE_LENGTH),
        max_lines: clamp(ids::GRID_MAX_LINES),
    }
}

/// Reads positive integer `Hikari *` reading-limit overrides from `document`'s Script Info.
pub fn script_reading_limits<L: LinePayload>(document: &Document<L>) -> ScriptReadingLimits {
    ScriptReadingLimits {
        cps_warning: parse_positive_int(document.script_info(KEY_CPS_WARNING)),
        cps_error: parse_positive_int(document.script_info(KEY_CPS_ERROR)),
        line_length: parse_positive_int(document.script_info(KEY_LINE_LENGTH)),
        max_lines: parse_positive_int(document.script_info(KEY_MAX_LINES)),
    }
}

/// Computes effective reading limits by overlaying `document`'s Script Info onto `profile`.
pub fn reading_limits<L: LinePayload>(
    document: &Document<L>,
    profile: ReadingLimits,
) -> ReadingLimits {
    script_reading_limits(document).over(profile)
}

/// Produces the four Script Info writes that set `limits`, or remove all four keys when `None`.
pub fn reading_limits_info(limits: Option<ReadingLimits>) -> Vec<ScriptInfoWrite> {
    let entries = [
        (KEY_CPS_WARNING, limits.map(|l| l.cps_warning)),
        (KEY_CPS_ERROR, limits.map(|l| l.cps_error)),
        (KEY_LINE_LENGTH, limits.map(|l| l.line_length)),
        (KEY_MAX_LINES, limits.map(|l| l.max_lines)),
    ];
    entries
        .into_iter()
        .map(|(key, val)| ScriptInfoWrite {
            key: key.to_vec(),
            value: val.map(|v| v.to_string().into_bytes()),
        })
        .collect()
}

/// Applies or clears per-document reading limits as one undo step; no-op when already matching.
pub fn apply_reading_limits(
    session: &mut DocumentSession,
    limits: Option<ReadingLimits>,
) -> Result<(), CommandRefusal> {
    let mut writes = reading_limits_info(limits);
    writes.retain(|w| session.document().script_info(&w.key) != w.value.as_deref());
    if writes.is_empty() {
        return Ok(());
    }
    let rev = session.revision();
    session.run(Command::new(
        b"Changing the subtitle header".to_vec(),
        rev,
        BTreeSet::new(),
        false,
        move |doc| {
            for w in &writes {
                let ok = match &w.value {
                    Some(v) => doc.set_script_info(&w.key, v.clone()),
                    None => doc.remove_script_info(&w.key),
                };
                if !ok {
                    return false;
                }
            }
            true
        },
    ))
}
