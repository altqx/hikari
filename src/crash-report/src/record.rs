use std::fs::{self, File};
use std::io::Read;
use std::path::Path;
use std::str::FromStr;

use hikari_settings::write_file_atomically;
pub use hikari_telemetry::analytics::{
    FREEZE_RENDER_THREAD_TYPE, FREEZE_TYPE, MAX_CRASH_FRAMES as STRICT_MAX_FRAMES, SLOW_START_TYPE,
};
use hikari_telemetry::analytics::{
    is_debug_id, matches_address, matches_exception_type, matches_module, matches_version,
};

pub const CRASH_FORMAT_HEADER: &str = "hikari-crash 1";

pub const RUST_PANIC_TYPE: &str = "RUST_PANIC";

pub const DIAGNOSIS_BUSY: &str = "busy";
pub const DIAGNOSIS_STARVED: &str = "starved";
pub const DIAGNOSIS_BLOCKED: &str = "blocked";

const MAX_RECORD_READ: u64 = 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrashFrame {
    pub module: String,
    pub offset: u64,
    pub base: Option<u64>,
    pub debug_id: Option<String>,
}

impl CrashFrame {
    pub fn plain(module: impl Into<String>, offset: u64) -> Self {
        Self {
            module: module.into(),
            offset,
            base: None,
            debug_id: None,
        }
    }

    pub fn named(
        module: impl Into<String>,
        offset: u64,
        base: u64,
        debug_id: impl Into<String>,
    ) -> Self {
        Self {
            module: module.into(),
            offset,
            base: Some(base),
            debug_id: Some(debug_id.into()),
        }
    }
}

/// Structured crash or freeze record matching `qt-final`'s `hikari-crash 1` text format.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CrashRecord {
    pub version: String,
    pub record_type: String,
    pub mechanism: String,
    pub seconds: Option<u64>,
    pub startup: bool,
    pub cpu_ms: Option<i64>,
    pub load: Option<f64>,
    pub memory_stall_ms: Option<i64>,
    pub memory_load: Option<i32>,
    pub diagnosis: Option<String>,
    pub frames: Vec<CrashFrame>,
    pub render_frames: Vec<CrashFrame>,
}

impl CrashRecord {
    pub fn is_slow_start(&self) -> bool {
        self.record_type == SLOW_START_TYPE
    }

    pub fn is_freeze(&self) -> bool {
        self.mechanism == "watchdog" || self.record_type == FREEZE_TYPE || self.is_slow_start()
    }
}

/// Diagnoses whether a freeze was CPU-busy, machine-starved, or blocked.
pub fn diagnose_freeze(
    freeze_ms: i64,
    cpu_ms: Option<i64>,
    load: Option<f64>,
    memory_stall_ms: Option<i64>,
    memory_load: Option<i32>,
) -> Option<&'static str> {
    let cpu = cpu_ms?;
    if freeze_ms <= 0 {
        return None;
    }
    let ran = cpu as f64 / freeze_ms as f64;
    if ran >= 0.5 {
        return Some(DIAGNOSIS_BUSY);
    }
    let short_of_memory = memory_stall_ms.is_some_and(|m| m as f64 / freeze_ms as f64 >= 0.2)
        || memory_load.is_some_and(|m| m >= 90);
    if ran < 0.2 && (short_of_memory || load.is_some_and(|l| l >= 1.5)) {
        return Some(DIAGNOSIS_STARVED);
    }
    Some(DIAGNOSIS_BLOCKED)
}

/// Computes a freeze's `$exception_fingerprint`: type, phase, diagnosis, and top HikariSub frame
/// (omitting the frame for starved freezes so starved freezes group together).
pub fn freeze_fingerprint(record: &CrashRecord) -> String {
    let Some(diag) = record.diagnosis.as_deref() else {
        return String::new();
    };
    if !record.is_freeze() || diag.is_empty() {
        return String::new();
    }
    let phase = if record.startup { "startup" } else { "running" };
    let mut parts = vec![
        record.record_type.clone(),
        phase.to_owned(),
        diag.to_owned(),
    ];
    if diag != DIAGNOSIS_STARVED
        && let Some(top) = record.frames.iter().find(|f| is_our_module(&f.module))
    {
        parts.push(format!("{}+0x{:x}", top.module, top.offset));
    }
    parts.join(" ")
}

