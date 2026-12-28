use quick_xml::escape::resolve_predefined_entity;
use quick_xml::events::{BytesDecl, BytesEnd, BytesStart, BytesText, Event};
use quick_xml::{Reader, Writer};
use serde::{Deserialize, Serialize};

use crate::mux::{EDITION_NAMES_MIN_VERSION, MkvToolNixVersion, MuxError};
use crate::timecodes::Timecodes;

/// One localized display name on a Matroska chapter atom.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChapterDisplay {
    pub title: String,
    pub language_bcp47: String,
    pub language_legacy: Option<String>,
}

/// One Matroska `ChapterAtom` (supports nested sub-chapters per Q932).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChapterAtom {
    pub uid: Option<u64>,
    pub start_ns: u64,
    pub end_ns: Option<u64>,
    pub hidden: bool,
    pub enabled: bool,
    pub displays: Vec<ChapterDisplay>,
    pub children: Vec<ChapterAtom>,
}

/// One Matroska `EditionEntry`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChapterEdition {
    pub uid: Option<u64>,
    pub default: bool,
    pub hidden: bool,
    pub ordered: bool,
    #[serde(default)]
    pub displays: Vec<ChapterDisplay>,
    pub atoms: Vec<ChapterAtom>,
}

/// Complete Matroska chapter document (multiple editions + nested atoms).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChapterSet {
    pub editions: Vec<ChapterEdition>,
}

impl ChapterSet {
    pub fn is_empty(&self) -> bool {
        self.editions.iter().all(|e| e.atoms.is_empty())
    }

    /// The first chapter without the end that each one of an ordered edition needs.
    pub fn without_needed_end(&self) -> Option<&ChapterAtom> {
        fn without_end(atoms: &[ChapterAtom]) -> Option<&ChapterAtom> {
            atoms.iter().find_map(|atom| match atom.end_ns {
                None => Some(atom),
                Some(_) => without_end(&atom.children),
            })
        }
        let mut ordered = self.editions.iter().filter(|edition| edition.ordered);
        ordered.find_map(|edition| without_end(&edition.atoms))
    }

    /// Shifts and clips chapters to `[offset_ns, end_ns)` for a segment cut starting at `offset_ns`.
    pub fn trim_to_range(&self, offset_ns: u64, end_ns: u64) -> Self {
        fn trim_atoms(atoms: &[ChapterAtom], offset_ns: u64, end_ns: u64) -> Vec<ChapterAtom> {
            let mut out = Vec::new();
            for (idx, atom) in atoms.iter().enumerate() {
                if atom.start_ns >= end_ns {
                    continue;
                }
                let effective_end = atom
                    .end_ns
                    .or_else(|| atoms.get(idx + 1).map(|next| next.start_ns))
                    .unwrap_or(u64::MAX);
                if effective_end <= offset_ns {
                    continue;
                }
                let start_ns = atom.start_ns.saturating_sub(offset_ns);
                let clipped_end = atom.end_ns.map(|e| e.min(end_ns).saturating_sub(offset_ns));
                if let Some(e) = clipped_end
                    && e <= start_ns
                {
                    continue;
                }
                let mut cloned = atom.clone();
                cloned.start_ns = start_ns;
                cloned.end_ns = clipped_end;
                cloned.children = trim_atoms(&atom.children, offset_ns, end_ns);
                out.push(cloned);
            }
            out
        }
        if end_ns <= offset_ns {
            return Self::default();
        }
        let editions = self
            .editions
            .iter()
            .filter_map(|ed| {
                let atoms = trim_atoms(&ed.atoms, offset_ns, end_ns);
                (!atoms.is_empty()).then(|| ChapterEdition {
                    atoms,
                    ..ed.clone()
                })
            })
            .collect();
        Self { editions }
    }
}

const MAX_CHAPTER_DEPTH: usize = 64;

