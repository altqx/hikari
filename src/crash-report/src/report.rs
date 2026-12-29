use std::collections::HashSet;
#[cfg(target_os = "linux")]
use std::fs;

use hikari_settings::{Settings, SettingsStorage};
use serde_json::{Map, Value, json};

use crate::record::{
    CrashFrame, CrashRecord, DIAGNOSIS_BLOCKED, DIAGNOSIS_BUSY, DIAGNOSIS_STARVED,
    FREEZE_RENDER_THREAD_TYPE, FREEZE_TYPE, SLOW_START_TYPE, STRICT_MAX_FRAMES, freeze_fingerprint,
    is_debug_id, matches_hex_addr, matches_module, matches_record_type, matches_uuid_lower,
    matches_version,
};

pub const LOG_LINES: usize = 200;
pub const LOG_CHARS: usize = 64 * 1024;
pub const LOG_LINE_CHARS: usize = 1000;
pub const NOTE_CHARS: usize = 4000;
pub const MAX_LINK_LENGTH: usize = 8000;
pub const NEW_ISSUE_BASE: &str = "https://github.com/altqx/hikari/issues/new";

const AI_VERSION_KEYS: [(&str, &str); 5] = [
    ("ai_component_version", "AI component"),
    ("ai_runtime_version", "Bun"),
    ("ai_anthropic_version", "Anthropic"),
    ("ai_openai_version", "OpenAI"),
    ("ai_google_version", "Google Gen AI"),
];

/// System environment facts attached to crash and issue reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct System {
    pub version: String,
    pub channel: String,
    pub package: String,
    pub os: String,
    pub os_version: String,
    pub os_name: String,
    pub arch: String,
    pub qt_version: String,
    pub screens: i32,
    pub scale: String,
    pub layout: String,
    pub ai: Map<String, Value>,
}

impl Default for System {
    fn default() -> Self {
        Self {
            version: String::new(),
            channel: String::from("stable"),
            package: String::from("build_tree"),
            os: os_id().to_owned(),
            os_version: String::from("other"),
            os_name: String::new(),
            arch: arch_id().to_owned(),
            qt_version: String::from("0.3.0"),
            screens: 1,
            scale: String::from("1x"),
            layout: String::from("custom"),
            ai: Map::new(),
        }
    }
}

impl System {
    pub fn current(version: &str, package: &str, screens: i32, scale: f64, layout: &str) -> Self {
        Self::on_os_version("", version, package, screens, scale, layout)
    }

    pub(crate) fn on_os_version(
        known_os_ver: &str,
        version: &str,
        package: &str,
        screens: i32,
        scale: f64,
        layout: &str,
    ) -> Self {
        let (product, detected_os_ver, kernel_type, kernel_ver) = detect_host_os();
        let raw_os_ver = if known_os_ver.is_empty() {
            detected_os_ver
        } else {
            known_os_ver.to_owned()
        };
        let os_version = if matches_os_version(&raw_os_ver) {
            raw_os_ver.clone()
        } else {
            String::from("other")
        };
        let os_name = Self::os_name_of(&product, &raw_os_ver, &kernel_type, &kernel_ver);
        Self {
            version: version.to_owned(),
            channel: if version.contains('-') {
                String::from("prerelease")
            } else {
                String::from("stable")
            },
            package: if package.is_empty() {
                String::from("build_tree")
            } else {
                package.to_owned()
            },
            os: os_id().to_owned(),
            os_version,
            os_name,
            arch: arch_id().to_owned(),
            qt_version: String::from("0.3.0"),
            screens,
            scale: scale_bucket(scale).to_owned(),
            layout: if layout.is_empty() {
                String::from("custom")
            } else {
                plain_value(&layout.to_ascii_lowercase())
            },
            ai: Map::new(),
        }
    }

    pub fn os_name_of(
        product: &str,
        version: &str,
        kernel_type: &str,
        kernel_version: &str,
    ) -> String {
        let mut name = simplify_whitespace(product);
        let ver_simple = simplify_whitespace(version);
        if !ver_simple.is_empty() && ver_simple != "unknown" && !name.contains(&ver_simple) {
            if !name.is_empty() {
                name.push(' ');
            }
            name.push_str(&ver_simple);
        }
        if kernel_type == "linux" {
            let kernel = leading_major_minor(kernel_version);
            if kernel.is_empty() {
                name.push_str(" (Linux)");
            } else {
                name.push_str(&format!(" (Linux {kernel})"));
            }
        }
        name.trim().chars().take(80).collect()
    }
}

/// One key-value row in the closed settings summary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Setting {
    pub id: String,
    pub value: String,
}

/// Open window summary attached to a crash report.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Window {
    pub tabs: i32,
    pub active: bool,
}

pub fn windows_json(windows: &[Window]) -> Vec<Value> {
    windows
        .iter()
        .map(|w| json!({ "tabs": w.tabs, "active": w.active }))
        .collect()
}

pub fn windows_of(values: &[Value]) -> Vec<Window> {
    values
        .iter()
        .filter_map(|v| {
            let obj = v.as_object()?;
            let tabs = obj.get("tabs").and_then(Value::as_i64).unwrap_or(0).max(0) as i32;
            let active = obj.get("active").and_then(Value::as_bool).unwrap_or(false);
            Some(Window { tabs, active })
        })
        .collect()
}

