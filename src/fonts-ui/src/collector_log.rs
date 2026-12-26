use std::collections::BTreeMap;
use std::time::Duration;

use hikari_document::{AttachmentFile, AttachmentWarning, attachment_warnings_for_files};
use hikari_fonts::{
    Block, BlockHeader, CollectorAction, CollectorResult, CollectorReview, INCOMPLETE_LABEL,
    MatroskaFont, MatroskaFontTab, MatroskaFontTabStatus, MatroskaFontsSaved, Note, NoteKind,
};
use hikari_i18n::{FluentArgs, I18n};

pub(crate) fn say(text: &I18n, id: &str, args: &[&str]) -> String {
    const NAMES: [&str; 3] = ["arg1", "arg2", "arg3"];
    let mut named = FluentArgs::new();
    for (name, value) in NAMES.iter().zip(args) {
        named.set(*name, *value);
    }
    text.format(id, &named)
}

fn line(text: &I18n, id: &str, args: &[&str]) -> String {
    let mut out = say(text, id, args);
    out.push('\n');
    out
}

pub(crate) fn font_count(text: &I18n, count: usize) -> String {
    let id = if count == 1 {
        "fonts-font-a8db6470"
    } else {
        "fonts-fonts-cfcbff71"
    };
    say(text, id, &[&count.to_string()])
}

fn counted(text: &I18n, count: i32) -> String {
    font_count(text, count.max(0) as usize)
}

fn code_points(codes: &[u32]) -> String {
    let codes: Vec<String> = codes.iter().map(|c| format!("U+{c:04X}")).collect();
    codes.join(", ")
}

pub(crate) fn note_text(text: &I18n, note: &Note) -> String {
    let (family, a, b) = (note.family.as_str(), note.a.as_str(), note.b.as_str());
    match note.kind {
        NoteKind::FoundFile => say(text, "fonts-found-font-file", &[a]),
        NoteKind::RendererFile => say(text, "fonts-the-renderer-also-used-it", &[a, b]),
        NoteKind::Copied => say(text, "fonts-copied-font", &[a]),
        NoteKind::AddedToArchive => say(text, "fonts-added-font-to-the-archive", &[a]),
        NoteKind::Linked => say(text, "fonts-linked-font", &[a]),
        NoteKind::Attached => say(text, "fonts-attached-font", &[a]),
        NoteKind::UnusedStyle => {
            let mut out = say(text, "fonts-font-belongs-to-a-style", &[family]);
            if note.flag {
                out.push('\n');
                out.push_str(&say(text, "fonts-will-not-be-copied", &[]));
            }
            out
        }
        NoteKind::MissingNormal => say(text, "fonts-font-is-missing-normal-style", &[family]),
        NoteKind::MissingBoldItalic => say(text, "fonts-font-is-missing-bold-italics", &[family]),
        NoteKind::MissingBold => say(text, "fonts-font-is-missing-bold", &[family]),
        NoteKind::MissingItalic => say(text, "fonts-font-is-missing-italics", &[family]),
        NoteKind::CannotCheckCharacters => {
            say(text, "fonts-cannot-check-the-characters-in", &[family])
        }
        NoteKind::MissingCharacters => {
            say(text, "fonts-font-does-not-contain-characters", &[family, a])
        }
        NoteKind::FallbackCharacters => say(text, "fonts-characters-were-drawn-by-the", &[a, b]),
        NoteKind::CannotGetContents => say(text, "fonts-cannot-get-the-contents-of", &[family]),
        NoteKind::CannotFindInFolder => say(text, "fonts-cannot-find-font-in-fonts", &[family]),
        NoteKind::CannotCopy => say(text, "fonts-cannot-copy-font", &[a]),
        NoteKind::CannotZip => say(text, "fonts-cannot-zip-font", &[a]),
        NoteKind::CannotAttach => say(text, "fonts-cannot-attach-font", &[a]),
        NoteKind::CannotLink if cfg!(windows) => say(text, "fonts-couldn-t-link-font-turn", &[a]),
        NoteKind::CannotLink => say(text, "fonts-couldn-t-link-font", &[a]),
    }
}

