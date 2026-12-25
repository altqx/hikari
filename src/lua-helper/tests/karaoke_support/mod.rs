#![allow(dead_code)]

use hikari_ass::{
    KARA_FROM_KEY, KARA_SOURCE_KEY, SaveOptions, ass_line_text, encode_ass, extradata_value,
    load_ass,
};
use hikari_document::SubtitleDocument;
use hikari_lua_protocol::{HostService, HostServiceReply, HostServiceRequest};
use hikari_subtitle::{Line, LineFields as _, SharedLine};
use std::path::{Path, PathBuf};

pub fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("src")
        .parent()
        .expect("repo root")
        .to_path_buf()
}

pub fn helper_path() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_hikari-lua-helper"))
}

pub fn include_dir() -> String {
    repo_root()
        .join("Automation/automation/Include")
        .to_string_lossy()
        .into_owned()
}

pub fn corpus_dir() -> PathBuf {
    repo_root().join("tests/backends/karaoke-corpus")
}

pub fn presets_dir() -> PathBuf {
    repo_root().join("src/automation/karaoke-presets")
}

pub fn preset_fixtures_dir() -> PathBuf {
    repo_root().join("tests/backends/karaoke-presets")
}

pub fn load_ass_file(path: &Path) -> SubtitleDocument {
    let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    SubtitleDocument::new(load_ass(&bytes).document)
}

pub fn load_ass_text(text: &str) -> SubtitleDocument {
    SubtitleDocument::new(load_ass(text.as_bytes()).document)
}

pub fn encode_ass_text(doc: &SubtitleDocument) -> String {
    String::from_utf8_lossy(&encode_ass(doc.parts(), SaveOptions::default())).into_owned()
}

pub fn line_text(line: &Line) -> String {
    let mut buf = Vec::new();
    let view = line.view();
    ass_line_text(line, &view, b"", &mut buf);
    String::from_utf8_lossy(&buf).into_owned()
}

pub fn without_karaoke_marks(doc: &SubtitleDocument) -> SubtitleDocument {
    let mut out = doc.clone();
    out.update_lines(|line| {
        if extradata_value(line.extra(), KARA_SOURCE_KEY).is_none()
            && extradata_value(line.extra(), KARA_FROM_KEY).is_none()
        {
            return None;
        }
        let mut updated = (**line).clone();
        updated.edit_extra(|extra| {
            extra.retain(|e| e.key != KARA_SOURCE_KEY && e.key != KARA_FROM_KEY);
        });
        Some(SharedLine::new(updated))
    });
    out
}

fn compute_fake_extents(
    size: f64,
    scale_x: f64,
    scale_y: f64,
    spacing: f64,
    text: &str,
) -> hikari_seams::TextExtents {
    let mut ems = 0.0;
    let mut chars = 0i32;
    for c in text.chars() {
        ems += if (c as u32) >= 0x2E80 { 1.0 } else { 0.55 };
        chars += 1;
    }
    hikari_seams::TextExtents {
        width: ems * size * scale_x + spacing * f64::from(chars),
        height: size * scale_y,
        descent: size * 0.21,
        ext_lead: 0.0,
    }
}

fn append_fake_extents(out: &mut HostServiceReply, style: &[String], text: &str) {
    let number = |i: usize| -> f64 {
        style
            .get(i)
            .and_then(|s| s.trim().parse::<f64>().ok())
            .unwrap_or(0.0)
    };
    let ext = compute_fake_extents(
        number(2),
        number(11) / 100.0,
        number(12) / 100.0,
        number(13),
        text,
    );
    out.numbers
        .extend_from_slice(&[ext.width, ext.height, ext.descent, ext.ext_lead]);
}

pub struct FakeMeasure;

impl hikari_seams::TextMeasurePort for FakeMeasure {
    fn measure(
        &self,
        style: &hikari_seams::TextMeasureStyle,
        text: &str,
    ) -> Option<hikari_seams::TextExtents> {
        Some(compute_fake_extents(
            style.font_size,
            style.scale_x / 100.0,
            style.scale_y / 100.0,
            style.spacing,
            text,
        ))
    }
}

pub fn fake_measure_reply(r: &HostServiceRequest) -> HostServiceReply {
    let mut out = HostServiceReply::default();
    match r.service {
        HostService::TextExtents => {
            if let Some(first) = r.strings.first() {
                append_fake_extents(&mut out, &r.style, first);
            }
        }
        HostService::TextExtentsMany => {
            for text in &r.strings {
                append_fake_extents(&mut out, &r.style, text);
                out.integers.push(1);
            }
        }
        _ => return HostServiceReply::unavailable(),
    }
    out
}