/// Parses a Matroska XML chapter file (as produced by `mkvextract chapters`) into [`ChapterSet`].
pub fn parse_chapters_xml(xml: &[u8]) -> Result<ChapterSet, MuxError> {
    let mut reader = Reader::from_reader(xml);

    let mut editions: Vec<ChapterEdition> = Vec::new();
    let mut cur_edition: Option<ChapterEdition> = None;
    let mut atom_stack: Vec<ChapterAtom> = Vec::new();
    let mut cur_display: Option<ChapterDisplay> = None;
    let mut text = String::new();
    let mut buf = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                match name.as_str() {
                    "EditionEntry" => {
                        cur_edition = Some(ChapterEdition::default());
                    }
                    "ChapterAtom" => {
                        if atom_stack.len() >= MAX_CHAPTER_DEPTH {
                            return Err(bad_chapters(format!(
                                "Chapter nesting exceeds maximum depth of {MAX_CHAPTER_DEPTH}"
                            )));
                        }
                        atom_stack.push(ChapterAtom {
                            uid: None,
                            start_ns: 0,
                            end_ns: None,
                            hidden: false,
                            enabled: true,
                            displays: Vec::new(),
                            children: Vec::new(),
                        });
                    }
                    "ChapterDisplay" | "EditionDisplay" => {
                        cur_display = Some(ChapterDisplay {
                            title: String::new(),
                            language_bcp47: String::new(),
                            language_legacy: None,
                        });
                    }
                    _ => {}
                }
                text.clear();
            }
            Ok(Event::Text(part)) => text.push_str(&part.decode().map_err(bad_text)?),
            Ok(Event::CData(part)) => text.push_str(&part.decode().map_err(bad_text)?),
            Ok(Event::GeneralRef(entity)) => {
                let known = match entity.resolve_char_ref().map_err(bad_text)? {
                    Some(c) => Some(c.to_string()),
                    None => {
                        let name = entity.decode().map_err(bad_text)?;
                        resolve_predefined_entity(&name).map(str::to_owned)
                    }
                };
                text.push_str(&known.ok_or_else(|| bad_text("unknown entity"))?);
            }
            Ok(Event::End(e)) => {
                let text = std::mem::take(&mut text);
                let text = text.trim();
                let name = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                match name.as_str() {
                    "EditionUID" => {
                        if let Some(ed) = cur_edition.as_mut() {
                            ed.uid = text.parse().ok();
                        }
                    }
                    "EditionFlagDefault" => {
                        if let Some(ed) = cur_edition.as_mut() {
                            ed.default = text == "1";
                        }
                    }
                    "EditionFlagHidden" => {
                        if let Some(ed) = cur_edition.as_mut() {
                            ed.hidden = text == "1";
                        }
                    }
                    "EditionFlagOrdered" => {
                        if let Some(ed) = cur_edition.as_mut() {
                            ed.ordered = text == "1";
                        }
                    }
                    "ChapterUID" => {
                        if let Some(atom) = atom_stack.last_mut() {
                            atom.uid = text.parse().ok();
                        }
                    }
                    "ChapterTimeStart" => {
                        let start = parse_timestamp_ns(text).ok_or_else(|| {
                            bad_chapters(format!("Invalid ChapterTimeStart: {text}"))
                        })?;
                        if let Some(atom) = atom_stack.last_mut() {
                            atom.start_ns = start;
                        }
                    }
                    "ChapterTimeEnd" => {
                        let end = parse_timestamp_ns(text).ok_or_else(|| {
                            bad_chapters(format!("Invalid ChapterTimeEnd: {text}"))
                        })?;
                        if let Some(atom) = atom_stack.last_mut() {
                            atom.end_ns = Some(end);
                        }
                    }
                    "ChapterFlagHidden" => {
                        if let Some(atom) = atom_stack.last_mut() {
                            atom.hidden = text == "1";
                        }
                    }
                    "ChapterFlagEnabled" => {
                        if let Some(atom) = atom_stack.last_mut() {
                            atom.enabled = text != "0";
                        }
                    }
                    "ChapterString" | "EditionString" => {
                        if let Some(disp) = cur_display.as_mut() {
                            disp.title = text.to_owned();
                        }
                    }
                    "ChapLanguageIETF" | "EditionLanguageIETF" => {
                        if let Some(disp) = cur_display.as_mut() {
                            disp.language_bcp47 = text.to_owned();
                        }
                    }
                    "ChapterLanguage" => {
                        if let Some(disp) = cur_display.as_mut() {
                            disp.language_legacy = Some(text.to_owned());
                        }
                    }
                    "ChapterDisplay" | "EditionDisplay" => {
                        let displays = if name == "ChapterDisplay" {
                            atom_stack.last_mut().map(|atom| &mut atom.displays)
                        } else {
                            cur_edition.as_mut().map(|edition| &mut edition.displays)
                        };
                        if let (Some(mut disp), Some(displays)) = (cur_display.take(), displays) {
                            if disp.language_bcp47.is_empty() {
                                disp.language_bcp47 = disp
                                    .language_legacy
                                    .clone()
                                    .unwrap_or_else(|| "und".to_owned());
                            }
                            displays.push(disp);
                        }
                    }
                    "ChapterAtom" => {
                        if let Some(atom) = atom_stack.pop() {
                            if let Some(parent) = atom_stack.last_mut() {
                                parent.children.push(atom);
                            } else if let Some(ed) = cur_edition.as_mut() {
                                ed.atoms.push(atom);
                            }
                        }
                    }
                    "EditionEntry" => {
                        if let Some(ed) = cur_edition.take() {
                            editions.push(ed);
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => {
                return Err(bad_chapters(format!("Malformed chapter XML: {e}")));
            }
            _ => {}
        }
        buf.clear();
    }

    Ok(ChapterSet { editions })
}

fn bad_chapters(reason: impl Into<String>) -> MuxError {
    MuxError::BadChapters {
        reason: reason.into(),
    }
}

fn bad_text(e: impl std::fmt::Display) -> MuxError {
    bad_chapters(format!("XML text error: {e}"))
}

/// Writes the chapter file `mkvmerge --chapters` takes. An MKVToolNix before
/// [`EDITION_NAMES_MIN_VERSION`] refuses a file with edition names, so those are left out for it. Every
/// version refuses an edition without chapters, so that is left out too.
pub fn write_chapters_xml(
    chapters: &ChapterSet,
    version: MkvToolNixVersion,
) -> Result<String, MuxError> {
    let mut writer = Writer::new_with_indent(Vec::new(), b' ', 2);
    let err = |e: std::io::Error| bad_chapters(format!("XML write error: {e}"));

    writer
        .write_event(Event::Decl(BytesDecl::new("1.0", Some("UTF-8"), None)))
        .map_err(err)?;
    writer
        .write_event(Event::Start(BytesStart::new("Chapters")))
        .map_err(err)?;

    let with_chapters = chapters.editions.iter().filter(|ed| !ed.atoms.is_empty());
    for ed in with_chapters {
        writer
            .write_event(Event::Start(BytesStart::new("EditionEntry")))
            .map_err(err)?;
        if let Some(uid) = ed.uid {
            write_text_elem(&mut writer, "EditionUID", &uid.to_string()).map_err(err)?;
        }
        write_text_elem(&mut writer, "EditionFlagDefault", flag01(ed.default)).map_err(err)?;
        write_text_elem(&mut writer, "EditionFlagHidden", flag01(ed.hidden)).map_err(err)?;
        write_text_elem(&mut writer, "EditionFlagOrdered", flag01(ed.ordered)).map_err(err)?;
        if version >= EDITION_NAMES_MIN_VERSION {
            for name in &ed.displays {
                write_edition_name(&mut writer, name).map_err(err)?;
            }
        }
        for atom in &ed.atoms {
            write_atom_xml(&mut writer, atom).map_err(err)?;
        }
        writer
            .write_event(Event::End(BytesEnd::new("EditionEntry")))
            .map_err(err)?;
    }

    writer
        .write_event(Event::End(BytesEnd::new("Chapters")))
        .map_err(err)?;

    String::from_utf8(writer.into_inner()).map_err(|e| bad_chapters(format!("UTF-8 error: {e}")))
}

fn write_atom_xml(writer: &mut Writer<Vec<u8>>, atom: &ChapterAtom) -> std::io::Result<()> {
    writer.write_event(Event::Start(BytesStart::new("ChapterAtom")))?;
    if let Some(uid) = atom.uid {
        write_text_elem(writer, "ChapterUID", &uid.to_string())?;
    }
    write_text_elem(
        writer,
        "ChapterTimeStart",
        &format_timestamp_ns(atom.start_ns),
    )?;
    if let Some(end_ns) = atom.end_ns {
        write_text_elem(writer, "ChapterTimeEnd", &format_timestamp_ns(end_ns))?;
    }
    write_text_elem(writer, "ChapterFlagHidden", flag01(atom.hidden))?;
    write_text_elem(writer, "ChapterFlagEnabled", flag01(atom.enabled))?;
    for disp in &atom.displays {
        writer.write_event(Event::Start(BytesStart::new("ChapterDisplay")))?;
        write_text_elem(writer, "ChapterString", &disp.title)?;
        if !disp.language_bcp47.is_empty() {
            write_text_elem(writer, "ChapLanguageIETF", &disp.language_bcp47)?;
        }
        if let Some(legacy) = &disp.language_legacy {
            write_text_elem(writer, "ChapterLanguage", legacy)?;
        }
        writer.write_event(Event::End(BytesEnd::new("ChapterDisplay")))?;
    }
    for child in &atom.children {
        write_atom_xml(writer, child)?;
    }
    writer.write_event(Event::End(BytesEnd::new("ChapterAtom")))
}

fn write_edition_name(writer: &mut Writer<Vec<u8>>, name: &ChapterDisplay) -> std::io::Result<()> {
    writer.write_event(Event::Start(BytesStart::new("EditionDisplay")))?;
    write_text_elem(writer, "EditionString", &name.title)?;
    if !name.language_bcp47.is_empty() {
        write_text_elem(writer, "EditionLanguageIETF", &name.language_bcp47)?;
    }
    writer.write_event(Event::End(BytesEnd::new("EditionDisplay")))
}

fn write_text_elem(writer: &mut Writer<Vec<u8>>, tag: &str, text: &str) -> std::io::Result<()> {
    writer.write_event(Event::Start(BytesStart::new(tag)))?;
    writer.write_event(Event::Text(BytesText::new(text)))?;
    writer.write_event(Event::End(BytesEnd::new(tag)))
}

fn flag01(v: bool) -> &'static str {
    if v { "1" } else { "0" }
}