fn is_our_module(module: &str) -> bool {
    let lower = module.to_ascii_lowercase();
    lower.starts_with("hikari") || lower.starts_with("libhikari")
}

pub fn format_crash_record(record: &CrashRecord) -> String {
    let mut out = String::with_capacity(256);
    out.push_str(CRASH_FORMAT_HEADER);
    out.push('\n');
    out.push_str("version ");
    out.push_str(&record.version);
    out.push('\n');
    out.push_str("type ");
    out.push_str(&record.record_type);
    out.push('\n');
    out.push_str("mechanism ");
    out.push_str(&record.mechanism);
    out.push('\n');
    if record.is_freeze() {
        if let Some(secs) = record.seconds {
            out.push_str(&format!("seconds {secs}\n"));
        }
        if record.startup {
            out.push_str("phase startup\n");
        }
        if let Some(cpu) = record.cpu_ms {
            out.push_str(&format!("cpu-ms {cpu}\n"));
        }
        if let Some(load) = record.load {
            out.push_str(&format!("load {:.2}\n", load.min(9999.99)));
        }
        if let Some(stall) = record.memory_stall_ms {
            out.push_str(&format!("memory-stall-ms {stall}\n"));
        }
        if let Some(mload) = record.memory_load {
            out.push_str(&format!("memory-load {mload}\n"));
        }
        if let Some(diag) = &record.diagnosis
            && !diag.is_empty()
        {
            out.push_str("diagnosis ");
            out.push_str(diag);
            out.push('\n');
        }
    }
    let push_frames = |out: &mut String, key: &str, frames: &[CrashFrame]| {
        for frame in frames.iter().take(STRICT_MAX_FRAMES) {
            out.push_str(&format!("{key} {} 0x{:x}", frame.module, frame.offset));
            if let (Some(base), Some(debug_id)) = (frame.base, frame.debug_id.as_deref())
                && !debug_id.is_empty()
            {
                out.push_str(&format!(" 0x{base:x} {debug_id}"));
            }
            out.push('\n');
        }
    };
    push_frames(&mut out, "frame", &record.frames);
    if record.is_freeze() {
        push_frames(&mut out, "render-frame", &record.render_frames);
    }
    out
}

/// Reads and strictly validates a crash/freeze record file (rejecting symlinks and oversized files).
pub fn read_crash_record(path: &Path) -> Option<CrashRecord> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.file_type().is_file() || meta.len() > MAX_RECORD_READ {
        return None;
    }
    let mut file = File::open(path).ok()?;
    let mut buf = Vec::new();
    file.by_ref()
        .take(MAX_RECORD_READ + 1)
        .read_to_end(&mut buf)
        .ok()?;
    if buf.len() as u64 > MAX_RECORD_READ {
        return None;
    }
    let text = std::str::from_utf8(&buf).ok()?;
    parse_strict_crash_record(text)
}

/// Atomically writes a crash/freeze record to `path`.
pub fn write_crash_record(path: &Path, record: &CrashRecord) -> bool {
    let text = format_crash_record(record);
    write_file_atomically(path, text.as_bytes(), None).is_ok()
}