/// What a row's tooltip says about its family.
pub(crate) fn family_notes(text: &I18n, block: &Block) -> String {
    let mut lines = Vec::new();
    if !block.styles.is_empty() {
        let styles: Vec<&str> = block.styles.keys().map(String::as_str).collect();
        lines.push(say(text, "fonts-styles", &[&styles.join(", ")]));
    }
    lines.extend(
        block
            .infos
            .iter()
            .chain(&block.warnings)
            .filter(|n| !matches!(n.kind, NoteKind::FoundFile | NoteKind::UnusedStyle))
            .map(|n| note_text(text, n)),
    );
    lines.join("\n")
}

fn family(text: &I18n, block: &Block) -> String {
    let header = match block.header {
        BlockHeader::Found => "fonts-found-font-56a2f6c0",
        BlockHeader::FoundDot => "fonts-found-font-25fbafcf",
        BlockHeader::NotFound => "fonts-font-not-found",
    };
    let mut out = line(text, header, &[&block.family]);
    let notes = |notes: &[Note], out: &mut String| {
        for note in notes {
            out.push_str(&note_text(text, note));
            out.push('\n');
        }
    };
    notes(&block.infos, &mut out);
    if !block.styles.is_empty() {
        out.push_str(&say(text, "fonts-in-styles", &[]));
        let tabs_label = say(text, "fonts-tabs", &[]);
        for (style, tabs) in &block.styles {
            let tabs: Vec<String> = tabs.iter().map(|t| (t + 1).to_string()).collect();
            out.push_str(&format!(" - {style}{tabs_label}{}\n", tabs.join(", ")));
        }
    }
    if !block.lines.is_empty() {
        let lines: Vec<String> = block.lines.keys().map(|l| (l + 1).to_string()).collect();
        out.push_str(&say(text, "fonts-in-lines", &[]));
        out.push_str(&lines.join(", "));
        out.push('\n');
    }
    notes(&block.warnings, &mut out);
    out.push('\n');
    out
}

pub(crate) fn families(
    text: &I18n,
    found: &BTreeMap<String, Block>,
    not_found: &BTreeMap<String, Block>,
) -> String {
    found
        .values()
        .chain(not_found.values())
        .map(|block| family(text, block))
        .collect()
}

pub(crate) fn retrieved(text: &I18n, review: &CollectorReview) -> String {
    if review.retrieved_fonts == 0 {
        return String::new();
    }
    let took = clock(Duration::from_millis(review.retrieve_ms.max(0) as u64));
    let count = review.retrieved_fonts.to_string();
    line(text, "fonts-retrieved-sizes-and-names-of", &[&count, &took]) + "\n"
}

/// What the subtitle renderer found when it drew the subtitles with these fonts.
///
/// `shown_by` is the renderer of the video, when that is another one.
pub(crate) fn renderer_check(
    text: &I18n,
    review: &CollectorReview,
    shown_by: Option<&str>,
) -> String {
    let mut out = String::new();
    if !review.provider.is_empty() {
        let provider = [review.provider.as_str()];
        out.push_str(&line(
            text,
            "fonts-checked-by-the-subtitle-renderer",
            &provider,
        ));
    }
    if let Some(shown_by) = shown_by {
        out.push_str(&line(
            text,
            "fonts-the-video-shows-the-subtitles",
            &[shown_by],
        ));
    }
    for tab in &review.unrendered {
        let tab = (tab + 1).to_string();
        out.push_str(&line(text, "fonts-tab-the-renderer-could-not", &[&tab]));
    }
    for (id, list) in [
        (
            "fonts-families-the-renderer-did-not",
            review.missing_families.join(", "),
        ),
        (
            "fonts-families-answered-by-a-font",
            review.substituted_families.join(", "),
        ),
        (
            "fonts-characters-no-font-has",
            code_points(&review.missing_glyphs),
        ),
        (
            "fonts-characters-drawn-by-a-fallback",
            code_points(&review.fallback_glyphs),
        ),
    ] {
        if !list.is_empty() {
            out.push_str(&line(text, id, &[&list]));
        }
    }
    for tab in review.reimports.iter().filter(|r| !r.identical) {
        out.push_str(&line(
            text,
            "fonts-tab-with-the-collected-fonts",
            &[
                &(tab.tab + 1).to_string(),
                &tab.differing_frames.len().to_string(),
                &tab.frames.to_string(),
            ],
        ));
    }
    if !review.name_clashes.is_empty() {
        let names = review.name_clashes.join(", ");
        out.push_str(&line(
            text,
            "fonts-different-fonts-with-the-same",
            &[&names],
        ));
    }
    let reproduced = !review.reimports.is_empty()
        && review.unrendered.is_empty()
        && review.reimports.iter().all(|r| r.identical);
    if reproduced {
        out.push_str(&line(text, "fonts-with-the-collected-fonts-alone", &[]));
    }
    out
}