/// Builds the closed-list settings summary for crash and issue reports.
pub fn settings_summary<S: SettingsStorage>(settings: &Settings<S>) -> Vec<Setting> {
    let number = |id: &str| settings.integer(id).to_string();
    let language = settings.text("program.language");
    let renderer = settings.text("video.subtitleProvider");
    let spell = if settings.boolean("editor.spellchecker") {
        format!(
            "on, {}",
            plain_value(&settings.text("editor.dictionaryLanguage"))
        )
    } else {
        String::from("off")
    };
    vec![
        Setting {
            id: "theme".into(),
            value: plain_value(&settings.text("appearance.theme")),
        },
        Setting {
            id: "theme follows system".into(),
            value: on_off(settings.boolean("appearance.followSystem")).into(),
        },
        Setting {
            id: "title bar".into(),
            value: plain_value(&settings.text("appearance.titleBar")),
        },
        Setting {
            id: "language".into(),
            value: if language.is_empty() {
                "system".into()
            } else {
                plain_value(&language)
            },
        },
        Setting {
            id: "subtitle renderer".into(),
            value: if renderer.is_empty() {
                "default".into()
            } else {
                plain_value(&renderer)
            },
        },
        Setting {
            id: "video player".into(),
            value: number("video.playbackPlayer"),
        },
        Setting {
            id: "audio output".into(),
            value: number("audio.outputHostApi"),
        },
        Setting {
            id: "spellchecker".into(),
            value: spell,
        },
        Setting {
            id: "grammar check".into(),
            value: number("grammar.language"),
        },
        Setting {
            id: "autosave".into(),
            value: format!(
                "every {} edits, keep {}",
                number("editor.saveAfterCharacterCount"),
                number("autosave.maxFiles")
            ),
        },
        Setting {
            id: "usage data".into(),
            value: on_off(settings.boolean("privacy.usageData")).into(),
        },
        Setting {
            id: "always send crash reports".into(),
            value: on_off(settings.boolean("privacy.alwaysSendCrashReports")).into(),
        },
    ]
}

/// Keeps at most the last [`LOG_LINES`] lines within [`LOG_CHARS`] total chars, cutting each at [`LOG_LINE_CHARS`].
pub fn bound_log(mut lines: Vec<String>) -> Vec<String> {
    if lines.len() > LOG_LINES {
        lines.drain(..lines.len() - LOG_LINES);
    }
    let mut total = 0usize;
    let mut first = lines.len();
    while first > 0 {
        let line = &mut lines[first - 1];
        if line.chars().count() > LOG_LINE_CHARS {
            let mut cut: String = line.chars().take(LOG_LINE_CHARS - 1).collect();
            cut.push('\u{2026}');
            *line = cut;
        }
        let chars = line.chars().count();
        if total + chars + 1 > LOG_CHARS {
            break;
        }
        total += chars + 1;
        first -= 1;
    }
    lines.split_off(first)
}

/// Complete crash, freeze, or issue report payload.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Report {
    pub id: String,
    pub record: Option<CrashRecord>,
    pub when_secs: Option<i64>,
    pub system: System,
    pub settings: Vec<Setting>,
    pub windows: Vec<Window>,
    pub log: Vec<String>,
    pub exception_sent: bool,
    pub exception_held: bool,
    pub freezes_skipped: i32,
    pub longest_skipped_seconds: i32,
    pub recovered: bool,
}

