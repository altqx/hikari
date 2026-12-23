use std::fs;
use std::io::Read;
use std::path::Path;
use std::sync::atomic::AtomicBool;

use crate::mux::chapters::{ChapterAtom, ChapterDisplay, ChapterSet, parse_chapters_xml};
use crate::mux::error::unreadable;
use crate::mux::{
    ChapterSourceChoice, MkvToolNixTools, MuxAttachmentPlan, MuxError, MuxMismatch, MuxPlan,
    MuxSource, MuxTrackPlan, SourceAttachment, SourceTrack, TrackFlag, TrackFlags, TrackMismatch,
    read_chapters, read_input_hashes, read_source,
};

/// Reads `muxed` back and says how it differs from the plan (Q944).
pub(super) fn check_against_plan(
    tools: &MkvToolNixTools,
    plan: &MuxPlan,
    muxed: &Path,
    cancel: Option<&AtomicBool>,
) -> Result<Vec<MuxMismatch>, MuxError> {
    let has_every_chapter = !plan.is_cut();
    let read_back = || -> Result<Vec<MuxMismatch>, MuxError> {
        let actual = read_source(tools, muxed, cancel)?;
        let expected_chapters = match has_every_chapter {
            true => expected_chapters(tools, plan, cancel)?,
            false => None,
        };
        let actual_chapters = expected_chapters
            .is_some()
            .then(|| read_chapters(tools, muxed, cancel))
            .transpose()?;
        let mut mismatches = verify_muxed_output(
            plan,
            &actual,
            expected_chapters.as_ref(),
            actual_chapters.as_ref(),
        );
        if let Some(hash) = &plan.input_hash
            && !read_input_hashes(tools, muxed, cancel)?.contains(hash)
        {
            mismatches.push(MuxMismatch::InputHash);
        }
        Ok(mismatches)
    };
    match read_back() {
        Err(e) if e != MuxError::Cancelled => Ok(vec![MuxMismatch::CouldNotCheck(e)]),
        result => result,
    }
}

/// The chapters the muxed file must have, or `None` when the plan alone can't tell.
fn expected_chapters(
    tools: &MkvToolNixTools,
    plan: &MuxPlan,
    cancel: Option<&AtomicBool>,
) -> Result<Option<ChapterSet>, MuxError> {
    let set_by_hand = plan
        .additional_options
        .iter()
        .chain(plan.tracks.iter().flat_map(|t| &t.additional_options))
        .any(|o| o.contains("chapter"));
    if set_by_hand {
        return Ok(None);
    }
    match (plan.chapters_choice, &plan.chapters_file) {
        (ChapterSourceChoice::None, _) | (ChapterSourceChoice::Hss, None) => {
            Ok(Some(ChapterSet::default()))
        }
        (ChapterSourceChoice::Hss, Some(file)) => {
            let written = fs::read(file).map_err(unreadable(file))?;
            let is_xml = String::from_utf8_lossy(&written)
                .trim_start_matches('\u{FEFF}')
                .trim_start()
                .starts_with('<');
            is_xml.then(|| parse_chapters_xml(&written)).transpose()
        }
        (ChapterSourceChoice::Video, _) if !plan.appended.is_empty() => Ok(None),
        (ChapterSourceChoice::Video, _) => match plan.video_file() {
            Some(video) if is_matroska(video) => read_chapters(tools, video, cancel).map(Some),
            _ => Ok(None),
        },
    }
}

fn is_matroska(file: &Path) -> bool {
    const EBML_MAGIC: [u8; 4] = [0x1A, 0x45, 0xDF, 0xA3];
    let mut start = [0; 4];
    fs::File::open(file)
        .and_then(|mut f| f.read_exact(&mut start))
        .is_ok_and(|()| start == EBML_MAGIC)
}