/// What a run did, counted from its result.
pub(crate) fn outcome(
    text: &I18n,
    review: &CollectorReview,
    result: &CollectorResult,
    subtitles: &str,
) -> String {
    if result.path_not_available {
        let mut out = String::new();
        if result.cannot_create_folder {
            out.push_str(&line(text, "fonts-cannot-create-folder", &[]));
        }
        out.push_str(&line(text, "fonts-path-is-not-available", &[]));
        return out;
    }
    let linking = review.action == CollectorAction::LinkToFolder;
    let attaching = review.action == CollectorAction::Attach;
    let (done, count) = if linking {
        let id = if result.complete {
            "fonts-completed-successfully-linked"
        } else {
            "fonts-finished-linked"
        };
        (id, vec![counted(text, result.linked_count)])
    } else {
        let verb = match review.action {
            CollectorAction::Check => "fonts-found",
            CollectorAction::Attach => "fonts-attached",
            _ => "fonts-copied",
        };
        let id = if result.complete {
            "fonts-completed-successfully"
        } else {
            "fonts-finished"
        };
        let count = counted(text, result.found_count);
        (id, vec![say(text, verb, &[]), count])
    };
    let count: Vec<&str> = count.iter().map(String::as_str).collect();
    let mut out = line(text, done, &count);
    let mut also = |id: &str, args: &[&str]| out.push_str(&line(text, id, args));

    let copied_instead = result.found_count - result.linked_count;
    if linking && copied_instead > 0 {
        let count = counted(text, copied_instead);
        also("fonts-copied-that-have-no-file", &[&count]);
    }
    if !result.complete {
        if result.not_found_count > 0 {
            let count = counted(text, result.not_found_count);
            also("fonts-not-found", &[&count]);
        }
        if result.not_copied_count > 0 {
            let id = match review.action {
                CollectorAction::LinkToFolder => "fonts-cannot-link",
                CollectorAction::Attach => "fonts-cannot-attach",
                _ => "fonts-cannot-copy",
            };
            let count = counted(text, result.not_copied_count);
            also(id, &[&count]);
        }
        if attaching && !result.written && result.not_copied_count > 0 {
            also("fonts-nothing-was-attached-cannot-take", &[subtitles]);
        }
        if !result.all_glyphs {
            also("fonts-some-fonts-do-not-contain", &[]);
        }
        if !review.renderer_complete() {
            also("fonts-the-renderer-cannot-reproduce-the", &[]);
        } else if !review.name_clashes.is_empty() {
            also("fonts-the-output-does-not-hold", &[]);
        }
        if result.cancelled {
            also("fonts-writing-was-cancelled", &[]);
        }
        if result.labelled {
            also(
                "fonts-the-output-is-labelled-incomplete",
                &[INCOMPLETE_LABEL],
            );
        }
    }
    if attaching && result.written {
        also("fonts-undo-removes-them-from-in", &[subtitles]);
    }
    out
}

pub(crate) fn left_out(status: MatroskaFontTabStatus) -> Option<&'static str> {
    match status {
        MatroskaFontTabStatus::NotMkv => Some("fonts-this-video-is-not-an"),
        MatroskaFontTabStatus::CannotOpen => Some("fonts-cannot-open-mkv-file"),
        MatroskaFontTabStatus::NoFonts => Some("fonts-loaded-mkv-file-does-not"),
        MatroskaFontTabStatus::Fonts => None,
    }
}

