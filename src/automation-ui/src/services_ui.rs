use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use hikari_automation::{
    ClipboardPort, FilePickerMode, FilePickerPort, FilePickerRequest, TextExtents, TextMeasurePort,
    parse_text_measure_style,
};

/// Thread-safe clipboard adapter bridging `hikari_automation::ClipboardPort` with the app clipboard.
#[derive(Debug, Clone, Default)]
pub struct AutomationClipboardPort {
    text: Arc<Mutex<String>>,
}

impl AutomationClipboardPort {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn shared_buffer(&self) -> Arc<Mutex<String>> {
        Arc::clone(&self.text)
    }

    pub fn host_text(&self) -> String {
        self.text.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn set_host_text(&self, value: impl Into<String>) {
        *self.text.lock().unwrap_or_else(|e| e.into_inner()) = value.into();
    }
}

impl ClipboardPort for AutomationClipboardPort {
    fn text(&self) -> String {
        self.text.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn set_text(&mut self, text: &str) -> bool {
        *self.text.lock().unwrap_or_else(|e| e.into_inner()) = text.to_owned();
        true
    }
}

/// Converts Aegisub wildcard strings (`"Label|*.ext;*.ext2|All|*"`) into file dialog name filters.
pub fn name_filters_of(wildcard: &str) -> Vec<String> {
    if wildcard.trim().is_empty() {
        return Vec::new();
    }
    let parts: Vec<&str> = wildcard.split('|').collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < parts.len() {
        let label = parts[i].trim();
        let patterns = parts.get(i + 1).copied().unwrap_or("").trim();
        if label.is_empty() && patterns.is_empty() {
            i += 2;
            continue;
        }
        let cleaned_patterns = patterns.replace(';', " ");
        if (label.contains('(') && label.contains(')')) || cleaned_patterns.is_empty() {
            out.push(label.to_owned());
        } else {
            out.push(format!("{label} ({cleaned_patterns})"));
        }
        i += 2;
    }
    out
}

pub type FilePickerReply = Box<dyn FnOnce(Option<Vec<String>>)>;

/// Controller for Automation `aegisub.dialog.open` / `save` file pickers: answers once and drops late replies after withdraw.
#[derive(Default)]
pub struct AutomationFilePickerController {
    open: bool,
    request: Option<FilePickerRequest>,
    reply: Option<FilePickerReply>,
}

impl AutomationFilePickerController {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn is_multiple(&self) -> bool {
        self.request
            .as_ref()
            .is_some_and(|r| r.mode == FilePickerMode::OpenMultiple)
    }

    pub fn is_save(&self) -> bool {
        self.request
            .as_ref()
            .is_some_and(|r| r.mode == FilePickerMode::Save)
    }

    pub fn title(&self) -> &str {
        self.request
            .as_ref()
            .map(|r| r.title.as_str())
            .unwrap_or("")
    }

    pub fn folder(&self) -> PathBuf {
        self.request
            .as_ref()
            .map(|r| PathBuf::from(&r.dir))
            .unwrap_or_default()
    }

    pub fn default_file(&self) -> &str {
        self.request.as_ref().map(|r| r.file.as_str()).unwrap_or("")
    }

    pub fn name_filters(&self) -> Vec<String> {
        self.request
            .as_ref()
            .map(|r| name_filters_of(&r.wildcard))
            .unwrap_or_default()
    }

    pub fn accept(&mut self, paths: Vec<PathBuf>) {
        if !self.open {
            return;
        }
        self.open = false;
        self.request = None;
        if let Some(reply) = self.reply.take() {
            let strings = paths
                .into_iter()
                .map(|p| p.to_string_lossy().into_owned())
                .collect();
            reply(Some(strings));
        }
    }

    pub fn reject(&mut self) {
        if !self.open {
            return;
        }
        self.open = false;
        self.request = None;
        if let Some(reply) = self.reply.take() {
            reply(None);
        }
    }
}

impl FilePickerPort for AutomationFilePickerController {
    fn pick(&mut self, request: FilePickerRequest, reply: Box<dyn FnOnce(Option<Vec<String>>)>) {
        self.open = true;
        self.request = Some(request);
        self.reply = Some(reply);
    }

    fn withdraw(&mut self) {
        self.open = false;
        self.request = None;
        self.reply = None;
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FontFaceMetrics {
    pub advance_ratio: f64,
    pub descent_ratio: f64,
    pub ext_lead_ratio: f64,
}

impl Default for FontFaceMetrics {
    fn default() -> Self {
        Self {
            advance_ratio: 0.52,
            descent_ratio: 0.22,
            ext_lead_ratio: 0.0,
        }
    }
}

/// Text measure port honoring ASS `scale_x`/`scale_y`/`spacing` scaling and dynamic face registration.
#[derive(Debug, Clone)]
pub struct ScaledTextMeasurePort {
    faces: HashMap<String, FontFaceMetrics>,
    fallback: FontFaceMetrics,
    generation: u64,
}

impl Default for ScaledTextMeasurePort {
    fn default() -> Self {
        Self::new()
    }
}

impl ScaledTextMeasurePort {
    pub fn new() -> Self {
        Self {
            faces: HashMap::new(),
            fallback: FontFaceMetrics::default(),
            generation: 1,
        }
    }

    pub fn register_face(&mut self, family: impl Into<String>, metrics: FontFaceMetrics) {
        self.faces.insert(family.into().to_lowercase(), metrics);
        self.generation += 1;
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    fn metrics_for(&self, family: &str) -> FontFaceMetrics {
        self.faces
            .get(&family.to_lowercase())
            .copied()
            .unwrap_or(self.fallback)
    }
}

impl TextMeasurePort for ScaledTextMeasurePort {
    fn measure(&mut self, style_fields: &[String], text: &str) -> Option<TextExtents> {
        let style = parse_text_measure_style(style_fields);
        if text.is_empty() {
            return Some(TextExtents {
                width: 0.0,
                height: 0.0,
                descent: 0.0,
                ext_lead: 0.0,
            });
        }
        let metrics = self.metrics_for(&style.font_family);
        let sx = style.scale_x / 100.0;
        let sy = style.scale_y / 100.0;
        let bold_factor = if style.bold { 1.06 } else { 1.0 };
        let chars = text.chars().count() as f64;
        let raw_width = chars * style.font_size * metrics.advance_ratio * bold_factor
            + (chars - 1.0).max(0.0) * style.spacing;
        Some(TextExtents {
            width: raw_width * sx,
            height: style.font_size * sy,
            descent: style.font_size * metrics.descent_ratio * sy,
            ext_lead: style.font_size * metrics.ext_lead_ratio * sy,
        })
    }
}
