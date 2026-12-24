use std::collections::BTreeMap;
use std::sync::Arc;

use hikari_document::{CommandRefusal, DocumentSession};
use hikari_subtitle::decode_styles;

use crate::kana::{is_kana, romaji_to_hiragana};
use crate::kanji_timer::{
    KanjiGroup, KanjiReading, KanjiTimer, KanjiTimerPair, KanjiTimerStatus, OwnedReadingAnalyzer,
    apply_kanji_timer, has_karaoke_tags, kanji_row_text, kanji_timer_lines,
};
use crate::karaoke_split::{KaraokeCharClass, from_u16, to_u16};

pub const SHOWN_GROUPS: usize = 60;

pub const SETTING_KANJI_TIMER_SUGGEST: &str = "audio.kanjiTimerSuggest";
pub const SETTING_KANJI_TIMER_MULTI: &str = "audio.kanjiTimerMulti";
pub const SETTING_KANJI_TIMER_FURIGANA: &str = "audio.kanjiTimerFurigana";

/// The switches in the Kanji timer window, each kept in its `audio.kanjiTimer*` setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KanjiTimerOptions {
    pub suggest: bool,
    pub multi: bool,
    pub furigana: bool,
}

impl Default for KanjiTimerOptions {
    fn default() -> Self {
        Self {
            suggest: true,
            multi: false,
            furigana: false,
        }
    }
}