/// Parses an OGM chapter text file (`CHAPTER01=00:00:00.000` / `CHAPTER01NAME=...`).
pub fn parse_chapters_ogm(text: &str, default_language: &str) -> Result<ChapterSet, MuxError> {
    let mut times: Vec<(String, u64)> = Vec::new();
    let mut names: std::collections::BTreeMap<String, String> = std::collections::BTreeMap::new();

    for raw_line in text.lines() {
        let line = raw_line.trim().trim_start_matches('\u{FEFF}');
        if line.is_empty() {
            continue;
        }
        let Some((key, val)) = line.split_once('=') else {
            continue;
        };
        let key_up = key.trim().to_ascii_uppercase();
        if let Some(rest) = key_up.strip_prefix("CHAPTER") {
            if let Some(num) = rest.strip_suffix("NAME") {
                names.insert(num.to_owned(), val.trim().to_owned());
            } else if !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()) {
                let ns = parse_timestamp_ns(val.trim())
                    .ok_or_else(|| bad_chapters(format!("Invalid OGM timestamp: {val}")))?;
                times.push((rest.to_owned(), ns));
            }
        }
    }

    let atoms: Vec<ChapterAtom> = times
        .into_iter()
        .map(|(num, start_ns)| {
            let title = names
                .remove(&num)
                .unwrap_or_else(|| format!("Chapter {num}"));
            ChapterAtom {
                uid: None,
                start_ns,
                end_ns: None,
                hidden: false,
                enabled: true,
                displays: vec![ChapterDisplay {
                    title,
                    language_bcp47: default_language.to_owned(),
                    language_legacy: None,
                }],
                children: Vec::new(),
            }
        })
        .collect();

    Ok(ChapterSet {
        editions: if atoms.is_empty() {
            Vec::new()
        } else {
            vec![ChapterEdition {
                default: true,
                atoms,
                ..ChapterEdition::default()
            }]
        },
    })
}