pub(crate) fn videos_left_out(text: &I18n, tabs: &[MatroskaFontTab]) -> String {
    let mut out = String::new();
    for tab in tabs {
        if let Some(id) = left_out(tab.status) {
            out.push_str(&line(text, "fonts-video", &[&tab.video_path]));
            out.push_str(&line(text, id, &[]));
        }
    }
    out
}

pub(crate) fn matroska_outcome(
    text: &I18n,
    fonts: &[MatroskaFont],
    saved: &MatroskaFontsSaved,
) -> String {
    if saved.output_failed {
        let id = if saved.cannot_create_folder {
            "fonts-cannot-create-folder"
        } else {
            "fonts-path-is-not-available"
        };
        return line(text, id, &[]);
    }
    if saved.cancelled {
        return line(text, "fonts-writing-was-cancelled", &[]);
    }
    let copied = saved.saved.iter().filter(|ok| **ok).count();
    let failed = fonts.len().saturating_sub(copied);
    if failed > 0 {
        let counts = [copied.to_string(), failed.to_string()];
        return line(
            text,
            "fonts-completed-copied-fonts-failed-to",
            &[&counts[0], &counts[1]],
        );
    }
    let copied = copied.to_string();
    line(
        text,
        "fonts-completed-successfully-and-copied-fonts",
        &[&copied],
    )
}

pub(crate) fn kept(text: &I18n, action: CollectorAction, names: &[String]) -> String {
    let id = if action == CollectorAction::Attach {
        "fonts-is-already-attached-and-was"
    } else {
        "fonts-already-exists-in-the-folder"
    };
    names.iter().map(|name| line(text, id, &[name])).collect()
}

pub(crate) fn finished_in(text: &I18n, elapsed: Duration) -> String {
    format!("\n{}", say(text, "fonts-finished-in", &[&clock(elapsed)]))
}

fn clock(elapsed: Duration) -> String {
    let seconds = elapsed.as_secs();
    format!(
        "{:02}:{:02}:{:02},{:03}",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60,
        elapsed.subsec_millis()
    )
}

/// Large files and fonts whose licence restricts embedding, asked about before attaching.
pub(crate) fn attach_warnings(
    text: &I18n,
    attached_bytes: u64,
    files: &[AttachmentFile],
) -> Vec<String> {
    let megabytes = |bytes: u64| format!("{:.1}", bytes as f64 / (1024.0 * 1024.0));
    attachment_warnings_for_files(true, attached_bytes, files)
        .into_iter()
        .map(|warning| match warning {
            AttachmentWarning::LargeFile { name, bytes } => say(
                text,
                "attachments-is-mb-over-10-mb",
                &[&name, &megabytes(bytes)],
            ),
            AttachmentWarning::RestrictedLicence { name } => say(
                text,
                "attachments-the-licence-of-restricts-embedding",
                &[&name],
            ),
            AttachmentWarning::LargeTotal { bytes } => say(
                text,
                "attachments-the-attachments-would-total-mb",
                &[&megabytes(bytes)],
            ),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_with_failures_never_reads_as_done() {
        let text = I18n::bundled();
        let review = CollectorReview {
            action: CollectorAction::CopyToFolder,
            all_glyphs: true,
            ..CollectorReview::default()
        };
        let mut result = CollectorResult {
            found_count: 2,
            not_copied_count: 1,
            all_glyphs: true,
            written: true,
            labelled: true,
            ..CollectorResult::default()
        };
        assert_eq!(
            outcome(&text, &review, &result, ""),
            "Finished, copied 2 fonts.\nCouldn’t copy 1 font.\n\
             The output is labelled incomplete (“INCOMPLETE.txt”).\n"
        );
        result.path_not_available = true;
        assert_eq!(
            outcome(&text, &review, &result, ""),
            "Path is not available\n"
        );

        let fonts = [b"a", b"b"].map(|data| MatroskaFont {
            track: 1,
            name: "a.ttf".to_owned(),
            data: std::sync::Arc::from(data.as_slice()),
        });
        let saved = MatroskaFontsSaved {
            saved: vec![true, false],
            ..MatroskaFontsSaved::default()
        };
        assert_eq!(
            matroska_outcome(&text, &fonts, &saved),
            "Completed, copied 1 fonts.\nFailed to copy 1 fonts.\n"
        );
    }
}