pub fn parse_strict_crash_record(text: &str) -> Option<CrashRecord> {
    let mut lines = text.lines();
    if lines.next()?.trim_end_matches('\r') != CRASH_FORMAT_HEADER {
        return None;
    }
    let mut rec = CrashRecord::default();
    let mut has_freeze_field = false;
    for raw in lines {
        let line = raw.trim_end_matches('\r');
        if line.is_empty() {
            continue;
        }
        let (key, val) = line.split_once(' ')?;
        match key {
            "version" => {
                if !matches_version(val) {
                    return None;
                }
                rec.version = val.to_owned();
            }
            "type" => {
                if !matches_exception_type(val) {
                    return None;
                }
                rec.record_type = val.to_owned();
            }
            "mechanism" => {
                if !matches!(val, "signal" | "seh" | "watchdog" | "panic") {
                    return None;
                }
                rec.mechanism = val.to_owned();
            }
            "seconds" => {
                has_freeze_field = true;
                rec.seconds = Some(parse_count(val, 1_000_000_000)?);
            }
            "phase" => {
                has_freeze_field = true;
                if val != "startup" {
                    return None;
                }
                rec.startup = true;
            }
            "cpu-ms" => {
                has_freeze_field = true;
                rec.cpu_ms = Some(parse_count(val, 1_000_000_000)?);
            }
            "load" => {
                has_freeze_field = true;
                if !matches_load(val) {
                    return None;
                }
                let v: f64 = val.parse().ok()?;
                if !v.is_finite() || v < 0.0 || v >= 1e4 {
                    return None;
                }
                rec.load = Some(v);
            }
            "memory-stall-ms" => {
                has_freeze_field = true;
                rec.memory_stall_ms = Some(parse_count(val, 1_000_000_000)?);
            }
            "memory-load" => {
                has_freeze_field = true;
                rec.memory_load = Some(parse_count(val, 100)?);
            }
            "diagnosis" => {
                has_freeze_field = true;
                if !matches!(val, DIAGNOSIS_BUSY | DIAGNOSIS_STARVED | DIAGNOSIS_BLOCKED) {
                    return None;
                }
                rec.diagnosis = Some(val.to_owned());
            }
            "frame" | "render-frame" => {
                if key == "render-frame" {
                    has_freeze_field = true;
                }
                let frame = parse_frame(&val.split(' ').collect::<Vec<_>>())?;
                let target = if key == "frame" {
                    &mut rec.frames
                } else {
                    &mut rec.render_frames
                };
                if target.len() >= STRICT_MAX_FRAMES {
                    return None;
                }
                target.push(frame);
            }
            _ => return None,
        }
    }
    if rec.version.is_empty() || rec.record_type.is_empty() || rec.mechanism.is_empty() {
        return None;
    }
    let is_watchdog = rec.mechanism == "watchdog";
    let is_panic_mech = rec.mechanism == "panic";
    let is_freeze_type = matches!(rec.record_type.as_str(), FREEZE_TYPE | SLOW_START_TYPE);
    let is_panic_type = rec.record_type == RUST_PANIC_TYPE;
    if is_watchdog != is_freeze_type {
        return None;
    }
    if is_panic_mech != is_panic_type {
        return None;
    }
    if !is_watchdog && has_freeze_field {
        return None;
    }
    if rec.record_type == SLOW_START_TYPE && !rec.startup {
        return None;
    }
    Some(rec)
}

fn parse_count<T: FromStr + PartialOrd>(text: &str, max: T) -> Option<T> {
    if !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse::<T>().ok().filter(|count| *count <= max)
}

fn parse_address(text: &str) -> Option<u64> {
    if !matches_address(text) {
        return None;
    }
    u64::from_str_radix(text.strip_prefix("0x")?, 16).ok()
}

pub(crate) fn parse_frame(parts: &[&str]) -> Option<CrashFrame> {
    match *parts {
        [module, offset] if matches_module(module) => {
            Some(CrashFrame::plain(module, parse_address(offset)?))
        }
        [module, offset, base, debug_id]
            if matches_module(module) && module != "other" && is_debug_id(debug_id) =>
        {
            Some(CrashFrame::named(
                module,
                parse_address(offset)?,
                parse_address(base)?,
                debug_id,
            ))
        }
        _ => None,
    }
}

fn matches_load(s: &str) -> bool {
    match s.split_once('.') {
        Some((int, frac)) => {
            (1..=4).contains(&int.len())
                && int.bytes().all(|b| b.is_ascii_digit())
                && (1..=2).contains(&frac.len())
                && frac.bytes().all(|b| b.is_ascii_digit())
        }
        None => (1..=4).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_record_of_a_deep_stack_can_be_read() {
        let deep = |module: &str| -> Vec<CrashFrame> {
            (0..100)
                .map(|offset| CrashFrame::plain(module, offset))
                .collect()
        };
        let record = CrashRecord {
            version: "0.1.0".to_owned(),
            record_type: FREEZE_TYPE.to_owned(),
            mechanism: "watchdog".to_owned(),
            seconds: Some(12),
            frames: deep("hikarisub"),
            render_frames: deep("libc.so.6"),
            ..CrashRecord::default()
        };
        let read = parse_strict_crash_record(&format_crash_record(&record)).unwrap();
        assert_eq!(read.frames, record.frames[..STRICT_MAX_FRAMES]);
        assert_eq!(
            read.render_frames,
            record.render_frames[..STRICT_MAX_FRAMES]
        );
    }
}