/// The text after the marker in an Effect that marks a Line as a chapter, `None` in any other Effect.
pub fn chapter_marker(effect: &str) -> Option<&str> {
    let effect = effect.trim();
    let (marker, name) = effect
        .split_once(char::is_whitespace)
        .unwrap_or((effect, ""));
    let marks = ["chapter", "chptr"]
        .iter()
        .any(|word| marker.eq_ignore_ascii_case(word));
    marks.then(|| name.trim())
}

/// Builds chapters from ASS subtitle lines whose Effect is `chapter` or `chptr` (Q931).
pub fn chapters_from_marked_lines(lines: &[(i64, &str, &str)], language: &str) -> ChapterSet {
    let mut atoms = Vec::new();
    for &(start_ms, effect, text) in lines {
        let Some(after_marker) = chapter_marker(effect) else {
            continue;
        };
        let title = if after_marker.is_empty() {
            text.trim()
        } else {
            after_marker
        }
        .to_owned();
        let start_ns = (start_ms.max(0) as u64).saturating_mul(1_000_000);
        atoms.push(ChapterAtom {
            uid: None,
            start_ns,
            end_ns: None,
            hidden: false,
            enabled: true,
            displays: vec![ChapterDisplay {
                title,
                language_bcp47: language.to_owned(),
                language_legacy: None,
            }],
            children: Vec::new(),
        });
    }
    ChapterSet {
        editions: if atoms.is_empty() {
            Vec::new()
        } else {
            vec![ChapterEdition {
                default: true,
                atoms,
                ..ChapterEdition::default()
            }]
        },
    }
}