impl Report {
    pub fn kind(&self) -> &'static str {
        match &self.record {
            None => "issue",
            Some(r) if r.is_freeze() => "freeze",
            Some(_) => "crash",
        }
    }

    pub fn record_text(&self) -> String {
        let Some(rec) = &self.record else {
            return String::new();
        };
        let mut lines = Vec::new();
        let seconds = rec.seconds.unwrap_or(0);
        if rec.is_slow_start() {
            lines.push(String::from("Slow start"));
            lines.push(format!(
                "  The window took {seconds} s to show, {}",
                rec.version
            ));
        } else if rec.is_freeze() {
            lines.push(String::from("Freeze"));
            lines.push(format!(
                "  The window did not respond for {seconds} s, {}",
                rec.version
            ));
        } else {
            lines.push(String::from("Crash"));
            lines.push(format!(
                "  {} ({}) in {}",
                rec.record_type, rec.mechanism, rec.version
            ));
        }
        if let (Some(cpu_ms), Some(diag)) = (rec.cpu_ms, rec.diagnosis.as_deref())
            && !diag.is_empty()
        {
            let mut measured = vec![format!("its thread ran {:.1} s", cpu_ms as f64 / 1000.0)];
            if let Some(load) = rec.load {
                measured.push(format!("load {load:.2} per CPU"));
            }
            if let Some(stall) = rec.memory_stall_ms {
                measured.push(format!("memory stalls {:.1} s", stall as f64 / 1000.0));
            }
            if let Some(mload) = rec.memory_load {
                measured.push(format!("memory {mload}% in use"));
            }
            lines.push(format!("  {diag}: {}", measured.join(", ")));
        }
        if rec.is_freeze() {
            lines.push(String::from("  Main thread:"));
        }
        append_frames_text(&mut lines, &rec.frames);
        if !rec.render_frames.is_empty() {
            lines.push(String::from("  Render thread:"));
            append_frames_text(&mut lines, &rec.render_frames);
        }
        lines.join("\n")
    }

    pub fn system_text(&self) -> String {
        let mut text = format!(
            "System\n  HikariSub {} ({}) · {}\n  {} · {} · GPUI {} · {} screen(s) at {} · layout {}",
            self.system.version,
            self.system.channel,
            self.system.package,
            self.system.os_name,
            self.system.arch,
            self.system.qt_version,
            self.system.screens,
            self.system.scale,
            self.system.layout,
        );
        let mut ai_parts = Vec::new();
        for (key, name) in AI_VERSION_KEYS {
            if let Some(ver) = self.system.ai.get(key).and_then(Value::as_str)
                && !ver.is_empty()
            {
                ai_parts.push(format!("{name} {ver}"));
            }
        }
        if !ai_parts.is_empty() {
            text.push_str("\n  ");
            text.push_str(&ai_parts.join(" · "));
        }
        if !self.windows.is_empty() {
            let mut parts = vec![if self.windows.len() == 1 {
                String::from("1 window")
            } else {
                format!("{} windows", self.windows.len())
            }];
            for (i, w) in self.windows.iter().enumerate() {
                let active = if w.active { " (active)" } else { "" };
                let tabs = if w.tabs == 1 {
                    String::from("1 tab")
                } else {
                    format!("{} tabs", w.tabs)
                };
                parts.push(format!("window {}{active}: {tabs}", i + 1));
            }
            text.push_str("\n  ");
            text.push_str(&parts.join(" · "));
        }
        text
    }

    pub fn settings_text(&self) -> String {
        let mut lines = vec![String::from("Settings")];
        for s in &self.settings {
            lines.push(format!("  {}{}", pad_right(&s.id, 26), s.value));
        }
        lines.join("\n")
    }

    pub fn log_text(&self) -> String {
        let mut lines = vec![format!("Log (last {} lines)", self.log.len())];
        for l in &self.log {
            lines.push(format!("  {l}"));
        }
        if self.log.is_empty() {
            lines.push(String::from("  (empty)"));
        }
        lines.join("\n")
    }

    pub fn text(&self, note: &str) -> String {
        let mut parts = Vec::new();
        let trimmed: String = note.trim().chars().take(NOTE_CHARS).collect();
        if !trimmed.is_empty() {
            parts.push(format!("Note\n  {}", trimmed.replace('\n', "\n  ")));
        }
        if self.record.is_some() {
            parts.push(self.record_text());
        }
        parts.push(self.system_text());
        parts.push(self.settings_text());
        parts.push(self.log_text());
        parts.join("\n\n")
    }

    pub fn exception_properties(&self) -> Map<String, Value> {
        let Some(rec) = &self.record else {
            return Map::new();
        };
        let mut images = Vec::new();
        let mut image_bases = HashSet::new();
        let mut make_exception = |ty: &str, stack: &[CrashFrame]| {
            let mut frames = Vec::with_capacity(stack.len());
            for frame in stack {
                let mut f = Map::new();
                f.insert("platform".into(), json!("native"));
                f.insert("module".into(), json!(frame.module));
                f.insert("offset".into(), json!(hex_addr(frame.offset)));
                if let (Some(base), Some(debug_id)) = (frame.base, frame.debug_id.as_deref())
                    && !debug_id.is_empty()
                {
                    f.insert(
                        "instruction_addr".into(),
                        json!(hex_addr(base.saturating_add(frame.offset))),
                    );
                    f.insert("image_addr".into(), json!(hex_addr(base)));
                    if image_bases.insert(base) {
                        images.push(json!({
                            "code_file": frame.module,
                            "debug_id": debug_id,
                            "image_addr": hex_addr(base),
                        }));
                    }
                }
                frames.push(Value::Object(f));
            }
            json!({
                "type": ty,
                "value": ty,
                "mechanism": {
                    "type": rec.mechanism,
                    "handled": false,
                },
                "stacktrace": {
                    "type": "raw",
                    "frames": frames,
                }
            })
        };

        let mut exceptions = vec![make_exception(&rec.record_type, &rec.frames)];
        if !rec.render_frames.is_empty() {
            exceptions.push(make_exception(
                FREEZE_RENDER_THREAD_TYPE,
                &rec.render_frames,
            ));
        }

        let mut out = Map::new();
        out.insert("$exception_list".into(), Value::Array(exceptions));
        out.insert(
            "$exception_level".into(),
            json!(if self.recovered { "error" } else { "fatal" }),
        );
        out.insert("crashed_version".into(), json!(rec.version));
        out.insert("report_id".into(), json!(self.id));

        if rec.is_freeze() {
            out.insert("freeze_seconds".into(), json!(rec.seconds.unwrap_or(0)));
            out.insert(
                "freeze_phase".into(),
                json!(if rec.startup { "startup" } else { "running" }),
            );
            if let Some(cpu_ms) = rec.cpu_ms {
                out.insert("freeze_cpu_ms".into(), json!(cpu_ms));
            }
            if let Some(load) = rec.load {
                out.insert("freeze_load".into(), json!(load));
            }
            if let Some(stall) = rec.memory_stall_ms {
                out.insert("freeze_memory_stall_ms".into(), json!(stall));
            }
            if let Some(mload) = rec.memory_load {
                out.insert("freeze_memory_load".into(), json!(mload));
            }
            if let Some(diag) = rec.diagnosis.as_deref()
                && !diag.is_empty()
            {
                out.insert("freeze_diagnosis".into(), json!(diag));
                out.insert(
                    "$exception_fingerprint".into(),
                    json!(freeze_fingerprint(rec)),
                );
            }
            if self.freezes_skipped > 0 {
                out.insert("freezes_skipped".into(), json!(self.freezes_skipped));
                out.insert(
                    "longest_skipped_seconds".into(),
                    json!(self.longest_skipped_seconds),
                );
            }
        }
        if !images.is_empty() {
            out.insert("$debug_images".into(), Value::Array(images));
        }
        out
    }

    pub fn report_properties(&self, note: &str) -> Map<String, Value> {
        let mut settings_json = Map::new();
        for s in &self.settings {
            settings_json.insert(s.id.clone(), Value::String(s.value.clone()));
        }
        let mut out = Map::new();
        out.insert("report_id".into(), json!(self.id));
        out.insert("kind".into(), json!(self.kind()));
        out.insert("version".into(), json!(self.system.version));
        out.insert("channel".into(), json!(self.system.channel));
        out.insert("$os".into(), json!(self.system.os));
        out.insert("$os_version".into(), json!(self.system.os_version));
        out.insert("arch".into(), json!(self.system.arch));
        out.insert("package".into(), json!(self.system.package));
        out.insert("qt_version".into(), json!(self.system.qt_version));
        out.insert("settings".into(), Value::Object(settings_json));
        out.insert("log".into(), json!(self.log.join("\n")));
        if self.windows.iter().filter(|w| w.active).count() == 1 {
            out.insert("windows".into(), Value::Array(windows_json(&self.windows)));
        }
        for (k, v) in &self.system.ai {
            out.insert(k.clone(), v.clone());
        }
        let trimmed: String = note.trim().chars().take(NOTE_CHARS).collect();
        if !trimmed.is_empty() {
            out.insert("note".into(), Value::String(trimmed));
        }
        out
    }

    pub fn to_json(&self) -> Map<String, Value> {
        let mut out = Map::new();
        out.insert("id".into(), json!(self.id));
        out.insert("when".into(), json!(self.when_secs));
        out.insert("exceptionSent".into(), json!(self.exception_sent));
        out.insert("exceptionHeld".into(), json!(self.exception_held));
        out.insert("freezesSkipped".into(), json!(self.freezes_skipped));
        out.insert(
            "longestSkippedSeconds".into(),
            json!(self.longest_skipped_seconds),
        );
        out.insert("recovered".into(), json!(self.recovered));
        out.insert("log".into(), json!(self.log));
        out.insert("windows".into(), Value::Array(windows_json(&self.windows)));
        if let Some(rec) = &self.record {
            let frames_json = |stack: &[CrashFrame]| -> Vec<Value> {
                stack
                    .iter()
                    .map(|f| {
                        let mut arr = vec![json!(f.module), json!(hex_addr(f.offset))];
                        if let (Some(base), Some(debug_id)) = (f.base, f.debug_id.as_deref())
                            && !debug_id.is_empty()
                        {
                            arr.push(json!(hex_addr(base)));
                            arr.push(json!(debug_id));
                        }
                        Value::Array(arr)
                    })
                    .collect()
            };
            let mut r = Map::new();
            r.insert("type".into(), json!(rec.record_type));
            r.insert("mechanism".into(), json!(rec.mechanism));
            r.insert("version".into(), json!(rec.version));
            r.insert("seconds".into(), json!(rec.seconds.unwrap_or(0)));
            r.insert("frames".into(), Value::Array(frames_json(&rec.frames)));
            if !rec.render_frames.is_empty() {
                r.insert(
                    "renderFrames".into(),
                    Value::Array(frames_json(&rec.render_frames)),
                );
            }
            if rec.startup {
                r.insert("startup".into(), json!(true));
            }
            if let Some(cpu_ms) = rec.cpu_ms {
                r.insert("cpuMs".into(), json!(cpu_ms));
            }
            if let Some(load) = rec.load {
                r.insert("load".into(), json!(load));
            }
            if let Some(stall) = rec.memory_stall_ms {
                r.insert("memoryStallMs".into(), json!(stall));
            }
            if let Some(mload) = rec.memory_load {
                r.insert("memoryLoad".into(), json!(mload));
            }
            if let Some(diag) = rec.diagnosis.as_deref()
                && !diag.is_empty()
            {
                r.insert("diagnosis".into(), json!(diag));
            }
            out.insert("record".into(), Value::Object(r));
        }
        out
    }

    pub fn from_json(json: &Map<String, Value>) -> Option<Self> {
        let id = json.get("id").and_then(Value::as_str)?;
        if !matches_uuid_lower(id) {
            return None;
        }
        let mut r = Self {
            id: id.to_owned(),
            when_secs: json.get("when").and_then(Value::as_i64),
            exception_sent: json
                .get("exceptionSent")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            exception_held: json
                .get("exceptionHeld")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            freezes_skipped: json
                .get("freezesSkipped")
                .and_then(Value::as_i64)
                .unwrap_or(0)
                .max(0) as i32,
            longest_skipped_seconds: json
                .get("longestSkippedSeconds")
                .and_then(Value::as_i64)
                .unwrap_or(0)
                .max(0) as i32,
            recovered: json
                .get("recovered")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            log: bound_log(
                json.get("log")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|v| v.as_str().map(str::to_owned))
                            .collect()
                    })
                    .unwrap_or_default(),
            ),
            windows: json
                .get("windows")
                .and_then(Value::as_array)
                .map(|arr| windows_of(arr))
                .unwrap_or_default(),
            ..Self::default()
        };

        if let Some(rec) = json.get("record").and_then(Value::as_object)
            && !rec.is_empty()
        {
            let mut record = CrashRecord {
                record_type: rec
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                mechanism: rec
                    .get("mechanism")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                version: rec
                    .get("version")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                seconds: rec.get("seconds").and_then(Value::as_u64),
                ..CrashRecord::default()
            };
            let frames = parse_json_frames(
                rec.get("frames")
                    .and_then(Value::as_array)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]),
            )?;
            let render_frames = parse_json_frames(
                rec.get("renderFrames")
                    .and_then(Value::as_array)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]),
            )?;
            if !record.is_freeze() && !render_frames.is_empty() {
                return None;
            }
            record.frames = frames;
            record.render_frames = render_frames;
            if record.is_freeze() {
                record.startup = rec.get("startup").and_then(Value::as_bool).unwrap_or(false);
                record.cpu_ms = read_bounded_count(rec, "cpuMs", 1_000_000_000);
                record.memory_stall_ms = read_bounded_count(rec, "memoryStallMs", 1_000_000_000);
                if let Some(load) = rec.get("load").and_then(Value::as_f64)
                    && load.is_finite()
                    && (0.0..1e4).contains(&load)
                {
                    record.load = Some(load);
                }
                if let Some(mload) = read_bounded_count(rec, "memoryLoad", 100) {
                    record.memory_load = Some(mload as i32);
                }
                if let Some(diag) = rec.get("diagnosis").and_then(Value::as_str)
                    && matches!(diag, DIAGNOSIS_BUSY | DIAGNOSIS_STARVED | DIAGNOSIS_BLOCKED)
                {
                    record.diagnosis = Some(diag.to_owned());
                }
            }
            r.record = Some(record);
        }
        Some(r)
    }
}

