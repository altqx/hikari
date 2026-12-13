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
        if extradata_value(&line.extra, KARA_SOURCE_KEY).is_none()
            && extradata_value(&line.extra, KARA_FROM_KEY).is_none()
        {
            return None;
        }
        let mut updated = (**line).clone();
        updated
            .extra
            .retain(|e| e.key != KARA_SOURCE_KEY && e.key != KARA_FROM_KEY);
        Some(SharedLine::new(updated))
    });
    out
}

fn append_fake_extents(out: &mut HostServiceReply, style: &[String], text: &str) {
    let number = |i: usize| -> f64 {
        style
            .get(i)
            .and_then(|s| s.trim().parse::<f64>().ok())
            .unwrap_or(0.0)
    };
    let size = number(2);
    let scale_x = number(11) / 100.0;
    let scale_y = number(12) / 100.0;
    let spacing = number(13);
    let mut ems = 0.0;
    let mut chars = 0i32;
    for c in text.chars() {
        ems += if (c as u32) >= 0x2E80 { 1.0 } else { 0.55 };
        chars += 1;
    }
    out.numbers.extend_from_slice(&[
        ems * size * scale_x + spacing * f64::from(chars),
        size * scale_y,
        size * 0.21,
        0.0,
    ]);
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