/// Compares what `mkvmerge -J` and `mkvextract` read back with the plan (Q944).
pub fn verify_muxed_output(
    plan: &MuxPlan,
    actual: &MuxSource,
    expected_chapters: Option<&ChapterSet>,
    actual_chapters: Option<&ChapterSet>,
) -> Vec<MuxMismatch> {
    let mut mismatches = Vec::new();

    if let Some(expected) = &plan.title
        && !expected.is_empty()
        && !plan.additional_options.iter().any(|o| o == "--title")
        && actual.title.as_ref() != Some(expected)
    {
        mismatches.push(MuxMismatch::Title {
            expected: expected.clone(),
            found: actual.title.clone().unwrap_or_default(),
        });
    }

    let kept: Vec<_> = plan.tracks.iter().filter(|t| t.keep).collect();
    if kept.len() != actual.tracks.len() {
        mismatches.push(MuxMismatch::TrackCount {
            expected: kept.len(),
            found: actual.tracks.len(),
        });
    }
    for (index, (planned, got)) in kept.iter().zip(&actual.tracks).enumerate() {
        mismatches.extend(track_mismatches(planned, got).into_iter().map(|what| {
            MuxMismatch::Track {
                number: index + 1,
                what,
            }
        }));
    }
    mismatches.extend(attachment_mismatches(plan, actual));

    if let (Some(expected), Some(found)) = (expected_chapters, actual_chapters) {
        let (expected, found) = (chapter_outline(expected), chapter_outline(found));
        if expected.len() == found.len() {
            for (index, (expected, found)) in expected.iter().zip(&found).enumerate() {
                if expected != found {
                    mismatches.push(MuxMismatch::Edition { number: index + 1 });
                }
            }
        } else {
            mismatches.push(MuxMismatch::EditionCount {
                expected: expected.len(),
                found: found.len(),
            });
        }
    }

    mismatches
}

fn track_mismatches(planned: &MuxTrackPlan, got: &SourceTrack) -> Vec<TrackMismatch> {
    let mut mismatches = Vec::new();
    if planned.track_type != got.track_type {
        mismatches.push(TrackMismatch::Type {
            expected: planned.track_type,
            found: got.track_type,
        });
    } else if !codec_fits(&planned.codec, &got.codec) {
        mismatches.push(TrackMismatch::Codec {
            expected: planned.codec.clone(),
            found: got.codec.clone(),
        });
    }
    let found_name = got.name.as_deref().unwrap_or_default();
    if let Some(expected) = &planned.name
        && expected != found_name
    {
        mismatches.push(TrackMismatch::Name {
            expected: expected.clone(),
            found: found_name.to_owned(),
        });
    }
    if let Some(expected) = &planned.language
        && !expected.is_empty()
        && !language_fits(expected, got)
    {
        mismatches.push(TrackMismatch::Language {
            expected: expected.clone(),
            found: got.effective_language().to_owned(),
        });
    }
    for (flag, wanted, found) in flag_pairs(&planned.flags, &got.flags) {
        if let Some(expected) = wanted
            && expected != found
        {
            mismatches.push(TrackMismatch::Flag {
                flag,
                expected,
                found,
            });
        }
    }
    mismatches
}

fn attachment_mismatches(plan: &MuxPlan, actual: &MuxSource) -> Vec<MuxMismatch> {
    let found = &actual.attachments;
    let added = plan.attachments.iter().filter(|a| a.keep);
    let (kept, left_out): (Vec<_>, Vec<_>) = plan.source_attachments.iter().partition(|a| a.keep);
    let is_in_file = |name: &str, size: u64| {
        found
            .iter()
            .any(|got| got.file_name == name && got.size == size)
    };
    let has_name = |name: &str| found.iter().any(|got| got.file_name == name);

    let mut mismatches = Vec::new();
    for (name, fits) in added
        .clone()
        .map(|a| {
            let fits = found
                .iter()
                .any(|got| attachment_fits(a, plan.legacy_font_types, got));
            (&a.name, fits)
        })
        .chain(kept.iter().map(|a| (&a.name, is_in_file(&a.name, a.size))))
    {
        let name = name.clone();
        if !has_name(&name) {
            mismatches.push(MuxMismatch::AttachmentMissing { name });
        } else if !fits {
            mismatches.push(MuxMismatch::AttachmentDiffers { name });
        }
    }
    for attachment in left_out {
        let wanted_elsewhere = kept.iter().any(|a| a.name == attachment.name)
            || added.clone().any(|a| a.name == attachment.name);
        if !wanted_elsewhere && is_in_file(&attachment.name, attachment.size) {
            mismatches.push(MuxMismatch::AttachmentNotLeftOut {
                name: attachment.name.clone(),
            });
        }
    }
    mismatches
}