/// Kind of GitHub issue form template.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum IssueKind {
    #[default]
    Bug,
    Feature,
    Question,
}

impl IssueKind {
    pub fn from_str_kind(kind: &str) -> Self {
        match kind {
            "feature" => Self::Feature,
            "question" => Self::Question,
            _ => Self::Bug,
        }
    }

    pub fn template_file(self) -> &'static str {
        match self {
            Self::Bug => "bug.yml",
            Self::Feature => "feature.yml",
            Self::Question => "question.yml",
        }
    }
}

/// Generated GitHub new-issue URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssueLink {
    pub url: String,
    pub complete: bool,
}

/// GitHub issue form content (fields keyed by `.github/ISSUE_TEMPLATE/*.yml` field IDs).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Issue {
    pub kind: IssueKind,
    pub title: String,
    pub fields: Vec<(String, String)>,
}

impl Issue {
    pub fn markdown(&self) -> String {
        let mut parts = Vec::new();
        if !self.title.is_empty() {
            parts.push(format!("## {}", self.title));
        }
        for (id, value) in &self.fields {
            if value.trim().is_empty() {
                continue;
            }
            let heading = issue_heading(id);
            let code = matches!(id.as_str(), "crash-report" | "system" | "log");
            if code {
                parts.push(format!("### {heading}\n```\n{value}\n```"));
            } else {
                parts.push(format!("### {heading}\n{value}"));
            }
        }
        parts.join("\n\n")
    }