/// Generates evenly spaced chapters every `interval_ms` across `duration_ms` using `name_pattern` (e.g. `"Chapter {n}"`).
pub fn chapters_every_interval(
    duration_ms: u64,
    interval_ms: u64,
    name_pattern: &str,
    language: &str,
) -> ChapterSet {
    if interval_ms == 0 || duration_ms == 0 {
        return ChapterSet::default();
    }
    let mut atoms = Vec::new();
    let mut pos = 0u64;
    let mut n = 1usize;
    while pos < duration_ms {
        let title = name_pattern.replace("{n}", &n.to_string());
        atoms.push(ChapterAtom {
            uid: None,
            start_ns: pos.saturating_mul(1_000_000),
            end_ns: None,
            hidden: false,
            enabled: true,
            displays: vec![ChapterDisplay {
                title,
                language_bcp47: language.to_owned(),
                language_legacy: None,
            }],
            children: Vec::new(),
        });
        pos = pos.saturating_add(interval_ms);
        n += 1;
    }
    ChapterSet {
        editions: vec![ChapterEdition {
            default: true,
            atoms,
            ..ChapterEdition::default()
        }],
    }
}

/// Snaps every chapter start/end timestamp to its frame start using mkvmerge's millisecond-rounded timecodes (Q933).
pub fn snap_chapters_to_frames(chapters: &mut ChapterSet, timecodes: &Timecodes) {
    if timecodes.numerator <= 0 {
        return;
    }
    for ed in &mut chapters.editions {
        for atom in &mut ed.atoms {
            snap_atom(atom, timecodes);
        }
    }
}

fn snap_atom(atom: &mut ChapterAtom, timecodes: &Timecodes) {
    let start_ms = ((atom.start_ns + 500_000) / 1_000_000) as i64;
    let snapped_ms = timecodes.snap_ms_to_frame_start(start_ms);
    atom.start_ns = (snapped_ms.max(0) as u64) * 1_000_000;
    if let Some(end_ns) = atom.end_ns {
        let end_ms = ((end_ns + 500_000) / 1_000_000) as i64;
        let snapped_end = timecodes.snap_ms_to_frame_start(end_ms);
        atom.end_ns = Some((snapped_end.max(0) as u64) * 1_000_000);
    }
    for child in &mut atom.children {
        snap_atom(child, timecodes);
    }
}

/// Shifts all chapter timestamps by `delta_ms` (clamped at 0).
pub fn shift_chapters(chapters: &mut ChapterSet, delta_ms: i64) {
    let delta_ns = delta_ms.saturating_mul(1_000_000) as i128;
    for ed in &mut chapters.editions {
        for atom in &mut ed.atoms {
            shift_atom(atom, delta_ns);
        }
    }
}

fn shift_atom(atom: &mut ChapterAtom, delta_ns: i128) {
    atom.start_ns = (i128::from(atom.start_ns) + delta_ns).max(0) as u64;
    if let Some(end) = atom.end_ns {
        atom.end_ns = Some((i128::from(end) + delta_ns).max(0) as u64);
    }
    for child in &mut atom.children {
        shift_atom(child, delta_ns);
    }
}

/// Parses `HH:MM:SS.nnnnnnnnn` (or `HH:MM:SS.mmm`) into nanoseconds.
pub fn parse_timestamp_ns(s: &str) -> Option<u64> {
    let mut parts = s.trim().split(':');
    let h: u64 = parts.next()?.parse().ok()?;
    let m: u64 = parts.next()?.parse().ok()?;
    let sec_part = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    let (sec_str, frac_str) = match sec_part.split_once('.') {
        Some((a, b)) => (a, b),
        None => (sec_part, ""),
    };
    let sec: u64 = sec_str.parse().ok()?;
    let mut frac_digits = frac_str.chars().take(9).collect::<String>();
    while frac_digits.len() < 9 {
        frac_digits.push('0');
    }
    let ns: u64 = frac_digits.parse().ok()?;
    Some(
        h.saturating_mul(3600)
            .saturating_add(m.saturating_mul(60))
            .saturating_add(sec)
            .saturating_mul(1_000_000_000)
            .saturating_add(ns),
    )
}

/// Formats nanoseconds as Matroska `HH:MM:SS.nnnnnnnnn`.
pub fn format_timestamp_ns(ns: u64) -> String {
    let total_secs = ns / 1_000_000_000;
    let rem_ns = ns % 1_000_000_000;
    let h = total_secs / 3600;
    let m = (total_secs % 3600) / 60;
    let s = total_secs % 60;
    format!("{h:02}:{m:02}:{s:02}.{rem_ns:09}")
}
