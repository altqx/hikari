use crate::binding::UnsupportedEdit;
use crate::reconcile::text;
use hikari_document::SubtitleDocument;
use hikari_hss::{
    HssHeader, format_hss_number, is_view_state_key, parse_hss_number, script_path_fits_ass,
    script_paths_of, script_paths_value,
};
use hikari_subtitle::{Record, SectionKind, SharedLine};

pub(crate) const PROJECT_GARBAGE: &[u8] = b"[Aegisub Project Garbage]";

const VIDEO: &str = "Video File";
const AUDIO: &str = "Audio File";
const AUDIO_TRACK: &str = "Audio Track";
const KEYFRAMES: &str = "Keyframes File";
const TIMECODES: &str = "Timecodes File";
const AR_MODE: &str = "Video AR Mode";
const AR_VALUE: &str = "Video AR Value";
const SCRIPTS: &str = "Automation Scripts";
const FILTERS: &str = "Export Filters";
const KEYS: [&str; 8] = [
    VIDEO, AUDIO, KEYFRAMES, TIMECODES, AR_MODE, AR_VALUE, SCRIPTS, FILTERS,
];

/// A path outside the file's reach: `.hss` holds only relative paths, so the app keeps it in the User folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalPath {
    pub key: String,
    pub path: String,
}

/// The media, automation and export fields a Document keeps in `[Aegisub Project Garbage]`.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Media {
    video: Option<String>,
    audio: Option<String>,
    keyframes: Option<String>,
    timecodes: Option<String>,
    aspect: Option<f64>,
    automation: Vec<String>,
    export_steps: Vec<String>,
}

pub(crate) fn garbage_pairs(header: &HssHeader) -> Vec<(Vec<u8>, Vec<u8>)> {
    let mut pairs = Vec::new();
    let mut push = |key: &str, value: String| {
        pairs.push((key.as_bytes().to_vec(), value.into_bytes()));
    };
    for (key, path) in [
        (VIDEO, &header.video),
        (AUDIO, &header.audio),
        (KEYFRAMES, &header.keyframes),
        (TIMECODES, &header.timecodes),
    ] {
        if let Some(path) = path {
            push(key, path.clone());
        }
    }
    if let Some(aspect) = header.video_aspect {
        push(AR_MODE, "4".to_owned());
        push(AR_VALUE, format_hss_number(aspect));
    }
    if !header.automation.is_empty() {
        push(SCRIPTS, script_paths_value(&header.automation, ""));
    }
    if !header.export_steps.is_empty() {
        push(FILTERS, header.export_steps.join("|"));
    }
    pairs
}

pub(crate) fn is_dummy(path: &str) -> bool {
    path.starts_with('?') || path.starts_with("dummy-audio:")
}

pub(crate) fn is_absolute(path: &str) -> bool {
    let bytes = path.as_bytes();
    matches!(bytes.first(), Some(b'/' | b'\\'))
        || (bytes.len() > 1 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':')
}

impl Media {
    pub(crate) fn of(document: &SubtitleDocument) -> Self {
        let value = |key: &str| {
            document
                .project_garbage(key.as_bytes())
                .map(|v| text(&v).trim().to_owned())
                .filter(|v| !v.is_empty())
        };
        let path = |key: &str| value(key).map(|v| v.replace('\\', "/"));
        let list = |key: &str| -> Vec<String> {
            value(key)
                .iter()
                .flat_map(|v| v.split('|'))
                .map(|v| v.trim().to_owned())
                .filter(|v| !v.is_empty())
                .collect()
        };
        let ratio = || value(AR_VALUE).and_then(|v| parse_hss_number(&v));
        let aspect = match value(AR_MODE).as_deref() {
            Some("1") => Some(4.0 / 3.0),
            Some("2") => Some(16.0 / 9.0),
            Some("3") => Some(2.35),
            Some("4") => ratio(),
            _ => None,
        };
        Self {
            video: path(VIDEO),
            audio: path(AUDIO),
            keyframes: path(KEYFRAMES),
            timecodes: path(TIMECODES),
            aspect,
            automation: value(SCRIPTS).map_or_else(Vec::new, |v| script_paths_of(&v)),
            export_steps: list(FILTERS),
        }
    }

