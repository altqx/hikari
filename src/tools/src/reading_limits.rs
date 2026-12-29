pub use hikari_grid_core::{
    ReadingLimits, ScriptReadingLimits, reading_limits, script_reading_limits,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptInfoWrite {
    pub key: Vec<u8>,
    pub value: Option<Vec<u8>>,
}

pub fn reading_limits_info(limits: Option<ReadingLimits>) -> Vec<ScriptInfoWrite> {
    let entry = |key: &[u8], value: Option<i32>| ScriptInfoWrite {
        key: key.to_vec(),
        value: value.map(|v| v.to_string().into_bytes()),
    };
    vec![
        entry(
            ScriptReadingLimits::CPS_WARNING_KEY,
            limits.map(|l| l.cps_warning),
        ),
        entry(
            ScriptReadingLimits::CPS_ERROR_KEY,
            limits.map(|l| l.cps_error),
        ),
        entry(
            ScriptReadingLimits::LINE_LENGTH_KEY,
            limits.map(|l| l.line_length),
        ),
        entry(
            ScriptReadingLimits::MAX_LINES_KEY,
            limits.map(|l| l.max_lines),
        ),
    ]
}
