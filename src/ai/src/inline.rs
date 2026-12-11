use hikari_subtitle::Line;
use std::fmt::Write as _;

const MARKER_OPEN: &str = "⟦";
const MARKER_CLOSE: &str = "⟧";

pub const DEFAULT_MAX_CPS: i32 = 15;
pub const MAX_SYNONYMS: usize = 8;
pub const MAX_SYNONYM_BYTES: usize = 64;

const SYSTEM_PROMPT: &str = "You edit one subtitle Line for HikariSub, a subtitle editor. Answer with only the new text, nothing else: no quotes, no labels, no notes, no explanation.\n\
- Markers such as ⟦1⟧ stand for formatting tags. Keep every marker exactly once, in the same order, next to the words it belongs with.\n\
- \\N is a line break. Keep it, move it or drop it, as reads best.\n\
- The Lines before and after are context only. Never answer with them.\n\
- If the task asks for no change, answer with the text unchanged.";

const SYNONYMS_SYSTEM_PROMPT: &str = "You suggest replacements for one word of a subtitle Line for HikariSub, a subtitle editor. Answer with up to 8 replacements, best first, one per line, and nothing else: no numbers, no notes, no explanation.\n\
- Each replacement must fit the sentence as it stands: the same part of speech, tense, number, case and register, in the Line's language. A short phrase is fine when no single word fits.\n\
- The Lines before and after are context only.\n\
- If nothing fits, answer with nothing.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Action {
    Rewrite,
    Shorten,
    Spelling,
    Translate,
    Custom,
}

pub fn action_id(action: Action) -> &'static str {
    match action {
        Action::Rewrite => "rewrite",
        Action::Shorten => "shorten",
        Action::Spelling => "spelling",
        Action::Translate => "translate",
        Action::Custom => "custom",
    }
}