    pub fn link(&self, max_length: usize) -> IssueLink {
        let base = format!(
            "{NEW_ISSUE_BASE}?template={}&title={}",
            percent_encode(self.kind.template_file()),
            percent_encode(&self.title),
        );
        let mut full = base.clone();
        for (id, value) in &self.fields {
            if !value.trim().is_empty() {
                full.push('&');
                full.push_str(id);
                full.push('=');
                full.push_str(&percent_encode(value));
            }
        }
        if full.len() > max_length {
            IssueLink {
                url: base,
                complete: false,
            }
        } else {
            IssueLink {
                url: full,
                complete: true,
            }
        }
    }

    pub fn from_report(report: &Report, note: &str) -> Self {
        let title = match &report.record {
            Some(rec) if rec.is_slow_start() => format!(
                "Slow start: the window took {} s to show in {}",
                rec.seconds.unwrap_or(0),
                report.system.version
            ),
            Some(rec) if rec.is_freeze() => format!(
                "Freeze: the window did not respond for {} s in {}",
                rec.seconds.unwrap_or(0),
                report.system.version
            ),
            Some(rec) => format!("Crash: {} in {}", rec.record_type, report.system.version),
            None => String::new(),
        };
        Self {
            kind: IssueKind::Bug,
            title,
            fields: vec![
                ("what-happened".into(), note.trim().to_owned()),
                ("crash-report".into(), report.record_text()),
                (
                    "system".into(),
                    format!("{}\n\n{}", report.system_text(), report.settings_text()),
                ),
                ("log".into(), report.log.join("\n")),
            ],
        }
    }
}

