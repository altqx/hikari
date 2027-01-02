use std::collections::BTreeMap;

use hikari_ass::{KaraokeProblem, KaraokeProblemKind, karaoke_line_problems};
use hikari_document::{DocumentId, DocumentSession};
use hikari_i18n::{FluentArgs, I18n};
use hikari_subtitle::Line;
use hikari_tools::line_runs::RunCache;
use hikari_tools::problems::{
    MOST_PROBLEMS_PER_DOCUMENT, Problem, ProblemField, ProblemSeverity, Problems,
    problem_field_text,
};

use super::line_problem;
use crate::qc_notes_panel::ReadKey;

pub const KARAOKE_SOURCE: &str = "karaoke";

#[derive(Default)]
struct KaraokeSeen {
    read_from: Option<ReadKey>,
    runs: RunCache<Vec<Problem>>,
    problems: Vec<Problem>,
}

#[derive(Default)]
pub(super) struct KaraokeProblemsSource {
    seen: BTreeMap<u64, KaraokeSeen>,
}

impl KaraokeProblemsSource {
    pub(super) fn invalidate_cache(&mut self) {
        for entry in self.seen.values_mut() {
            entry.read_from = None;
            entry.runs.clear();
        }
    }

    pub(super) fn sync_with(
        &mut self,
        open: &[(DocumentId, &DocumentSession)],
        problems: &mut Problems,
        i18n: &I18n,
    ) {
        self.seen
            .retain(|id, _| open.iter().any(|(doc_id, _)| doc_id.0 == *id));
        let source_name = i18n.get("audio-karaoke");
        for &(doc_id, session) in open {
            let entry = self.seen.entry(doc_id.0).or_default();
            let key = Some(ReadKey::of(doc_id, session));
            if entry.read_from == key {
                continue;
            }
            entry.read_from = key;
            let computed: Vec<Problem> = entry
                .runs
                .refresh(session.document(), |lines| {
                    lines.flat_map(|line| problems_of(line, i18n)).collect()
                })
                .flatten()
                .take(MOST_PROBLEMS_PER_DOCUMENT)
                .cloned()
                .collect();
            if computed == entry.problems {
                continue;
            }
            entry.problems.clone_from(&computed);
            problems.set(
                "hikari",
                KARAOKE_SOURCE,
                &source_name,
                doc_id.0,
                "default",
                computed,
            );
        }
    }
}

fn problems_of(line: &Line, i18n: &I18n) -> Vec<Problem> {
    let field = if line.translation().is_empty() {
        ProblemField::Text
    } else {
        ProblemField::Translation
    };
    karaoke_line_problems(line, 0)
        .iter()
        .map(|found| {
            let (severity, code) = severity_and_code(found.kind);
            Problem {
                field,
                against: problem_field_text(line, field).to_vec(),
                ..line_problem(line, severity, code, message(found, i18n))
            }
        })
        .collect()
}

const fn severity_and_code(kind: KaraokeProblemKind) -> (ProblemSeverity, &'static str) {
    use ProblemSeverity::{Info, Warning};
    match kind {
        KaraokeProblemKind::Unclosed => (Warning, "karaoke-unclosed"),
        KaraokeProblemKind::NotForAudioEditor => (Warning, "karaoke-not-for-audio-editor"),
        KaraokeProblemKind::EditorOnly => (Warning, "karaoke-editor-only"),
        KaraokeProblemKind::TotalNotDuration => (Warning, "karaoke-total"),
        KaraokeProblemKind::ZeroLength => (Info, "karaoke-zero-length"),
        KaraokeProblemKind::OutsideLine => (Warning, "karaoke-outside-line"),
    }
}

fn message(problem: &KaraokeProblem, i18n: &I18n) -> String {
    let mut args = FluentArgs::new();
    let id = match problem.kind {
        KaraokeProblemKind::Unclosed => "karaoke-a-karaoke-tag-has-no",
        KaraokeProblemKind::NotForAudioEditor => "karaoke-no-karaoke-tag-s-duration",
        KaraokeProblemKind::EditorOnly => "karaoke-the-audio-editor-splits-at",
        KaraokeProblemKind::TotalNotDuration => {
            args.set("arg1", seconds(problem.total_ms));
            args.set("arg2", seconds(problem.duration_ms));
            "karaoke-the-syllables-last-s-the"
        }
        KaraokeProblemKind::ZeroLength => {
            args.set("arg1", syllable_numbers(problem));
            "karaoke-zero-length-syllables"
        }
        KaraokeProblemKind::OutsideLine => {
            args.set("arg1", syllable_numbers(problem));
            "karaoke-syllables-outside-the-line"
        }
    };
    i18n.format(id, &args)
}

fn seconds(ms: i64) -> String {
    let s = ms as f64 / 1000.0;
    if ms % 10 != 0 {
        format!("{s:.3}")
    } else {
        format!("{s:.2}")
    }
}

fn syllable_numbers(problem: &KaraokeProblem) -> String {
    let mut list: Vec<String> = problem.syllables.iter().map(usize::to_string).collect();
    if problem.syllable_count > problem.syllables.len() {
        list.push("\u{2026}".into());
    }
    list.join(", ")
}