    /// The paths that are still as in `shown`, but for the `placed` keys.
    pub(crate) fn paths_kept_from<'a>(
        &'a mut self,
        shown: &'a Self,
        placed: &'a [Vec<u8>],
    ) -> impl Iterator<Item = &'a mut String> {
        let files = [
            (VIDEO, &mut self.video, &shown.video),
            (AUDIO, &mut self.audio, &shown.audio),
            (KEYFRAMES, &mut self.keyframes, &shown.keyframes),
            (TIMECODES, &mut self.timecodes, &shown.timecodes),
        ]
        .into_iter()
        .filter(|(key, now, was)| *now == *was && !placed.iter().any(|p| p == key.as_bytes()))
        .filter_map(|(_, now, _)| now.as_mut());
        let scripts = self.automation.iter_mut();
        files.chain(scripts.filter(|path| shown.automation.contains(path)))
    }

    /// Takes out the absolute paths, which `.hss` never holds.
    pub(crate) fn split_local(mut self) -> (Self, Vec<LocalPath>) {
        let mut local = Vec::new();
        for (key, slot) in [
            (VIDEO, &mut self.video),
            (AUDIO, &mut self.audio),
            (KEYFRAMES, &mut self.keyframes),
            (TIMECODES, &mut self.timecodes),
        ] {
            if let Some(path) = slot.take_if(|path| is_absolute(path)) {
                local.push(LocalPath {
                    key: key.to_owned(),
                    path,
                });
            }
        }
        self.automation.retain(|path| {
            let absolute = is_absolute(path);
            if absolute {
                local.push(LocalPath {
                    key: SCRIPTS.to_owned(),
                    path: path.clone(),
                });
            }
            !absolute
        });
        (self, local)
    }

    /// Writes the fields that differ from `shown`, the media the header gave the Document.
    pub(crate) fn apply(&self, shown: &Self, header: &mut HssHeader) {
        let before = header.clone();
        for (new, old, slot) in [
            (&self.video, &shown.video, &mut header.video),
            (&self.audio, &shown.audio, &mut header.audio),
            (&self.keyframes, &shown.keyframes, &mut header.keyframes),
            (&self.timecodes, &shown.timecodes, &mut header.timecodes),
        ] {
            if new != old {
                slot.clone_from(new);
            }
        }
        if self.aspect != shown.aspect {
            header.video_aspect = self.aspect;
        }
        if self.automation != shown.automation {
            header.automation.retain(|path| !script_path_fits_ass(path));
            header.automation.extend(self.automation.iter().cloned());
        }
        if self.export_steps != shown.export_steps {
            header.export_steps.clone_from(&self.export_steps);
        }
        if *header != before {
            header.meta.edited = true;
        }
    }

    pub(crate) fn lost(&self, read_back: &Self) -> Vec<UnsupportedEdit> {
        [
            (VIDEO, self.video == read_back.video),
            (AUDIO, self.audio == read_back.audio),
            (KEYFRAMES, self.keyframes == read_back.keyframes),
            (TIMECODES, self.timecodes == read_back.timecodes),
            (AR_VALUE, self.aspect == read_back.aspect),
            (SCRIPTS, self.automation == read_back.automation),
            (FILTERS, self.export_steps == read_back.export_steps),
        ]
        .into_iter()
        .filter(|(_, kept)| !kept)
        .map(|(key, _)| UnsupportedEdit::ProjectKeyNotKept {
            key: key.to_owned(),
        })
        .collect()
    }
}

/// The text of a record that isn't blank and has no field in the Document: a `;` comment or an unknown line.
pub(crate) fn stray_text(record: &Record<SharedLine>, source: &[u8]) -> Option<String> {
    let Record::Opaque(record) = record else {
        return None;
    };
    let bytes = record
        .inserted
        .as_deref()
        .or_else(|| source.get(record.span.offset..record.span.end()))?
        .trim_ascii();
    (!bytes.is_empty()).then(|| text(bytes))
}

/// Records, sections and keys of `document` that `.hss` has no place for. View state and the layout don't count.
pub(crate) fn unheld_sections(document: &SubtitleDocument) -> Vec<UnsupportedEdit> {
    let source = &document.parts().source;
    let mut out = Vec::new();
    for section in document.parts().sections.iter() {
        let keys = || {
            section.records.iter().filter_map(|record| match record {
                Record::Property(p) => Some(text(&p.key)),
                _ => {
                    let line = stray_text(record, source)?;
                    Some(line.split_once(':')?.0.trim_end().to_owned())
                }
            })
        };
        let filled = section.records.iter().any(|record| {
            !matches!(record, Record::Opaque(_)) || stray_text(record, source).is_some()
        });
        match section.kind {
            SectionKind::ScriptInfo
            | SectionKind::Styles
            | SectionKind::SsaStyles
            | SectionKind::Events => out.extend(
                section
                    .records
                    .iter()
                    .filter_map(|record| stray_text(record, source))
                    .map(|text| UnsupportedEdit::RecordNotKept { text }),
            ),
            SectionKind::Unknown if section.header.eq_ignore_ascii_case(PROJECT_GARBAGE) => {
                out.extend(
                    keys()
                        .filter(|key| {
                            !KEYS.contains(&key.as_str())
                                && !is_view_state_key(key)
                                && !key.eq_ignore_ascii_case(AUDIO_TRACK)
                        })
                        .map(|key| UnsupportedEdit::ProjectKeyNotKept { key }),
                );
            }
            SectionKind::Hikari if keys().all(|key| key.eq_ignore_ascii_case("layout")) => {}
            SectionKind::Fonts | SectionKind::Graphics => {}
            _ if filled => out.push(UnsupportedEdit::SectionNotKept {
                header: text(&section.header),
            }),
            _ => {}
        }
    }
    out
}
