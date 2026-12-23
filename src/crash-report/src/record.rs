use std::fs::{self, File};
use std::io::Read;
use std::path::Path;

use hikari_settings::write_file_atomically;

pub const CRASH_FORMAT_HEADER: &str = "hikari-crash 1";
pub const CRASH_FREEZE_TYPE: &str = "freeze";
pub const CRASH_SLOW_START_TYPE: &str = "slow-start";
pub const CRASH_RUST_PANIC_TYPE: &str = "rust-panic";
pub const MAX_CRASH_FRAMES: usize = 64;

pub const FREEZE_TYPE: &str = "APP_HANG";
pub const FREEZE_RENDER_THREAD_TYPE: &str = "APP_HANG_RENDER_THREAD";
pub const SLOW_START_TYPE: &str = "APP_SLOW_START";
pub const RUST_PANIC_TYPE: &str = "RUST_PANIC";
pub const STRICT_MAX_FRAMES: usize = 32;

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
        self.record_type == CRASH_SLOW_START_TYPE || self.record_type == SLOW_START_TYPE
    }

    pub fn is_freeze(&self) -> bool {
        self.mechanism == "watchdog"
            || self.record_type == CRASH_FREEZE_TYPE
            || self.record_type == FREEZE_TYPE
            || self.is_slow_start()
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

/// Returns whether `s` matches lowercase symbolic debug ID format (`uuid` or `uuid-age`).
pub fn is_debug_id(s: &str) -> bool {
    if !s.is_ascii() || s.len() < 36 || !matches_uuid_lower(&s[..36]) {
        return false;
    }
    let rest = &s[36..];
    if rest.is_empty() {
        return true;
    }
    let Some(tail) = rest.strip_prefix('-') else {
        return false;
    };
    (1..=8).contains(&tail.len()) && tail.bytes().all(is_hex_lower)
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

/// Parses a `hikari-crash 1` record (accepting both legacy shell and strict `qt-final` forms).
pub fn parse_crash_record(text: &str) -> Option<CrashRecord> {
    parse_record_inner(text, false)
}

/// Strictly validates a `hikari-crash 1` record per `qt-final`'s closed schema.
pub fn parse_strict_crash_record(text: &str) -> Option<CrashRecord> {
    parse_record_inner(text, true)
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

fn parse_record_inner(text: &str, strict: bool) -> Option<CrashRecord> {
    let mut lines = text.lines();
    if lines.next()?.trim_end_matches('\r') != CRASH_FORMAT_HEADER {
        return None;
    }
    let mut rec = CrashRecord::default();
    let mut has_freeze_field = false;
    let max_frames = if strict {
        STRICT_MAX_FRAMES
    } else {
        MAX_CRASH_FRAMES
    };
    for raw in lines {
        let line = raw.trim_end_matches('\r');
        if line.is_empty() {
            continue;
        }
        let (key, val) = line.split_once(' ')?;
        match key {
            "version" => {
                if strict && !matches_version(val) {
                    return None;
                }
                rec.version = val.to_owned();
            }
            "type" => {
                if strict && !matches_record_type(val) {
                    return None;
                }
                rec.record_type = val.to_owned();
            }
            "mechanism" => {
                if strict && !matches!(val, "signal" | "seh" | "watchdog" | "panic") {
                    return None;
                }
                rec.mechanism = val.to_owned();
            }
            "seconds" => {
                has_freeze_field = true;
                if !val.bytes().all(|b| b.is_ascii_digit()) {
                    return None;
                }
                let secs: u64 = val.parse().ok()?;
                if strict && secs > 1_000_000_000 {
                    return None;
                }
                rec.seconds = Some(secs);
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
                if !val.bytes().all(|b| b.is_ascii_digit()) {
                    return None;
                }
                let v: i64 = val.parse().ok()?;
                if strict && !(0..=1_000_000_000).contains(&v) {
                    return None;
                }
                rec.cpu_ms = Some(v);
            }
            "load" => {
                has_freeze_field = true;
                if strict && !matches_load(val) {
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
                if !val.bytes().all(|b| b.is_ascii_digit()) {
                    return None;
                }
                let v: i64 = val.parse().ok()?;
                if strict && !(0..=1_000_000_000).contains(&v) {
                    return None;
                }
                rec.memory_stall_ms = Some(v);
            }
            "memory-load" => {
                has_freeze_field = true;
                if !val.bytes().all(|b| b.is_ascii_digit()) {
                    return None;
                }
                let v: i32 = val.parse().ok()?;
                if strict && !(0..=100).contains(&v) {
                    return None;
                }
                rec.memory_load = Some(v);
            }
            "diagnosis" => {
                has_freeze_field = true;
                if strict && !matches!(val, DIAGNOSIS_BUSY | DIAGNOSIS_STARVED | DIAGNOSIS_BLOCKED)
                {
                    return None;
                }
                rec.diagnosis = Some(val.to_owned());
            }
            "frame" | "render-frame" => {
                if key == "render-frame" {
                    has_freeze_field = true;
                }
                let parts: Vec<&str> = val.split(' ').collect();
                if parts.len() != 2 && parts.len() != 4 {
                    return None;
                }
                let module = parts[0];
                let offset_str = parts[1];
                if strict && (!matches_module(module) || !matches_hex_addr(offset_str)) {
                    return None;
                }
                let offset = u64::from_str_radix(offset_str.strip_prefix("0x")?, 16).ok()?;
                let (base, debug_id) = if parts.len() == 4 {
                    let base_str = parts[2];
                    let id_str = parts[3];
                    if strict
                        && (module == "other"
                            || !matches_hex_addr(base_str)
                            || !is_debug_id(id_str))
                    {
                        return None;
                    }
                    let b = u64::from_str_radix(base_str.strip_prefix("0x")?, 16).ok()?;
                    (Some(b), Some(id_str.to_owned()))
                } else {
                    (None, None)
                };
                let frame = CrashFrame {
                    module: module.to_owned(),
                    offset,
                    base,
                    debug_id,
                };
                let target = if key == "frame" {
                    &mut rec.frames
                } else {
                    &mut rec.render_frames
                };
                if target.len() >= max_frames {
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
    if strict {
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
    } else {
        let is_panic_type = matches!(
            rec.record_type.as_str(),
            CRASH_RUST_PANIC_TYPE | RUST_PANIC_TYPE
        );
        if is_panic_mech != is_panic_type || (rec.is_slow_start() && !rec.startup) {
            return None;
        }
    }
    Some(rec)
}

pub(crate) fn is_hex_lower(b: u8) -> bool {
    b.is_ascii_digit() || (b'a'..=b'f').contains(&b)
}

pub(crate) fn matches_uuid_lower(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.len() != 36 {
        return false;
    }
    for (i, &b) in bytes.iter().enumerate() {
        if matches!(i, 8 | 13 | 18 | 23) {
            if b != b'-' {
                return false;
            }
        } else if !is_hex_lower(b) {
            return false;
        }
    }
    true
}

pub(crate) fn matches_module(s: &str) -> bool {
    (1..=80).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'+' | b'-'))
}

pub(crate) fn matches_hex_addr(s: &str) -> bool {
    let Some(hex) = s.strip_prefix("0x") else {
        return false;
    };
    (1..=16).contains(&hex.len()) && hex.bytes().all(is_hex_lower)
}

pub(crate) fn matches_version(s: &str) -> bool {
    let (core, suffix) = match s.find(['-', '+']) {
        Some(pos) => (&s[..pos], Some(&s[pos + 1..])),
        None => (s, None),
    };
    let mut parts = core.split('.');
    for _ in 0..3 {
        let Some(p) = parts.next() else {
            return false;
        };
        if !(1..=4).contains(&p.len()) || !p.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
    }
    if parts.next().is_some() {
        return false;
    }
    if let Some(suf) = suffix
        && (!(1..=24).contains(&suf.len())
            || !suf.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.'))
    {
        return false;
    }
    true
}

pub(crate) fn matches_record_type(s: &str) -> bool {
    if let Some(rest) = s.strip_prefix("SIG") {
        return (2..=6).contains(&rest.len()) && rest.bytes().all(|b| b.is_ascii_uppercase());
    }
    if let Some(hex) = s.strip_prefix("0x") {
        return (1..=8).contains(&hex.len()) && hex.bytes().all(is_hex_lower);
    }
    (4..=40).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_uppercase() || b == b'_')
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