pub fn action_from_id(id: &str) -> Option<Action> {
    match id {
        "rewrite" => Some(Action::Rewrite),
        "shorten" => Some(Action::Shorten),
        "spelling" => Some(Action::Spelling),
        "translate" => Some(Action::Translate),
        "custom" => Some(Action::Custom),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Skip {
    None,
    Comment,
    Empty,
    OnlyTags,
    Drawing,
    Karaoke,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Masked {
    pub text: String,
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ask {
    pub action: Action,
    pub instruction: String,
    pub language: String,
    pub max_cps: i32,
}

impl Default for Ask {
    fn default() -> Self {
        Self {
            action: Action::Rewrite,
            instruction: String::new(),
            language: String::new(),
            max_cps: DEFAULT_MAX_CPS,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Neighbours {
    pub before: Vec<String>,
    pub after: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prepared {
    pub system: String,
    pub user: String,
    pub prefix: String,
    pub suffix: String,
    pub tags: Vec<String>,
    pub sent: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Outcome {
    Changed,
    Same,
    DroppedTag,
    Empty,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    pub outcome: Outcome,
    pub text: String,
}

fn blocks(text: &str) -> Vec<(usize, usize)> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'{' {
            i += 1;
            continue;
        }
        let end = bytes[i..]
            .iter()
            .position(|&b| b == b'}')
            .map_or(bytes.len(), |off| i + off + 1);
        out.push((i, end));
        i = end;
    }
    out
}

fn has_tag(block: &str, name: &str, number_must_be_nonzero: bool) -> bool {
    let mut offset = 0;
    while let Some(pos) = block[offset..].find('\\') {
        let rest = &block[offset + pos + 1..];
        offset += pos + 1;
        let Some(after) = rest.strip_prefix(name) else {
            continue;
        };
        let bytes = after.as_bytes();
        if bytes.is_empty() || !bytes[0].is_ascii_digit() {
            continue;
        }
        if !number_must_be_nonzero {
            return true;
        }
        let digit_end = bytes
            .iter()
            .position(|b| !b.is_ascii_digit())
            .unwrap_or(bytes.len());
        if bytes[..digit_end].iter().any(|&b| b != b'0') {
            return true;
        }
    }
    false
}

fn is_karaoke(block: &str) -> bool {
    has_tag(block, "kf", false)
        || has_tag(block, "ko", false)
        || has_tag(block, "k", false)
        || has_tag(block, "K", false)
}

fn format_clock(ms: i64) -> String {
    let cs = ms.max(0) / 10;
    format!(
        "{}:{:02}:{:02}.{:02}",
        cs / 360_000,
        cs / 6_000 % 60,
        cs / 100 % 60,
        cs % 100
    )
}

fn format_seconds(ms: i64) -> String {
    format!("{:.2}", (ms.max(0) as f64) / 1000.0)
}

fn trimmed(s: &str) -> &str {
    s.trim_matches([' ', '\t', '\r', '\n'])
}

fn unwrapped<'a>(text: &'a str, open: &str, close: &str) -> &'a str {
    if text.len() >= open.len() + close.len()
        && let Some(inner) = text.strip_prefix(open).and_then(|s| s.strip_suffix(close))
    {
        return trimmed(inner);
    }
    text
}

fn fenceless(text: &str) -> &str {
    if !text.starts_with("```") {
        return text;
    }
    let Some(first_break) = text.find('\n') else {
        return text;
    };
    let Some(last_fence) = text.rfind("```") else {
        return text;
    };
    if last_fence <= first_break {
        return text;
    }
    trimmed(&text[first_break + 1..last_fence])
}

fn with_breaks(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\r' {
            i += 1;
            continue;
        }
        if bytes[i] == b'\n' {
            while out.ends_with(' ') {
                out.pop();
            }
            out.push_str("\\N");
            while i + 1 < bytes.len() && bytes[i + 1] == b' ' {
                i += 1;
            }
            i += 1;
            continue;
        }
        let ch = text[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn context(line: &Line, neighbours: &Neighbours) -> String {
    let mut out = String::new();
    let style = String::from_utf8_lossy(&line.style);
    if !style.is_empty() {
        let _ = writeln!(out, "Style: {style}");
    }
    let actor = String::from_utf8_lossy(&line.actor);
    if !actor.is_empty() {
        let _ = writeln!(out, "Speaker: {actor}");
    }
    let start_ms = line.start.value.microseconds() / 1000;
    let end_ms = line.end.value.microseconds() / 1000;
    let _ = writeln!(
        out,
        "Time: {} to {} ({} s)",
        format_clock(start_ms),
        format_clock(end_ms),
        format_seconds(end_ms - start_ms)
    );
    if !neighbours.before.is_empty() {
        out.push_str("\nLines before:\n");
        for n in &neighbours.before {
            out.push_str(n);
            out.push('\n');
        }
    }
    if !neighbours.after.is_empty() {
        out.push_str("\nLines after:\n");
        for n in &neighbours.after {
            out.push_str(n);
            out.push('\n');
        }
    }
    out
}

fn task_text(ask: &Ask, line: &Line, part: bool) -> String {
    let what = if part {
        "the part inside <edit>"
    } else {
        "the Line"
    };
    match ask.action {
        Action::Rewrite | Action::Custom => format!("Rewrite {what}: {}", ask.instruction),
        Action::Shorten => {
            let ms = (line.end.value.microseconds() - line.start.value.microseconds()) / 1000;
            let chars = if ms > 0 {
                ms * i64::from(ask.max_cps) / 1000
            } else {
                0
            };
            format!(
                "Shorten {what} so the whole Line reads at {} characters per second or less: it is on screen for {} s, so aim for at most {} characters. Keep the meaning and the speaker's voice.",
                ask.max_cps,
                format_seconds(ms),
                chars
            )
        }
        Action::Spelling => format!(
            "Fix the spelling, grammar and punctuation mistakes in {what}. Change nothing else. If there are none, answer with it unchanged."
        ),
        Action::Translate => {
            format!(
                "Translate {what} into {}. Keep names as they are.",
                ask.language
            )
        }
    }
}

fn without_list_mark(mut line: &str) -> &str {
    let digits = line.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digits > 0
        && let Some(next) = line.as_bytes().get(digits)
        && (*next == b'.' || *next == b')')
    {
        line = &line[digits + 1..];
    } else if let Some(rest) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
        line = rest;
    } else if let Some(rest) = line.strip_prefix('•') {
        line = rest;
    }
    line = trimmed(line);
    line = unwrapped(line, "\"", "\"");
    line = unwrapped(line, "“", "”");
    trimmed(line)
}

pub fn skip_of(line: &Line) -> Skip {
    if line.comment {
        return Skip::Comment;
    }
    let text = String::from_utf8_lossy(&line.text);
    let found = blocks(&text);
    for &(start, end) in &found {
        let block = &text[start..end];
        if has_tag(block, "p", true) {
            return Skip::Drawing;
        }
        if is_karaoke(block) {
            return Skip::Karaoke;
        }
    }
    let rest = stripped(&text);
    if !rest.bytes().any(|b| b != b' ' && b != b'\t') {
        return if found.is_empty() {
            Skip::Empty
        } else {
            Skip::OnlyTags
        };
    }
    Skip::None
}

pub fn mask(text: &str) -> Masked {
    let mut out = String::with_capacity(text.len());
    let mut tags = Vec::new();
    let mut at = 0;
    for (start, end) in blocks(text) {
        out.push_str(&text[at..start]);
        tags.push(text[start..end].to_owned());
        let _ = write!(out, "{MARKER_OPEN}{}{MARKER_CLOSE}", tags.len());
        at = end;
    }
    out.push_str(&text[at..]);
    Masked { text: out, tags }
}

pub fn unmask(answer: &str, tags: &[String]) -> Option<String> {
    let mut out = String::with_capacity(answer.len());
    let mut at = 0;
    let mut next = 1usize;
    while let Some(rel_open) = answer[at..].find(MARKER_OPEN) {
        let open = at + rel_open;
        let num_start = open + MARKER_OPEN.len();
        let rel_close = answer[num_start..].find(MARKER_CLOSE)?;
        let close = num_start + rel_close;
        let parsed: usize = answer[num_start..close].parse().ok()?;
        if parsed != next || next > tags.len() {
            return None;
        }
        out.push_str(&answer[at..open]);
        out.push_str(&tags[next - 1]);
        next += 1;
        at = close + MARKER_CLOSE.len();
    }
    if next != tags.len() + 1 {
        return None;
    }
    out.push_str(&answer[at..]);
    Some(out)
}

pub fn stripped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for (start, end) in blocks(text) {
        out.push_str(&text[at..start]);
        at = end;
    }
    out.push_str(&text[at..]);
    out
}

pub fn prepare(
    ask: &Ask,
    line: &Line,
    neighbours: &Neighbours,
    span: Option<(usize, usize)>,
) -> Prepared {
    let text = String::from_utf8_lossy(&line.text);
    let (first, last) = match span {
        Some((a, b))
            if a < b && b <= text.len() && text.is_char_boundary(a) && text.is_char_boundary(b) =>
        {
            (a, b)
        }
        _ => (0, text.len()),
    };
    let part = first > 0 || last < text.len();
    let prefix = text[..first].to_owned();
    let sent = text[first..last].to_owned();
    let suffix = text[last..].to_owned();
    let masked = mask(&sent);

    let mut user = format!(
        "Task: {}\n\n{}\nThe Line:\n<line>",
        task_text(ask, line, part),
        context(line, neighbours)
    );
    if part {
        user.push_str(&stripped(&prefix));
        user.push_str("<edit>");
        user.push_str(&masked.text);
        user.push_str("</edit>");
        user.push_str(&stripped(&suffix));
    } else {
        user.push_str(&masked.text);
    }
    user.push_str("</line>\n");
    if part {
        user.push_str("\nAnswer with only the new text of the part inside <edit>.");
    }

    Prepared {
        system: SYSTEM_PROMPT.to_owned(),
        user,
        prefix,
        suffix,
        tags: masked.tags,
        sent,
    }
}

pub fn prepare_synonyms(line: &Line, neighbours: &Neighbours, word: (usize, usize)) -> Prepared {
    let text = String::from_utf8_lossy(&line.text);
    let prefix = text[..word.0].to_owned();
    let sent = text[word.0..word.1].to_owned();
    let suffix = text[word.1..].to_owned();
    let user = format!(
        "Task: suggest replacements for the word inside <word>.\n\n{}\nThe Line:\n<line>{}<word>{}</word>{}</line>\n",
        context(line, neighbours),
        stripped(&prefix),
        sent,
        stripped(&suffix)
    );
    Prepared {
        system: SYNONYMS_SYSTEM_PROMPT.to_owned(),
        user,
        prefix,
        suffix,
        tags: Vec::new(),
        sent,
    }
}

pub fn read_synonyms(answer: &str, word: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = vec![word.to_ascii_lowercase()];
    let text = fenceless(trimmed(answer));
    for raw_line in text.split('\n') {
        if out.len() >= MAX_SYNONYMS {
            break;
        }
        let candidate = without_list_mark(raw_line);
        if candidate.is_empty()
            || candidate.len() > MAX_SYNONYM_BYTES
            || candidate.contains(['{', '}', '\\', '<', '>'])
            || candidate.contains(MARKER_OPEN)
        {
            continue;
        }
        let key = candidate.to_ascii_lowercase();
        if seen.iter().any(|existing| existing == &key) {
            continue;
        }
        seen.push(key);
        out.push(candidate.to_owned());
    }
    out
}

pub fn read_answer(prepared: &Prepared, answer: &str) -> Answer {
    let mut text = fenceless(trimmed(answer));
    text = unwrapped(text, "<line>", "</line>");
    text = unwrapped(text, "<edit>", "</edit>");
    if text.len() >= 2 && !prepared.sent.starts_with('"') {
        text = unwrapped(text, "\"", "\"");
    }
    if text.len() >= 6 && !prepared.sent.starts_with('“') {
        text = unwrapped(text, "“", "”");
    }
    let broken = with_breaks(text);
    if trimmed(&broken).is_empty() && !prepared.sent.is_empty() {
        return Answer {
            outcome: Outcome::Empty,
            text: String::new(),
        };
    }
    let Some(restored) = unmask(&broken, &prepared.tags) else {
        return Answer {
            outcome: Outcome::DroppedTag,
            text: String::new(),
        };
    };
    if restored == prepared.sent {
        return Answer {
            outcome: Outcome::Same,
            text: String::new(),
        };
    }
    Answer {
        outcome: Outcome::Changed,
        text: format!("{}{}{}", prepared.prefix, restored, prepared.suffix),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hikari_subtitle::{DocumentTime, TimeField};

    fn make_line(text: &str, start_ms: i64, end_ms: i64) -> Line {
        Line {
            text: text.as_bytes().to_vec(),
            start: TimeField {
                value: DocumentTime::from_microseconds(start_ms * 1000),
                ..TimeField::default()
            },
            end: TimeField {
                value: DocumentTime::from_microseconds(end_ms * 1000),
                ..TimeField::default()
            },
            style: b"Default".to_vec(),
            actor: b"Mio".to_vec(),
            ..Line::default()
        }
    }

    // parity: AiInline.MaskReplacesEveryBlockWithANumberedMarker
    #[test]
    fn ai_inline_mask_replaces_every_block_with_numbered_marker() {
        let m = mask(r"{\i1}Smells{\i0} amazing{\fad(100,0)}");
        assert_eq!(m.text, "⟦1⟧Smells⟦2⟧ amazing⟦3⟧");
        assert_eq!(m.tags.len(), 3);
        assert_eq!(m.tags[2], r"{\fad(100,0)}");
    }

    // parity: AiInline.UnmaskNeedsEveryMarkerOnceInOrder
    #[test]
    fn ai_inline_unmask_needs_every_marker_once_in_order() {
        let m = mask(r"{\i1}a{\i0} b");
        assert_eq!(
            unmask("⟦1⟧A⟦2⟧ B", &m.tags).as_deref(),
            Some(r"{\i1}A{\i0} B")
        );
        assert_eq!(unmask("⟦1⟧A B", &m.tags), None);
        assert_eq!(unmask("⟦2⟧A⟦1⟧ B", &m.tags), None);
        assert_eq!(unmask("⟦1⟧A⟦1⟧⟦2⟧", &m.tags), None);
        assert_eq!(unmask("⟦1⟧A⟦2⟧⟦3⟧", &m.tags), None);
        assert_eq!(unmask("⟦1A", &m.tags), None);
    }

    // parity: AiInline.SkipsCommentsEmptyTagOnlyDrawingsAndKaraoke
    #[test]
    fn ai_inline_skips_comments_empty_tag_only_drawings_and_karaoke() {
        let mut comment = make_line("Note", 1000, 3000);
        comment.comment = true;
        assert_eq!(skip_of(&comment), Skip::Comment);
        assert_eq!(skip_of(&make_line("", 1000, 3000)), Skip::Empty);
        assert_eq!(skip_of(&make_line("  ", 1000, 3000)), Skip::Empty);
        assert_eq!(
            skip_of(&make_line(r"{\an8\pos(960,80)}", 1000, 3000)),
            Skip::OnlyTags
        );
        assert_eq!(
            skip_of(&make_line(r"{\p1}m 0 0 l 10 0", 1000, 3000)),
            Skip::Drawing
        );
        assert_eq!(skip_of(&make_line(r"{\p0}Text", 1000, 3000)), Skip::None);
        assert_eq!(
            skip_of(&make_line(r"{\k20}ka{\k30}ra", 1000, 3000)),
            Skip::Karaoke
        );
        assert_eq!(skip_of(&make_line(r"{\kf20}ka", 1000, 3000)), Skip::Karaoke);
        assert_eq!(skip_of(&make_line(r"{\K20}ka", 1000, 3000)), Skip::Karaoke);
        assert_eq!(
            skip_of(&make_line(r"{\pos(1,2)\fnKozuka}Sign", 1000, 3000)),
            Skip::None
        );
        assert_eq!(skip_of(&make_line("Plain", 1000, 3000)), Skip::None);
    }

    // parity: AiInline.PromptCarriesTheLineItsTimesAndNeighboursOnly
    #[test]
    fn ai_inline_prompt_carries_line_times_and_neighbours_only() {
        let p = prepare(
            &Ask {
                action: Action::Rewrite,
                instruction: "less formal".to_owned(),
                ..Ask::default()
            },
            &make_line(r"{\i1}Well{\i0}, I mean it.", 1000, 3000),
            &Neighbours {
                before: vec!["Before one".to_owned()],
                after: vec!["After one".to_owned(), "After two".to_owned()],
            },
            None,
        );
        assert!(p.user.contains("Rewrite the Line: less formal"));
        assert!(p.user.contains("Style: Default"));
        assert!(p.user.contains("Speaker: Mio"));
        assert!(p.user.contains("Time: 0:00:01.00 to 0:00:03.00 (2.00 s)"));
        assert!(p.user.contains("Lines before:\nBefore one\n"));
        assert!(p.user.contains("Lines after:\nAfter one\nAfter two\n"));
        assert!(p.user.contains("<line>⟦1⟧Well⟦2⟧, I mean it.</line>"));
        assert!(!p.user.contains("\\i1"));
        assert!(p.system.contains("Keep every marker exactly once"));
    }

    // parity: AiInline.EachActionAsksItsOwnTask
    #[test]
    fn ai_inline_each_action_asks_its_own_task() {
        let l = make_line("Text", 0, 2000);
        let empty = Neighbours::default();
        assert!(
            prepare(
                &Ask {
                    action: Action::Shorten,
                    max_cps: 15,
                    ..Ask::default()
                },
                &l,
                &empty,
                None
            )
            .user
            .contains("15 characters per second or less: it is on screen for 2.00 s, so aim for at most 30")
        );
        assert!(
            prepare(
                &Ask {
                    action: Action::Spelling,
                    ..Ask::default()
                },
                &l,
                &empty,
                None
            )
            .user
            .contains("Fix the spelling, grammar and punctuation")
        );
        assert!(
            prepare(
                &Ask {
                    action: Action::Translate,
                    language: "English".to_owned(),
                    ..Ask::default()
                },
                &l,
                &empty,
                None
            )
            .user
            .contains("Translate the Line into English.")
        );
        assert!(
            prepare(
                &Ask {
                    action: Action::Custom,
                    instruction: "Add honorifics".to_owned(),
                    ..Ask::default()
                },
                &l,
                &empty,
                None
            )
            .user
            .contains("Rewrite the Line: Add honorifics")
        );
    }

    // parity: AiInline.ASpanSendsTheRestAsContextAndChangesOnlyThePart
    #[test]
    fn ai_inline_span_sends_rest_as_context_and_changes_only_part() {
        let l = make_line(r"{\i1}Hello{\i0} there, friend", 1000, 3000);
        let text = String::from_utf8(l.text.clone()).unwrap();
        let at = text.find("there").unwrap();
        let p = prepare(
            &Ask {
                action: Action::Spelling,
                ..Ask::default()
            },
            &l,
            &Neighbours::default(),
            Some((at, at + 5)),
        );
        assert!(
            p.user
                .contains("<line>Hello <edit>there</edit>, friend</line>")
        );
        assert!(p.user.contains("the part inside <edit>"));
        let a = read_answer(&p, "their");
        assert_eq!(a.outcome, Outcome::Changed);
        assert_eq!(a.text, r"{\i1}Hello{\i0} their, friend");
    }

    // parity: AiInline.ReadsTheAnswerBackIntoTheLine
    #[test]
    fn ai_inline_reads_answer_back_into_line() {
        let p = prepare(
            &Ask {
                action: Action::Rewrite,
                instruction: "x".to_owned(),
                ..Ask::default()
            },
            &make_line(r"{\i1}Smells{\i0} amazing though.", 1000, 3000),
            &Neighbours::default(),
            None,
        );
        let changed = read_answer(&p, "  ⟦1⟧Smells⟦2⟧ great.\n");
        assert_eq!(changed.outcome, Outcome::Changed);
        assert_eq!(changed.text, r"{\i1}Smells{\i0} great.");
        assert_eq!(
            read_answer(&p, "Smells great.").outcome,
            Outcome::DroppedTag
        );
        assert_eq!(
            read_answer(&p, "⟦1⟧Smells⟦2⟧ amazing though.").outcome,
            Outcome::Same
        );
        assert_eq!(read_answer(&p, "   ").outcome, Outcome::Empty);
        assert_eq!(read_answer(&p, "\"⟦1⟧A⟦2⟧ b\"").text, r"{\i1}A{\i0} b");
        assert_eq!(
            read_answer(&p, "<line>⟦1⟧A⟦2⟧ b</line>").text,
            r"{\i1}A{\i0} b"
        );
        assert_eq!(
            read_answer(&p, "```\n⟦1⟧A⟦2⟧ b\n```").text,
            r"{\i1}A{\i0} b"
        );
        assert_eq!(
            read_answer(&p, "⟦1⟧A⟦2⟧ b\n  second").text,
            r"{\i1}A{\i0} b\Nsecond"
        );
    }

    // parity: AiInline.KeepsQuotesTheLineAlreadyHad
    #[test]
    fn ai_inline_keeps_quotes_the_line_already_had() {
        let p = prepare(
            &Ask {
                action: Action::Spelling,
                ..Ask::default()
            },
            &make_line("\"Quoted.\"", 1000, 3000),
            &Neighbours::default(),
            None,
        );
        let a = read_answer(&p, "\"Quoted!\"");
        assert_eq!(a.outcome, Outcome::Changed);
        assert_eq!(a.text, "\"Quoted!\"");
    }

    // parity: AiInline.ActionIdsRoundTrip
    #[test]
    fn ai_inline_action_ids_round_trip() {
        for action in [
            Action::Rewrite,
            Action::Shorten,
            Action::Spelling,
            Action::Translate,
            Action::Custom,
        ] {
            assert_eq!(action_from_id(action_id(action)), Some(action));
        }
        assert_eq!(action_from_id("timing"), None);
    }

    // parity: AiInline.SynonymsSendTheWordInItsLineWithoutTags
    #[test]
    fn ai_inline_synonyms_send_word_in_line_without_tags() {
        let l = make_line(r"{\i1}A big{\i0} house", 1000, 3000);
        let text = String::from_utf8(l.text.clone()).unwrap();
        let at = text.find("big").unwrap();
        let p = prepare_synonyms(
            &l,
            &Neighbours {
                before: vec!["Before".to_owned()],
                after: vec!["After".to_owned()],
            },
            (at, at + 3),
        );
        assert!(p.user.contains("<line>A <word>big</word> house</line>"));
        assert!(p.user.contains("Lines before:\nBefore\n"));
        assert!(p.user.contains("Speaker: Mio"));
        assert!(!p.user.contains("\\i1"));
        assert!(p.system.contains("up to 8 replacements"));
        assert_eq!(p.sent, "big");
    }

    // parity: AiInline.SynonymsAreReadOnePerLineWithoutMarksRepeatsTheWordOrTags
    #[test]
    fn ai_inline_synonyms_read_one_per_line_filtered() {
        assert_eq!(
            read_synonyms(
                "1. large\n2) Huge\n- vast\n* \"great\"\n• “immense”\nLarge\nBig\n{\\i1}bold\n\n  sizeable  ",
                "big"
            ),
            vec!["large", "Huge", "vast", "great", "immense", "sizeable"]
        );
        assert_eq!(read_synonyms("```\nlarge\n```", "big"), vec!["large"]);
        assert!(read_synonyms("", "big").is_empty());
        assert!(read_synonyms("big\nBIG", "big").is_empty());
        assert_eq!(
            read_synonyms("a\nb\nc\nd\ne\nf\ng\nh\ni\nj", "big").len(),
            MAX_SYNONYMS
        );
        assert!(read_synonyms(&"x".repeat(MAX_SYNONYM_BYTES + 1), "big").is_empty());
    }
}