/// Validates a `$exception` properties object against the closed telemetry schema.
pub fn conforms_exception(props: &Map<String, Value>) -> bool {
    props.iter().all(|(key, value)| match key.as_str() {
        "$exception_list" => exceptions_conform(value),
        "$exception_level" => matches!(value.as_str(), Some("fatal" | "error")),
        "crashed_version" => value.as_str().is_some_and(matches_version),
        "report_id" => value.as_str().is_some_and(matches_uuid_lower),
        "freeze_seconds"
        | "freeze_cpu_ms"
        | "freeze_memory_stall_ms"
        | "freeze_memory_load"
        | "freezes_skipped"
        | "longest_skipped_seconds" => is_valid_count(value),
        "freeze_phase" => matches!(value.as_str(), Some("startup" | "running")),
        "freeze_load" => is_valid_decimal(value),
        "freeze_diagnosis" => matches!(
            value.as_str(),
            Some(DIAGNOSIS_BUSY | DIAGNOSIS_STARVED | DIAGNOSIS_BLOCKED)
        ),
        "$exception_fingerprint" => value.as_str().is_some_and(matches_exception_fingerprint),
        "$debug_images" => debug_images_conform(value),
        _ => false,
    })
}

/// Validates a `crash_report` properties object against the closed telemetry schema.
pub fn conforms_report(props: &Map<String, Value>) -> bool {
    props.iter().all(|(key, value)| {
        if AI_VERSION_KEYS.iter().any(|&(k, _)| k == key) {
            return value.as_str().is_some_and(matches_version);
        }
        match key.as_str() {
            "report_id" => value.as_str().is_some_and(matches_uuid_lower),
            "kind" => matches!(value.as_str(), Some("crash" | "freeze" | "ai_component")),
            "note" => value
                .as_str()
                .is_some_and(|v| v.chars().count() <= NOTE_CHARS),
            "log" => value
                .as_str()
                .is_some_and(|v| v.chars().count() <= LOG_CHARS),
            "settings" => settings_summary_conforms(value),
            "windows" => windows_summary_conforms(value),
            "version" | "ai_failed_version" => value.as_str().is_some_and(matches_version),
            "channel" => matches!(value.as_str(), Some("stable" | "prerelease")),
            "$os" => matches!(value.as_str(), Some("windows" | "linux" | "other")),
            "$os_version" => value.as_str().is_some_and(matches_os_version),
            "arch" => matches!(value.as_str(), Some("x86_64" | "arm64" | "other")),
            "package" => matches!(
                value.as_str(),
                Some("installer" | "portable" | "appimage" | "deb" | "rpm" | "aur" | "build_tree")
            ),
            "qt_version" => value.as_str().is_some_and(matches_qt_version),
            "ai_failure" => matches!(value.as_str(), Some("initialize" | "crashed")),
            _ => false,
        }
    })
}

fn issue_heading(id: &str) -> &str {
    match id {
        "what-happened" => "What happened",
        "steps" => "Steps to reproduce",
        "expected" => "What you expected",
        "crash-report" => "Crash or freeze report",
        "wanted" => "What you\u{2019}d like",
        "why" => "What it would help with",
        "question" => "Your question",
        "system" => "System and settings",
        "log" => "Log excerpt",
        other => other,
    }
}

fn percent_encode(input: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(input.len());
    for &b in input.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push('%');
            out.push(HEX[(b >> 4) as usize] as char);
            out.push(HEX[(b & 0x0f) as usize] as char);
        }
    }
    out
}

fn append_frames_text(lines: &mut Vec<String>, frames: &[CrashFrame]) {
    for (i, f) in frames.iter().enumerate() {
        lines.push(format!(
            "  #{} {} +0x{:x}",
            pad_right(&i.to_string(), 2),
            pad_right(&f.module, 18),
            f.offset
        ));
    }
    if frames.is_empty() {
        lines.push(String::from("  (no frames)"));
    }
}

fn pad_right(s: &str, width: usize) -> String {
    let chars = s.chars().count();
    if chars >= width {
        s.to_owned()
    } else {
        let mut out = String::with_capacity(s.len() + width - chars);
        out.push_str(s);
        for _ in 0..(width - chars) {
            out.push(' ');
        }
        out
    }
}

fn hex_addr(v: u64) -> String {
    format!("0x{v:x}")
}

fn on_off(on: bool) -> &'static str {
    if on { "on" } else { "off" }
}

fn plain_value(value: &str) -> String {
    if (1..=32).contains(&value.len())
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'+' | b'-'))
    {
        value.to_owned()
    } else {
        String::from("custom")
    }
}

fn os_id() -> &'static str {
    if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "linux") {
        "linux"
    } else {
        "other"
    }
}

fn arch_id() -> &'static str {
    if cfg!(target_arch = "x86_64") {
        "x86_64"
    } else if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "other"
    }
}