/// mkvmerge writes the canonical tag, so `zh-yue` becomes `yue`, and `fra` becomes `fr` with the
/// legacy code `fre`.
fn language_fits(expected: &str, got: &SourceTrack) -> bool {
    let expected = expected.to_ascii_lowercase();
    let found = got.effective_language().to_ascii_lowercase();
    let primary = expected.split('-').next().unwrap_or_default();
    let legacy = BIBLIOGRAPHIC_CODES
        .iter()
        .find(|(terminology, _)| *terminology == primary)
        .map_or(primary, |(_, bibliographic)| bibliographic);
    found == expected
        || expected.ends_with(&format!("-{found}"))
        || got.language_legacy.as_deref() == Some(legacy)
}

/// ISO 639-2 languages with two codes. Matroska's legacy language element has the second one.
const BIBLIOGRAPHIC_CODES: [(&str, &str); 20] = [
    ("bod", "tib"),
    ("ces", "cze"),
    ("cym", "wel"),
    ("deu", "ger"),
    ("ell", "gre"),
    ("eus", "baq"),
    ("fas", "per"),
    ("fra", "fre"),
    ("hye", "arm"),
    ("isl", "ice"),
    ("kat", "geo"),
    ("mkd", "mac"),
    ("mri", "mao"),
    ("msa", "may"),
    ("mya", "bur"),
    ("nld", "dut"),
    ("ron", "rum"),
    ("slk", "slo"),
    ("sqi", "alb"),
    ("zho", "chi"),
];

/// Flags absent from the file have Matroska's default: on for default and enabled, else off.
pub(super) fn flag_pairs(
    wanted: &TrackFlags,
    found: &TrackFlags,
) -> [(TrackFlag, Option<bool>, bool); 8] {
    let off = |flag: Option<bool>| flag.unwrap_or(false);
    let on = |flag: Option<bool>| flag.unwrap_or(true);
    [
        (TrackFlag::Default, wanted.default, on(found.default)),
        (TrackFlag::Enabled, wanted.enabled, on(found.enabled)),
        (TrackFlag::Forced, wanted.forced, off(found.forced)),
        (
            TrackFlag::HearingImpaired,
            wanted.hearing_impaired,
            off(found.hearing_impaired),
        ),
        (
            TrackFlag::VisualImpaired,
            wanted.visual_impaired,
            off(found.visual_impaired),
        ),
        (
            TrackFlag::TextDescriptions,
            wanted.text_descriptions,
            off(found.text_descriptions),
        ),
        (TrackFlag::Original, wanted.original, off(found.original)),
        (
            TrackFlag::Commentary,
            wanted.commentary,
            off(found.commentary),
        ),
    ]
}

fn attachment_fits(planned: &MuxAttachmentPlan, legacy: bool, got: &SourceAttachment) -> bool {
    let wanted = planned.written_mime_type(legacy);
    let same_type =
        got.content_type == wanted || (is_font_type(wanted) && is_font_type(&got.content_type));
    got.file_name == planned.name
        && same_type
        && fs::metadata(&planned.path).is_ok_and(|file| file.len() == got.size)
}

/// Since version 99, `mkvmerge -J` names the current font type even where the file has a legacy one.
fn is_font_type(mime_type: &str) -> bool {
    ["font", "truetype", "opentype"]
        .iter()
        .any(|part| mime_type.contains(part))
}

/// DTS and TrueHD can be cut down to their core, so `DTS-HD Master Audio` may become `DTS`.
fn codec_fits(expected: &str, found: &str) -> bool {
    expected.is_empty() || expected.starts_with(found) || found.starts_with(expected)
}

type EditionOutline<'a> = (Vec<&'a str>, Vec<(u64, usize, Vec<&'a str>)>);

fn chapter_outline(chapters: &ChapterSet) -> Vec<EditionOutline<'_>> {
    fn titles(displays: &[ChapterDisplay]) -> Vec<&str> {
        displays.iter().map(|d| d.title.as_str()).collect()
    }
    fn visit<'a>(
        atoms: &'a [ChapterAtom],
        depth: usize,
        outline: &mut Vec<(u64, usize, Vec<&'a str>)>,
    ) {
        for atom in atoms {
            outline.push((atom.start_ns, depth, titles(&atom.displays)));
            visit(&atom.children, depth + 1, outline);
        }
    }
    chapters
        .editions
        .iter()
        .filter(|edition| !edition.atoms.is_empty())
        .map(|edition| {
            let mut outline = Vec::new();
            visit(&edition.atoms, 0, &mut outline);
            outline.sort();
            (titles(&edition.displays), outline)
        })
        .collect()
}