pub type DictionaryFactory = Arc<dyn Fn() -> Option<OwnedReadingAnalyzer> + Send + Sync>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum KanjiTimerProblem {
    #[default]
    None,
    NoStyles,
    SameStyle,
    NoKaraoke,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KanjiGroupKind {
    Done,
    Current,
    Suggested,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KanjiPairRow {
    pub number: usize,
    pub kanji: String,
    pub romaji: String,
    pub status: KanjiTimerStatus,
    pub skipped: bool,
    pub linked: Option<usize>,
    pub groups: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KanjiWindowSyllable {
    pub text: String,
    pub cs: i32,
    pub index: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KanjiGroupFurigana {
    pub reading: String,
    pub typed: bool,
    pub differs: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KanjiWindowGroup {
    pub kind: KanjiGroupKind,
    pub syllables: Vec<KanjiWindowSyllable>,
    pub kanji: String,
    pub first: usize,
    pub characters: usize,
    pub blank: bool,
    pub furigana: Option<KanjiGroupFurigana>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KanjiDetailFurigana {
    pub reading: String,
    pub suggestion: String,
    pub typed: bool,
    pub dictionary: String,
    pub not_sung: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KanjiSelectionDetail {
    pub kanji: String,
    pub romaji: String,
    pub reading: String,
    pub cs: i32,
    pub blank: bool,
    pub furigana: Option<KanjiDetailFurigana>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KanjiResultToken {
    pub tag: bool,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KanjiPairWindow {
    pub times: String,
    pub duration_cs: i32,
    pub groups: Vec<KanjiWindowGroup>,
    pub earlier: usize,
    pub later: usize,
    pub rest_syllables: Vec<KanjiWindowSyllable>,
    pub rest_kanji: Vec<(usize, String)>,
    pub detail: Option<KanjiSelectionDetail>,
    pub no_kanji_left: String,
    pub can_accept: bool,
    pub can_unlink: bool,
    pub can_previous: bool,
    pub result_tokens: Vec<KanjiResultToken>,
    pub result_plain: String,
    pub total_cs: i32,
}

struct KeptTabState {
    timer: Option<KanjiTimer>,
    romaji_style: String,
    kanji_style: String,
}

fn has_kanji_u16(text: &[u16]) -> bool {
    text.iter().any(|&c| !is_kana(u32::from(c)) && c > 0x2E80)
}

fn simplify_whitespace(text: &str) -> String {
    let mut out = String::new();
    for part in text.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(part);
    }
    out
}

fn contains_ascii_ignore_case(haystack: &str, needle: &str) -> bool {
    haystack
        .to_ascii_lowercase()
        .contains(&needle.to_ascii_lowercase())
}

fn ass_time(ms: i32) -> String {
    let cs = ms.max(0) / 10;
    format!(
        "{}:{:02}:{:02}.{:02}",
        cs / 360_000,
        cs / 6000 % 60,
        cs / 100 % 60,
        cs % 100
    )
}

fn pending_count(timer: &KanjiTimer) -> usize {
    timer.pending().len() + timer.pending_skips().len()
}

fn read_timer_lines(timer: &mut KanjiTimer, styles: [&String; 2], session: &DocumentSession) {
    let [romaji, kanji] = styles.map(|style| style.as_bytes());
    let (romaji, kanji) = kanji_timer_lines(session.document(), romaji, kanji);
    timer.set_lines(romaji, kanji);
}

fn write_pending(
    timer: &mut KanjiTimer,
    styles: [&String; 2],
    session: &mut DocumentSession,
) -> Result<(), CommandRefusal> {
    apply_kanji_timer(timer, session)?;
    timer.applied();
    read_timer_lines(timer, styles, session);
    Ok(())
}

pub struct KanjiTimerController {
    options: KanjiTimerOptions,
    open: bool,
    document_id: u64,
    styles: Vec<String>,
    romaji_style: String,
    kanji_style: String,
    problem: KanjiTimerProblem,
    timer: Option<KanjiTimer>,
    kept: BTreeMap<u64, KeptTabState>,
    dictionary_factory: Option<DictionaryFactory>,
    dictionary_loaded: bool,
    dictionary: Option<OwnedReadingAnalyzer>,
}

impl Default for KanjiTimerController {
    fn default() -> Self {
        Self::new(None)
    }
}

impl KanjiTimerController {
    pub fn new(dictionary_factory: Option<DictionaryFactory>) -> Self {
        Self {
            options: KanjiTimerOptions::default(),
            open: false,
            document_id: 0,
            styles: Vec::new(),
            romaji_style: String::new(),
            kanji_style: String::new(),
            problem: KanjiTimerProblem::None,
            timer: None,
            kept: BTreeMap::new(),
            dictionary_factory,
            dictionary_loaded: false,
            dictionary: None,
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn open(&mut self, document_id: u64, session: &DocumentSession) {
        self.open = true;
        self.read_lines(document_id, session);
    }

    pub fn close(&mut self) {
        self.open = false;
    }

    pub fn document_edited(&mut self, document_id: u64, session: &DocumentSession) {
        if !self.open {
            return;
        }
        self.read_lines(document_id, session);
    }

    pub fn options(&self) -> KanjiTimerOptions {
        self.options
    }

    pub fn set_options(&mut self, options: KanjiTimerOptions) {
        if options == self.options {
            return;
        }
        let suggest_changed = options.suggest != self.options.suggest;
        self.options = options;
        if let Some(timer) = &mut self.timer
            && suggest_changed
        {
            timer.set_suggest(options.suggest);
        }
        self.configure_active_timer();
    }

    pub fn no_dictionary(&self) -> bool {
        self.options.furigana && self.dictionary_loaded && self.dictionary.is_none()
    }

    pub fn styles(&self) -> &[String] {
        &self.styles
    }

    pub fn romaji_style(&self) -> &str {
        &self.romaji_style
    }

    pub fn kanji_style(&self) -> &str {
        &self.kanji_style
    }

    pub fn problem(&self) -> KanjiTimerProblem {
        self.problem
    }

    pub fn set_styles(
        &mut self,
        romaji: &str,
        kanji: &str,
        document_id: u64,
        session: &DocumentSession,
    ) {
        if romaji == self.romaji_style && kanji == self.kanji_style {
            return;
        }
        self.romaji_style = romaji.to_owned();
        self.kanji_style = kanji.to_owned();
        self.timer = None;
        self.read_lines(document_id, session);
    }

    fn ensure_dictionary_loaded(&mut self) {
        if self.dictionary_loaded {
            return;
        }
        self.dictionary_loaded = true;
        self.dictionary = self
            .dictionary_factory
            .as_ref()
            .and_then(|factory| factory());
    }

    fn configure_active_timer(&mut self) {
        let KanjiTimerOptions {
            multi, furigana, ..
        } = self.options;
        if furigana {
            self.ensure_dictionary_loaded();
        }
        let dict = self.dictionary.clone();
        if let Some(timer) = &mut self.timer {
            timer.set_multi(multi);
            timer.set_furigana(furigana);
            if furigana
                && !timer.has_dictionary()
                && let Some(analyzer) = dict
            {
                timer.set_dictionary(Some(analyzer));
            }
        }
    }

    fn guess_styles(&mut self, session: &DocumentSession) {
        self.romaji_style.clear();
        self.kanji_style.clear();
        let mut karaoke: BTreeMap<String, usize> = BTreeMap::new();
        let mut lines: BTreeMap<String, usize> = BTreeMap::new();
        for line in session.document().lines() {
            if line.text.is_empty() {
                continue;
            }
            let style = String::from_utf8_lossy(&line.style).into_owned();
            *lines.entry(style.clone()).or_insert(0) += 1;
            let text_u16 = to_u16(&String::from_utf8_lossy(&line.text));
            if has_karaoke_tags(&text_u16) {
                *karaoke.entry(style).or_insert(0) += 1;
            }
        }
        let mut most = 0usize;
        for style in &self.styles {
            let count = karaoke.get(style).copied().unwrap_or(0);
            if count > most {
                most = count;
                self.romaji_style = style.clone();
            }
        }
        if self.romaji_style.is_empty()
            && let Some(first) = self.styles.first()
        {
            self.romaji_style = first.clone();
        }
        for style in &self.styles {
            if style != &self.romaji_style
                && (contains_ascii_ignore_case(style, "kanji")
                    || contains_ascii_ignore_case(style, "jp"))
            {
                self.kanji_style = style.clone();
                return;
            }
        }
        if let Some(at) = self.styles.iter().position(|s| s == &self.romaji_style) {
            let len = self.styles.len();
            for offset in 1..=len {
                let style = &self.styles[(at + offset) % len];
                if style != &self.romaji_style && lines.get(style).copied().unwrap_or(0) > 0 {
                    self.kanji_style = style.clone();
                    return;
                }
            }
        }
        for style in &self.styles {
            if style != &self.romaji_style {
                self.kanji_style = style.clone();
                return;
            }
        }
    }

    fn read_lines(&mut self, document_id: u64, session: &DocumentSession) {
        if document_id != self.document_id {
            if self.document_id != 0 {
                self.kept.insert(
                    self.document_id,
                    KeptTabState {
                        timer: self.timer.take(),
                        romaji_style: std::mem::take(&mut self.romaji_style),
                        kanji_style: std::mem::take(&mut self.kanji_style),
                    },
                );
            }
            self.document_id = document_id;
            self.timer = None;
            self.romaji_style.clear();
            self.kanji_style.clear();
            if let Some(kept) = self.kept.remove(&document_id) {
                self.timer = kept.timer;
                self.romaji_style = kept.romaji_style;
                self.kanji_style = kept.kanji_style;
                let suggest = self.options.suggest;
                if let Some(timer) = &mut self.timer
                    && timer.suggest() != suggest
                {
                    timer.set_suggest(suggest);
                }
            }
        }

        self.styles = decode_styles(session.document())
            .into_iter()
            .map(|s| String::from_utf8_lossy(&s.name).into_owned())
            .collect();
        if !self.styles.contains(&self.romaji_style) || !self.styles.contains(&self.kanji_style) {
            self.timer = None;
            self.guess_styles(session);
        }
        self.problem = KanjiTimerProblem::None;
        if self.styles.is_empty() {
            self.problem = KanjiTimerProblem::NoStyles;
            self.timer = None;
            return;
        }
        if self.romaji_style == self.kanji_style {
            self.problem = KanjiTimerProblem::SameStyle;
            self.timer = None;
            return;
        }
        let (romaji, kanji) = kanji_timer_lines(
            session.document(),
            self.romaji_style.as_bytes(),
            self.kanji_style.as_bytes(),
        );
        if romaji.is_empty() {
            self.problem = KanjiTimerProblem::NoKaraoke;
            self.timer = None;
            return;
        }
        if self.timer.is_none() {
            let mut timer = KanjiTimer::new(KaraokeCharClass::unicode());
            timer.set_suggest(self.options.suggest);
            self.timer = Some(timer);
        }
        self.configure_active_timer();
        if let Some(timer) = &mut self.timer {
            timer.set_lines(romaji, kanji);
        }
    }

    pub fn pairs(&self) -> Vec<KanjiPairRow> {
        let Some(timer) = &self.timer else {
            return Vec::new();
        };
        let view = timer.view();
        let current = timer.current();
        timer
            .pairs()
            .iter()
            .enumerate()
            .map(|(idx, pair): (usize, &KanjiTimerPair)| {
                let (linked, groups) = if idx as isize == current
                    && let Some(ref v) = view
                {
                    let has_sel = v.selection.syllables > 0 || v.selection.characters > 0;
                    (
                        Some(v.linked.len()),
                        Some(v.linked.len() + usize::from(has_sel) + v.rest.len()),
                    )
                } else {
                    (None, None)
                };
                KanjiPairRow {
                    number: idx + 1,
                    kanji: pair
                        .kanji
                        .as_ref()
                        .map(|l| from_u16(&kanji_row_text(&l.text)))
                        .unwrap_or_default(),
                    romaji: pair
                        .romaji
                        .as_ref()
                        .map(|l| from_u16(&kanji_row_text(&l.text)))
                        .unwrap_or_default(),
                    status: pair.status,
                    skipped: pair.skipped,
                    linked,
                    groups,
                }
            })
            .collect()
    }

    pub fn current(&self) -> isize {
        self.timer.as_ref().map_or(-1, KanjiTimer::current)
    }

    pub fn pending(&self) -> usize {
        self.timer.as_ref().map_or(0, pending_count)
    }

    pub fn can_undo(&self) -> bool {
        self.timer.as_ref().is_some_and(KanjiTimer::can_undo)
    }

    pub fn can_redo(&self) -> bool {
        self.timer.as_ref().is_some_and(KanjiTimer::can_redo)
    }

    pub fn pair_window(&self) -> Option<KanjiPairWindow> {
        let timer = self.timer.as_ref()?;
        let v = timer.view()?;
        let current_idx = usize::try_from(timer.current()).ok()?;
        let pair = timer.pairs().get(current_idx)?;
        let romaji_line = pair.romaji.as_ref()?;

        let has_sel = v.selection.syllables > 0 || v.selection.characters > 0;
        let group_count = v.linked.len() + usize::from(has_sel) + v.rest.len();
        let shown_from = v.linked.len().saturating_sub(SHOWN_GROUPS / 2);
        let shown_to = group_count.min(shown_from + SHOWN_GROUPS);

        let mut runs_of: Vec<Vec<&KanjiReading>> = vec![Vec::new(); group_count];
        for r in &v.readings {
            if let Some(bucket) = runs_of.get_mut(r.group) {
                bucket.push(r);
            }
        }

        let syllables_of = |from: usize, count: usize| -> Vec<KanjiWindowSyllable> {
            let end = from
                .saturating_add(count.min(SHOWN_GROUPS))
                .min(v.syllables.len());
            (from..end)
                .map(|k| KanjiWindowSyllable {
                    text: from_u16(&v.syllables[k].text).trim().to_owned(),
                    cs: v.syllables[k].cs,
                    index: k,
                })
                .collect()
        };

        let characters_of = |from: usize, count: usize| -> String {
            let end = from.saturating_add(count).min(v.kanji.units.len());
            let mut out = String::new();
            for unit in v.kanji.units.get(from..end).unwrap_or(&[]) {
                out.push_str(&from_u16(&unit.text));
            }
            out
        };

        let join_runs = |runs: &[&KanjiReading], extract: fn(&KanjiReading) -> &[u16]| -> String {
            let parts: Vec<String> = runs.iter().map(|r| from_u16(extract(r))).collect();
            parts.join(" ").trim().to_owned()
        };

        let mut groups = Vec::with_capacity(shown_to.saturating_sub(shown_from));
        let mut detail = None;
        let mut index = 0usize;
        let mut syllable = 0usize;
        let mut character = 0usize;

        let mut add_group = |g: &KanjiGroup, kind: KanjiGroupKind| {
            let runs = runs_of.get(index).map(Vec::as_slice).unwrap_or(&[]);
            let shown = index >= shown_from && index < shown_to;
            index += 1;
            let kanji = if shown || kind == KanjiGroupKind::Current {
                characters_of(character, g.characters)
            } else {
                String::new()
            };
            let typed = runs.iter().any(|r| r.typed.is_some());
            let reading = join_runs(runs, KanjiReading::reading);
            if shown {
                let furigana = if runs.is_empty() {
                    None
                } else {
                    Some(KanjiGroupFurigana {
                        reading: reading.clone(),
                        typed,
                        differs: runs.iter().any(|r| r.differs),
                    })
                };
                groups.push(KanjiWindowGroup {
                    kind,
                    syllables: syllables_of(syllable, g.syllables),
                    kanji: kanji.clone(),
                    first: character,
                    characters: g.characters,
                    blank: g.characters == 0,
                    furigana,
                });
            }
            if kind == KanjiGroupKind::Current {
                let mut romaji_u16 = Vec::new();
                let mut cs = 0i32;
                let end_k = syllable.saturating_add(g.syllables).min(v.syllables.len());
                for syl in v.syllables.get(syllable..end_k).unwrap_or(&[]) {
                    romaji_u16.extend_from_slice(&syl.text);
                    cs += syl.cs;
                }
                let sung = romaji_to_hiragana(&romaji_u16);
                let kanji_u16 = to_u16(&kanji);
                let detail_reading = match sung {
                    Some(kana) if has_kanji_u16(&kanji_u16) => from_u16(&kana),
                    _ => String::new(),
                };
                let furigana = if runs.is_empty() {
                    None
                } else {
                    let dictionary = runs
                        .iter()
                        .find(|r| r.differs)
                        .map(|r| from_u16(&r.dictionary))
                        .unwrap_or_default();
                    let suggestion = join_runs(runs, |r| r.suggested.as_slice());
                    let not_sung = !suggestion.is_empty() && runs.iter().all(|r| !r.sung);
                    Some(KanjiDetailFurigana {
                        reading,
                        suggestion,
                        typed,
                        dictionary,
                        not_sung,
                    })
                };
                detail = Some(KanjiSelectionDetail {
                    kanji,
                    romaji: simplify_whitespace(&from_u16(&romaji_u16)),
                    reading: detail_reading,
                    cs,
                    blank: g.characters == 0,
                    furigana,
                });
            }
            syllable += g.syllables;
            character += g.characters;
        };

        for g in &v.linked {
            add_group(g, KanjiGroupKind::Done);
        }
        if has_sel {
            add_group(&v.selection, KanjiGroupKind::Current);
        }
        for g in &v.rest {
            add_group(g, KanjiGroupKind::Suggested);
        }

        let rest_kanji_end = character
            .saturating_add(SHOWN_GROUPS)
            .min(v.kanji.units.len());
        let rest_kanji = (character..rest_kanji_end)
            .map(|c| (c, from_u16(&v.kanji.units[c].text)))
            .collect();

        let mut no_kanji_left = String::new();
        if has_sel && v.selection.characters == 0 {
            let used: usize = v.linked.iter().map(|g| g.characters).sum();
            let from: usize = v.linked.iter().map(|g| g.syllables).sum();
            if used >= v.kanji.units.len() {
                let parts: Vec<String> = syllables_of(from, v.selection.syllables)
                    .into_iter()
                    .map(|s| s.text)
                    .collect();
                no_kanji_left = parts.join(" ");
            }
        }

        let mut result_tokens = Vec::new();
        let result_plain = v.output.as_deref().map(from_u16).unwrap_or_default();
        if !result_plain.is_empty() {
            let mut rest = result_plain.as_str();
            let max_tokens = 4 * SHOWN_GROUPS;
            while !rest.is_empty() {
                let tag = rest.starts_with('{');
                let end = if tag {
                    rest.find('}').map_or(rest.len(), |pos| pos + 1)
                } else {
                    rest.find('{').unwrap_or(rest.len())
                };
                if result_tokens.len() >= max_tokens {
                    result_tokens.push(KanjiResultToken {
                        tag: false,
                        text: "\u{2026}".to_owned(),
                    });
                    break;
                }
                result_tokens.push(KanjiResultToken {
                    tag,
                    text: rest[..end].to_owned(),
                });
                rest = &rest[end..];
            }
        }

        let total_cs = v.syllables.iter().map(|s| s.cs).sum();
        let can_previous = (0..current_idx).any(|q| {
            let p = &timer.pairs()[q];
            p.romaji.is_some() && p.kanji.is_some()
        });

        Some(KanjiPairWindow {
            times: format!(
                "{} \u{2013} {}",
                ass_time(romaji_line.start_ms),
                ass_time(romaji_line.end_ms)
            ),
            duration_cs: (romaji_line.end_ms - romaji_line.start_ms) / 10,
            groups,
            earlier: shown_from,
            later: group_count.saturating_sub(shown_to),
            rest_syllables: syllables_of(syllable, v.syllables.len().saturating_sub(syllable)),
            rest_kanji,
            detail,
            no_kanji_left,
            can_accept: v.can_accept,
            can_unlink: !v.linked.is_empty(),
            can_previous,
            result_tokens,
            result_plain,
            total_cs,
        })
    }

    pub fn grow_syllables(&mut self) -> bool {
        self.timer.as_mut().is_some_and(KanjiTimer::grow_syllables)
    }

    pub fn shrink_syllables(&mut self) -> bool {
        self.timer
            .as_mut()
            .is_some_and(KanjiTimer::shrink_syllables)
    }

    pub fn grow_characters(&mut self) -> bool {
        self.timer.as_mut().is_some_and(KanjiTimer::grow_characters)
    }

    pub fn shrink_characters(&mut self) -> bool {
        self.timer
            .as_mut()
            .is_some_and(KanjiTimer::shrink_characters)
    }

    pub fn link(&mut self) -> bool {
        self.timer.as_mut().is_some_and(KanjiTimer::link)
    }

    pub fn unlink(&mut self) -> bool {
        self.timer.as_mut().is_some_and(KanjiTimer::unlink)
    }

    pub fn enter(&mut self) -> bool {
        self.timer.as_mut().is_some_and(KanjiTimer::enter)
    }

    pub fn accept_line(&mut self) -> bool {
        self.timer.as_mut().is_some_and(KanjiTimer::accept_line)
    }

    pub fn skip_romaji(&mut self) -> bool {
        self.timer.as_mut().is_some_and(KanjiTimer::skip_romaji)
    }

    pub fn skip_kanji(&mut self) -> bool {
        self.timer.as_mut().is_some_and(KanjiTimer::skip_kanji)
    }

    pub fn pair_again(&mut self, pair: isize) -> bool {
        self.timer.as_mut().is_some_and(|t| t.pair_again(pair))
    }

    pub fn previous(&mut self) -> bool {
        self.timer.as_mut().is_some_and(KanjiTimer::previous)
    }

    pub fn choose(&mut self, pair: isize) -> bool {
        self.timer.as_mut().is_some_and(|t| t.choose(pair))
    }

    pub fn undo(&mut self) -> bool {
        self.timer.as_mut().is_some_and(KanjiTimer::undo)
    }

    pub fn redo(&mut self) -> bool {
        self.timer.as_mut().is_some_and(KanjiTimer::redo)
    }

    pub fn set_reading(&mut self, reading: &str) -> bool {
        let trimmed = to_u16(reading.trim());
        self.timer.as_mut().is_some_and(|t| t.set_reading(&trimmed))
    }

    pub fn use_suggestion(&mut self) -> bool {
        self.timer.as_mut().is_some_and(KanjiTimer::use_suggestion)
    }

    pub fn click_syllable(&mut self, syllable: usize) -> bool {
        self.timer
            .as_mut()
            .is_some_and(|t| t.click_syllable(syllable))
    }

    pub fn click_character(&mut self, character: usize) -> bool {
        self.timer
            .as_mut()
            .is_some_and(|t| t.click_character(character))
    }

    pub fn accept_all(&mut self) -> i32 {
        self.timer
            .as_mut()
            .map_or(0, KanjiTimer::accept_all_suggestions)
    }

    pub fn apply(
        &mut self,
        document_id: u64,
        session: &mut DocumentSession,
    ) -> Result<bool, CommandRefusal> {
        if document_id != self.document_id {
            return Ok(false);
        }
        let Some(timer) = &mut self.timer else {
            return Ok(false);
        };
        if !timer.has_pending() {
            return Ok(true);
        }
        let styles = [&self.romaji_style, &self.kanji_style];
        write_pending(timer, styles, session)?;
        Ok(true)
    }

    pub fn discard(&mut self, document_id: u64, session: &DocumentSession) {
        self.timer = None;
        self.read_lines(document_id, session);
    }

    fn kept_or_current(&self, document_id: u64) -> Option<&KanjiTimer> {
        if document_id == self.document_id {
            return self.timer.as_ref();
        }
        self.kept.get(&document_id)?.timer.as_ref()
    }

    /// Lines of `document_id` that are done but not in its subtitles yet, open window or not.
    pub fn pending_for(&self, document_id: u64) -> usize {
        self.kept_or_current(document_id).map_or(0, pending_count)
    }

    /// Writes `document_id`'s pending timing before a save on close.
    pub fn apply_to(
        &mut self,
        document_id: u64,
        session: &mut DocumentSession,
    ) -> Result<(), CommandRefusal> {
        if document_id == self.document_id {
            self.read_lines(document_id, session);
            return if self.pending() == 0 {
                Ok(())
            } else {
                self.apply(document_id, session).map(|_| ())
            };
        }
        let Some(kept) = self.kept.get_mut(&document_id) else {
            return Ok(());
        };
        let Some(timer) = &mut kept.timer else {
            return Ok(());
        };
        let styles = [&kept.romaji_style, &kept.kanji_style];
        read_timer_lines(timer, styles, session);
        if timer.has_pending() {
            write_pending(timer, styles, session)?;
        }
        Ok(())
    }

    /// Drops what is kept for a closed document.
    pub fn forget(&mut self, document_id: u64) {
        self.kept.remove(&document_id);
        if document_id == self.document_id {
            self.document_id = 0;
            self.timer = None;
            self.styles.clear();
            self.romaji_style.clear();
            self.kanji_style.clear();
            self.problem = KanjiTimerProblem::NoStyles;
        }
    }
}

#[cfg(test)]
mod tests {
    use hikari_ass::load_ass;
    use hikari_document::SubtitleDocument;

    use super::*;

    #[test]
    fn kanji_timer_controller_applies_timed_kanji_and_caps_window() {
        let ass = "[Script Info]\nScriptType: v4.00+\n\n[V4+ Styles]\n\
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
Style: Romaji,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\
Style: Kanji,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\n\
[Events]\n\
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
Dialogue: 0,0:00:01.00,0:00:02.00,Romaji,,0,0,0,,{\\k50}ka{\\k50}ze\n\
Dialogue: 0,0:00:01.00,0:00:02.00,Kanji,,0,0,0,,\u{98a8}\n";
        let mut session = DocumentSession::new(
            SubtitleDocument::new(load_ass(ass.as_bytes()).document),
            false,
        );
        let mut ctrl = KanjiTimerController::new(None);
        ctrl.open(1, &session);
        assert_eq!(ctrl.problem(), KanjiTimerProblem::None);
        assert_eq!(ctrl.romaji_style(), "Romaji");
        assert_eq!(ctrl.kanji_style(), "Kanji");
        assert!(!ctrl.no_dictionary());
        let furigana = KanjiTimerOptions {
            furigana: true,
            ..KanjiTimerOptions::default()
        };
        ctrl.set_options(furigana);
        assert!(ctrl.no_dictionary());
        ctrl.set_options(KanjiTimerOptions::default());

        assert!(ctrl.accept_line());
        assert_eq!(ctrl.pending(), 1);
        let other = DocumentSession::new_empty_ass();
        ctrl.document_edited(2, &other);
        assert_eq!((ctrl.pending(), ctrl.pending_for(1)), (0, 1));
        ctrl.apply_to(1, &mut session).expect("apply the other tab");
        assert_eq!(ctrl.pending_for(1), 0);
        ctrl.document_edited(1, &session);
        let kanji_line = session
            .document()
            .lines()
            .find(|l| l.style == b"Kanji")
            .expect("kanji line");
        assert_eq!(
            String::from_utf8_lossy(&kanji_line.text),
            "{\\k100}\u{98a8}"
        );
        assert_eq!(ctrl.pending(), 0);
        assert!(ctrl.pair_window().expect("window").result_tokens.len() <= 241);
    }

    #[test]
    fn a_hss_keeps_the_pairing_that_an_ass_gets_in_its_kanji_line() {
        let styles = "[V4+ Styles]\nFormat: Name, Fontname, Fontsize\nStyle: Romaji,Arial,20\nStyle: Kanji,Arial,20\n\n";
        let ass = format!(
            "[Script Info]\nScriptType: v4.00+\n\n{styles}[Events]\n\
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
Dialogue: 0,0:00:01.00,0:00:03.00,Romaji,,0,0,0,,{{\\kf50}}ka{{\\kf50}}ze {{\\kf30}}no{{\\kf70}}ne\n\
Dialogue: 0,0:00:01.00,0:00:03.00,Kanji,,0,0,0,,\u{98a8}\u{306e}\u{97f3}\n"
        );
        let hss = "HikariSub Source 1\nseed: a2b3c4d5\n\n[style Romaji]\nfont: 20 Arial\n\n[style Kanji]\nfont: 20 Arial\n\n\
[karaoke r6m2q4za] 1 3\nstyle: Romaji\ntag: kf\n~ 0 ka\n~ 50 ze\n/\n~ 100 no\n~ 130 ne\n\n\
@m2m2m2m2 1 3\nstyle: Kanji\n> \u{98a8}\u{306e}\u{97f3}\n";
        let timed = |loaded: hikari_document::Loaded| {
            let document = SubtitleDocument::new(loaded.document);
            let mut session = DocumentSession::new(document, false);
            let mut ctrl = KanjiTimerController::new(None);
            ctrl.set_options(KanjiTimerOptions {
                multi: true,
                ..KanjiTimerOptions::default()
            });
            ctrl.open(1, &session);
            assert!(ctrl.accept_line());
            ctrl.apply(1, &mut session).expect("it applies");
            let kanji = session.document().lines().find(|l| l.style == b"Kanji");
            let text = String::from_utf8_lossy(&kanji.expect("kanji line").text).into_owned();
            (text, session)
        };
        let (in_ass, _) = timed(load_ass(ass.as_bytes()));
        let (in_hss, mut session) = timed(hikari_hss_session::open_hss(hss.as_bytes(), None));
        assert!(in_ass.contains("{\\kf50}#"), "{in_ass}");
        assert_eq!(in_hss, in_ass);

        let saved = |session: &DocumentSession| {
            let document = session.document();
            let binding = hikari_hss_session::HssBinding::of(document).expect("a .hss");
            String::from_utf8(binding.encode(document).expect("it saves").bytes).expect("UTF-8")
        };
        let written = saved(&session);
        assert!(
            written.contains("kanji-style: Kanji\nkanji:\n  1 \u{98a8}\n  1 #\n"),
            "{written}"
        );
        assert!(!written.contains("@m2m2m2m2"));
        let reopened =
            SubtitleDocument::new(hikari_hss_session::open_hss(written.as_bytes(), None).document);
        let kanji = reopened.lines().find(|l| l.style == b"Kanji");
        assert_eq!(kanji.expect("kanji line").text, in_ass.as_bytes());

        let own = |kanji: &str| {
            let block = "~ 20 ka\n  + 40 |\u{304c}\n~ 50 ze\n/\n~ 100 no\n~ 130 ne\nkanji-style: Kanji\nkanji:\n";
            let start = hss.find("~ 0 ka").expect("the block");
            let file = format!("{}{block}{kanji}", &hss[..start]);
            let loaded = hikari_hss_session::open_hss(file.as_bytes(), None);
            let session = DocumentSession::new(SubtitleDocument::new(loaded.document), false);
            let mut ctrl = KanjiTimerController::new(None);
            ctrl.open(1, &session);
            let timer = ctrl.timer.as_ref().expect("a timer");
            let view = timer.view().expect("a pair");
            let groups = |groups: &[KanjiGroup]| -> Vec<(usize, usize)> {
                groups.iter().map(|g| (g.syllables, g.characters)).collect()
            };
            (
                timer.pairs()[0].status,
                groups(&view.linked),
                groups(&view.rest),
            )
        };
        let all = own("  1 \u{98a8}\u{306e}\n  3 \u{97f3}\n");
        assert_eq!(
            all,
            (
                KanjiTimerStatus::Applied,
                vec![(1, 0), (2, 2), (3, 1)],
                vec![]
            )
        );
        let (status, linked, _) = own("  1 \u{98a8}\u{306e}\n");
        assert_ne!(status, KanjiTimerStatus::Applied);
        assert_eq!(linked, [(1, 0), (2, 2)]);
        let (_, linked, _) = own("  0 \u{98a8}\u{306e}\u{97f3}\n");
        assert_eq!(linked, []);
        assert!(session.undo());
        assert_eq!(saved(&session), hss);
    }
}