fn scale_bucket(scale: f64) -> &'static str {
    if scale < 1.125 {
        "1x"
    } else if scale < 1.375 {
        "1.25x"
    } else if scale < 1.75 {
        "1.5x"
    } else if scale < 2.5 {
        "2x"
    } else {
        "3x+"
    }
}

fn simplify_whitespace(input: &str) -> String {
    input.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn leading_major_minor(kernel_version: &str) -> &str {
    let bytes = kernel_version.as_bytes();
    let d1 = bytes.iter().take_while(|b| b.is_ascii_digit()).count();
    if d1 == 0 || bytes.get(d1) != Some(&b'.') {
        return "";
    }
    let d2 = bytes[d1 + 1..]
        .iter()
        .take_while(|b| b.is_ascii_digit())
        .count();
    if d2 == 0 {
        return "";
    }
    &kernel_version[..d1 + 1 + d2]
}

fn detect_host_os() -> (String, String, String, String) {
    #[cfg(target_os = "linux")]
    {
        let mut pretty = String::new();
        let mut version = String::new();
        if let Ok(os_release) = fs::read_to_string("/etc/os-release") {
            for line in os_release.lines() {
                if let Some(val) = line.strip_prefix("PRETTY_NAME=") {
                    pretty = val.trim().trim_matches('"').to_owned();
                } else if let Some(val) = line.strip_prefix("VERSION_ID=") {
                    version = val.trim().trim_matches('"').to_owned();
                }
            }
        }
        if pretty.is_empty() {
            pretty = String::from("Linux");
        }
        let kernel = fs::read_to_string("/proc/sys/kernel/osrelease")
            .map(|s| s.trim().to_owned())
            .unwrap_or_default();
        (pretty, version, String::from("linux"), kernel)
    }
    #[cfg(target_os = "windows")]
    {
        (
            String::from("Windows"),
            String::new(),
            String::from("winnt"),
            String::new(),
        )
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        (
            String::from(std::env::consts::OS),
            String::new(),
            String::from(std::env::consts::OS),
            String::new(),
        )
    }
}

fn parse_json_frames(items: &[Value]) -> Option<Vec<CrashFrame>> {
    if items.len() > STRICT_MAX_FRAMES {
        return None;
    }
    let mut frames = Vec::with_capacity(items.len());
    for item in items {
        let parts = item.as_array()?;
        if parts.len() != 2 && parts.len() != 4 {
            return None;
        }
        let module = parts[0].as_str()?;
        let offset_str = parts[1].as_str()?;
        if !matches_module(module) || !matches_hex_addr(offset_str) {
            return None;
        }
        let offset = u64::from_str_radix(offset_str.strip_prefix("0x")?, 16).ok()?;
        let (base, debug_id) = if parts.len() == 4 {
            let base_str = parts[2].as_str()?;
            let id_str = parts[3].as_str()?;
            if module == "other" || !matches_hex_addr(base_str) || !is_debug_id(id_str) {
                return None;
            }
            let b = u64::from_str_radix(base_str.strip_prefix("0x")?, 16).ok()?;
            (Some(b), Some(id_str.to_owned()))
        } else {
            (None, None)
        };
        frames.push(CrashFrame {
            module: module.to_owned(),
            offset,
            base,
            debug_id,
        });
    }
    Some(frames)
}

fn read_bounded_count(map: &Map<String, Value>, key: &str, max: i64) -> Option<i64> {
    let v = map.get(key)?.as_f64()?;
    if v.is_finite() && v >= 0.0 && v <= max as f64 && v.fract() == 0.0 {
        Some(v as i64)
    } else {
        None
    }
}

fn exact_keys(map: &Map<String, Value>, expected: &[&str]) -> bool {
    map.len() == expected.len() && expected.iter().all(|k| map.contains_key(*k))
}

fn is_valid_count(value: &Value) -> bool {
    value
        .as_f64()
        .is_some_and(|n| n.is_finite() && (0.0..=1e9).contains(&n) && n.fract() == 0.0)
}

fn is_valid_decimal(value: &Value) -> bool {
    value
        .as_f64()
        .is_some_and(|n| n.is_finite() && (0.0..1e4).contains(&n))
}

fn matches_os_version(s: &str) -> bool {
    (1..=24).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

fn matches_qt_version(s: &str) -> bool {
    let mut parts = s.split('.');
    let (Some(a), Some(b), Some(c), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    (1..=2).contains(&a.len())
        && (1..=3).contains(&b.len())
        && (1..=3).contains(&c.len())
        && a.bytes().all(|x| x.is_ascii_digit())
        && b.bytes().all(|x| x.is_ascii_digit())
        && c.bytes().all(|x| x.is_ascii_digit())
}

fn matches_exception_fingerprint(s: &str) -> bool {
    let mut parts = s.split(' ');
    let (Some(kind), Some(phase), Some(diag)) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    if !matches!(kind, FREEZE_TYPE | SLOW_START_TYPE)
        || !matches!(phase, "startup" | "running")
        || !matches!(diag, DIAGNOSIS_BUSY | DIAGNOSIS_STARVED | DIAGNOSIS_BLOCKED)
    {
        return false;
    }
    match (parts.next(), parts.next()) {
        (None, _) => true,
        (Some(frame), None) => {
            let Some((module, offset)) = frame.split_once('+') else {
                return false;
            };
            matches_module(module) && matches_hex_addr(offset)
        }
        _ => false,
    }
}

fn exception_conforms(obj: &Map<String, Value>) -> bool {
    if !exact_keys(obj, &["mechanism", "stacktrace", "type", "value"]) {
        return false;
    }
    let Some(ty) = obj.get("type").and_then(Value::as_str) else {
        return false;
    };
    if !matches_record_type(ty) || obj.get("value") != obj.get("type") {
        return false;
    }
    let Some(mech) = obj.get("mechanism").and_then(Value::as_object) else {
        return false;
    };
    if !exact_keys(mech, &["handled", "type"])
        || mech.get("handled") != Some(&Value::Bool(false))
        || !matches!(
            mech.get("type").and_then(Value::as_str),
            Some("signal" | "seh" | "watchdog" | "panic")
        )
    {
        return false;
    }
    let Some(stack) = obj.get("stacktrace").and_then(Value::as_object) else {
        return false;
    };
    if !exact_keys(stack, &["frames", "type"])
        || stack.get("type").and_then(Value::as_str) != Some("raw")
    {
        return false;
    }
    let Some(frames) = stack.get("frames").and_then(Value::as_array) else {
        return false;
    };
    if frames.len() > STRICT_MAX_FRAMES {
        return false;
    }
    for frame in frames {
        let Some(f) = frame.as_object() else {
            return false;
        };
        let addressed = exact_keys(
            f,
            &[
                "image_addr",
                "instruction_addr",
                "module",
                "offset",
                "platform",
            ],
        );
        let plain = exact_keys(f, &["module", "offset", "platform"]);
        if !(addressed || plain) {
            return false;
        }
        let Some(name) = f.get("module").and_then(Value::as_str) else {
            return false;
        };
        let Some(offset) = f.get("offset").and_then(Value::as_str) else {
            return false;
        };
        if f.get("platform").and_then(Value::as_str) != Some("native")
            || !matches_module(name)
            || !matches_hex_addr(offset)
        {
            return false;
        }
        if addressed {
            let Some(inst) = f.get("instruction_addr").and_then(Value::as_str) else {
                return false;
            };
            let Some(img) = f.get("image_addr").and_then(Value::as_str) else {
                return false;
            };
            if name == "other" || !matches_hex_addr(inst) || !matches_hex_addr(img) {
                return false;
            }
        }
    }
    true
}

fn exceptions_conform(value: &Value) -> bool {
    let Some(list) = value.as_array() else {
        return false;
    };
    if list.is_empty() || list.len() > 2 {
        return false;
    }
    for item in list {
        let Some(obj) = item.as_object() else {
            return false;
        };
        if !exception_conforms(obj) {
            return false;
        }
    }
    if list.len() == 1 {
        return true;
    }
    let first = list[0].get("type").and_then(Value::as_str);
    let second = list[1].get("type").and_then(Value::as_str);
    matches!(first, Some(FREEZE_TYPE) | Some(SLOW_START_TYPE))
        && second == Some(FREEZE_RENDER_THREAD_TYPE)
}

fn debug_images_conform(value: &Value) -> bool {
    let Some(images) = value.as_array() else {
        return false;
    };
    if images.is_empty() || images.len() > 2 * STRICT_MAX_FRAMES {
        return false;
    }
    for item in images {
        let Some(obj) = item.as_object() else {
            return false;
        };
        if !exact_keys(obj, &["code_file", "debug_id", "image_addr"]) {
            return false;
        }
        let (Some(file), Some(debug_id), Some(addr)) = (
            obj.get("code_file").and_then(Value::as_str),
            obj.get("debug_id").and_then(Value::as_str),
            obj.get("image_addr").and_then(Value::as_str),
        ) else {
            return false;
        };
        if file == "other"
            || !matches_module(file)
            || !is_debug_id(debug_id)
            || !matches_hex_addr(addr)
        {
            return false;
        }
    }
    true
}

fn settings_summary_conforms(value: &Value) -> bool {
    let Some(obj) = value.as_object() else {
        return false;
    };
    if obj.len() > 64 {
        return false;
    }
    for (key, val) in obj {
        if !(1..=32).contains(&key.len())
            || !key.bytes().all(|b| b.is_ascii_lowercase() || b == b' ')
        {
            return false;
        }
        let Some(text) = val.as_str() else {
            return false;
        };
        if !(1..=64).contains(&text.len())
            || !text.bytes().all(|b| {
                b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'+' | b',' | b' ' | b'-')
            })
        {
            return false;
        }
    }
    true
}

fn windows_summary_conforms(value: &Value) -> bool {
    let Some(list) = value.as_array() else {
        return false;
    };
    if list.is_empty() || list.len() > 64 {
        return false;
    }
    let mut active = 0usize;
    for item in list {
        let Some(obj) = item.as_object() else {
            return false;
        };
        if !exact_keys(obj, &["active", "tabs"]) {
            return false;
        }
        let Some(is_active) = obj.get("active").and_then(Value::as_bool) else {
            return false;
        };
        if !obj.get("tabs").is_some_and(is_valid_count) {
            return false;
        }
        if is_active {
            active += 1;
        }
    }
    active == 1
}
