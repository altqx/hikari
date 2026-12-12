use hikari_document::{Command, CommandRefusal, DocumentSession, SubtitleDocument};
use hikari_settings::{Settings, SettingsStorage};
use std::collections::BTreeSet;

const CPS_WARNING_KEY: &[u8] = b"Hikari CPS Warning";
const CPS_ERROR_KEY: &[u8] = b"Hikari CPS Error";
const LINE_LENGTH_KEY: &[u8] = b"Hikari Line Length";
const MAX_LINES_KEY: &[u8] = b"Hikari Max Lines";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ScriptReadingLimits {
    pub cps_warning: Option<i32>,
    pub cps_error: Option<i32>,
    pub line_length: Option<i32>,
    pub max_lines: Option<i32>,
}

impl ScriptReadingLimits {
    pub fn is_empty(&self) -> bool {
        self.cps_warning.is_none()
            && self.cps_error.is_none()
            && self.line_length.is_none()
            && self.max_lines.is_none()
    }

    pub fn over(&self, profile: ReadingLimits) -> ReadingLimits {
        ReadingLimits {
            cps_warning: self.cps_warning.unwrap_or(profile.cps_warning),
            cps_error: self.cps_error.unwrap_or(profile.cps_error),
            line_length: self.line_length.unwrap_or(profile.line_length),
            max_lines: self.max_lines.unwrap_or(profile.max_lines),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptInfoWrite {
    pub key: Vec<u8>,
    pub value: Option<Vec<u8>>,
}

/// 0 up to the warning level, rising to 1 at the error level.
pub fn cps_severity(limits: ReadingLimits, cps: i32) -> f64 {
    let from = limits.cps_warning;
    let to = from.max(limits.cps_error);
    if cps <= from {
        return 0.0;
    }
    (f64::from(cps - from + 1) / f64::from(to - from + 1)).min(1.0)
}

pub fn profile_reading_limits<S: SettingsStorage>(settings: &Settings<S>) -> ReadingLimits {
    ReadingLimits {
        cps_warning: settings.integer("grid.cpsWarning").clamp(1, 1000) as i32,
        cps_error: settings.integer("grid.cpsError").clamp(1, 1000) as i32,
        line_length: settings.integer("grid.lineLength").clamp(1, 1000) as i32,
        max_lines: settings.integer("grid.maxLines").clamp(1, 1000) as i32,
    }
}

fn positive(text: Option<&[u8]>) -> Option<i32> {
    let text = text?;
    let s = std::str::from_utf8(text).ok()?;
    let value = s.parse::<i32>().ok()?;
    (value > 0).then_some(value)
}

pub fn script_reading_limits(document: &SubtitleDocument) -> ScriptReadingLimits {
    ScriptReadingLimits {
        cps_warning: positive(document.script_info(CPS_WARNING_KEY)),
        cps_error: positive(document.script_info(CPS_ERROR_KEY)),
        line_length: positive(document.script_info(LINE_LENGTH_KEY)),
        max_lines: positive(document.script_info(MAX_LINES_KEY)),
    }
}

pub fn reading_limits(document: &SubtitleDocument, profile: ReadingLimits) -> ReadingLimits {
    script_reading_limits(document).over(profile)
}

pub fn reading_limits_info(limits: Option<ReadingLimits>) -> Vec<ScriptInfoWrite> {
    let entry = |key: &[u8], value: Option<i32>| ScriptInfoWrite {
        key: key.to_vec(),
        value: value.map(|v| v.to_string().into_bytes()),
    };
    vec![
        entry(CPS_WARNING_KEY, limits.map(|l| l.cps_warning)),
        entry(CPS_ERROR_KEY, limits.map(|l| l.cps_error)),
        entry(LINE_LENGTH_KEY, limits.map(|l| l.line_length)),
        entry(MAX_LINES_KEY, limits.map(|l| l.max_lines)),
    ]
}

pub fn apply_reading_limits(
    session: &mut DocumentSession,
    limits: Option<ReadingLimits>,
) -> Result<(), CommandRefusal> {
    let mut writes = reading_limits_info(limits);
    writes.retain(|w| session.document().script_info(&w.key) != w.value.as_deref());
    if writes.is_empty() {
        return Ok(());
    }
    let command = Command::new(
        b"Changing the subtitle header".to_vec(),
        session.revision(),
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
    );
    session.run(command)
}
