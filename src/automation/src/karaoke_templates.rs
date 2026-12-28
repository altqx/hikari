use crate::template_preview::template_kind_of;
use hikari_cmath_sys::ExactMaths;
use hikari_document::{DocumentSession, SubtitleDocument};
use sha2::{Digest as _, Sha256};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::Duration;

pub const MODE_KEY: &str = "Karaoke Templater";
pub const MODE_KARAOK: &str = "karaOK";
pub const MODE_STOCK: &str = "Aegisub 3.2.2";
pub const LUA_TIMEOUT_MS_KEY: &str = "_hikari_lua_timeout_ms";
pub const DEFAULT_LUA_TIMEOUT: Duration = Duration::from_secs(10);
pub const MIN_LUA_TIMEOUT: Duration = Duration::from_millis(1);
pub const MAX_LUA_TIMEOUT: Duration = Duration::from_secs(86_400);

pub fn format_timeout_seconds(duration: Duration) -> String {
    let raw_ms = duration.as_millis();
    let ms = if raw_ms == 0 && !duration.is_zero() {
        1u64
    } else {
        u64::try_from(raw_ms).unwrap_or(u64::MAX)
    };
    if ms.is_multiple_of(1000) {
        let secs = ms / 1000;
        if secs == 1 {
            "1 second".to_owned()
        } else {
            format!("{secs} seconds")
        }
    } else {
        let secs = ms as f64 / 1000.0;
        format!("{secs} seconds")
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Stock,
    KaraOK,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Unit {
    #[default]
    None,
    Syl,
    Word,
    Char,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Where {
    pub index: i32,
    pub number: i32,
    pub kind: String,
    pub effect: String,
    pub style: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct At {
    pub start: usize,
    pub length: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Problem {
    pub level: i32,
    pub where_at: Option<Where>,
    pub at: Option<At>,
    pub message: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Part {
    pub text: String,
    pub where_at: Where,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Template {
    pub code: bool,
    pub text: String,
    pub pre: String,
    pub style: Option<String>,
    pub stylegroup: Option<String>,
    pub unit: Unit,
    pub loops: f64,
    pub layer: i32,
    pub addtext: bool,
    pub keeptags: bool,
    pub multi: bool,
    pub isline: bool,
    pub perchar: bool,
    pub noblank: bool,
    pub fx: Option<String>,
    pub fxgroup: Option<String>,
    pub id: Option<String>,
    pub where_at: Option<Where>,
    pub text_where: Option<Where>,
    pub pre_where: Option<Where>,
    pub text_parts: Vec<Part>,
    pub pre_parts: Vec<Part>,
}

impl Default for Template {
    fn default() -> Self {
        Self {
            code: false,
            text: String::new(),
            pre: String::new(),
            style: None,
            stylegroup: None,
            unit: Unit::None,
            loops: 1.0,
            layer: 0,
            addtext: true,
            keeptags: false,
            multi: false,
            isline: false,
            perchar: false,
            noblank: false,
            fx: None,
            fxgroup: None,
            id: None,
            where_at: None,
            text_where: None,
            pre_where: None,
            text_parts: Vec::new(),
            pre_parts: Vec::new(),
        }
    }
}

pub type TemplateRef = Rc<Template>;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Templates {
    pub once: Vec<TemplateRef>,
    pub line: Vec<TemplateRef>,
    pub syl: Vec<TemplateRef>,
    pub furi: Vec<TemplateRef>,
    pub word: Vec<TemplateRef>,
    pub chr: Vec<TemplateRef>,
    pub furichar: Vec<TemplateRef>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SubsEntry {
    pub dialogue: bool,
    pub comment: bool,
    pub layer: i32,
    pub effect: String,
    pub text: String,
    pub style: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Parsed {
    pub templates: Templates,
    pub removed: Vec<i32>,
    pub problems: Vec<Problem>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Number(f64),
    Text(String),
}

pub type Variables = BTreeMap<String, Value>;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum EvaluatedKind {
    Text,
    #[default]
    Keep,
    ParseError,
    RuntimeError,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Evaluated {
    pub kind: EvaluatedKind,
    pub text: String,
}

impl Evaluated {
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            kind: EvaluatedKind::Text,
            text: text.into(),
        }
    }

    pub fn keep() -> Self {
        Self::default()
    }
}

fn is_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

fn is_variable_char(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

fn is_identifier_char(b: u8) -> bool {
    is_variable_char(b) || b.is_ascii_digit()
}

pub fn headtail(s: &str) -> (&str, &str) {
    let bytes = s.as_bytes();
    let mut space = 0;
    while space < bytes.len() && !is_space(bytes[space]) {
        space += 1;
    }
    if space == bytes.len() {
        return (s, "");
    }
    let mut tail = space;
    while tail < bytes.len() && is_space(bytes[tail]) {
        tail += 1;
    }
    (&s[..space], &s[tail..])
}

pub fn lower(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if c.is_ascii_uppercase() {
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

fn format_template(pattern: &str, args: &[&str]) -> String {
    let mut out = String::with_capacity(pattern.len());
    let mut arg_idx = 0;
    let bytes = pattern.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 1 < bytes.len() && bytes[i + 1] == b's' && arg_idx < args.len() {
            out.push_str(args[arg_idx]);
            arg_idx += 1;
            i += 2;
        } else {
            let ch = pattern[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

const STOCK_MODIFIERS: &[&str] = &[
    "pre-line", "line", "syl", "furi", "char", "all", "repeat", "loop", "notext", "keeptags",
    "noblank", "multi", "fx", "fxgroup",
];

const KARAOK_MODIFIERS: &[&str] = &[
    "line", "lword", "lsyl", "lchar", "word", "syl", "furi", "char", "furichar", "all", "repeat",
    "loop", "notext", "keeptags", "noblank", "multi", "fx", "fxgroup", "style",
];

fn reserved(mode: Mode, id: &str) -> bool {
    match mode {
        Mode::KaraOK => KARAOK_MODIFIERS.contains(&id),
        Mode::Stock => STOCK_MODIFIERS.contains(&id),
    }
}

fn line_class(mode: Mode, m: &str) -> Option<(bool, Unit)> {
    match m {
        "lsyl" => Some((false, Unit::Syl)),
        "lword" => Some((false, Unit::Word)),
        "lchar" => Some((false, Unit::Char)),
        "line" => Some(if mode == Mode::KaraOK {
            (true, Unit::None)
        } else {
            (false, Unit::Syl)
        }),
        "pre-line" if mode == Mode::Stock => Some((true, Unit::None)),
        _ => None,
    }
}

fn unit_class(mode: Mode, m: &str) -> bool {
    matches!(m, "syl" | "furi" | "word" | "furichar") || (m == "char" && mode == Mode::KaraOK)
}

fn unit_name(unit: Unit) -> &'static str {
    match unit {
        Unit::Word => "lword",
        Unit::Char => "lchar",
        Unit::None | Unit::Syl => "lsyl",
    }
}

fn next_variable(s: &str, from: usize) -> Option<(usize, usize)> {
    let bytes = s.as_bytes();
    let mut i = from;
    while i + 1 < bytes.len() {
        if bytes[i] == b'$' && is_variable_char(bytes[i + 1]) {
            let mut end = i + 1;
            while end < bytes.len() && is_variable_char(bytes[end]) {
                end += 1;
            }
            return Some((i, end));
        }
        i += 1;
    }
    None
}

fn mentions(text: &str, name: &str) -> bool {
    let bytes = text.as_bytes();
    let mut start = 0;
    while let Some(rel) = text[start..].find(name) {
        let at = start + rel;
        let after = at + name.len();
        if after == bytes.len() || !is_identifier_char(bytes[after]) {
            return true;
        }
        start = at + 1;
    }
    false
}

fn karaok_only(effect: &str, text: &str) -> bool {
    let (head, mods) = headtail(effect);
    let fx = lower(head);
    if fx != "template" && fx != "code" {
        return false;
    }
    let mut rest = mods;
    while !rest.empty_str() {
        let (word, tail) = headtail(rest);
        rest = tail;
        let m = lower(word);
        let is_karaok_word = if fx == "template" {
            matches!(m.as_str(), "lsyl" | "lword" | "lchar" | "furichar" | "word")
        } else {
            matches!(m.as_str(), "word" | "char" | "furichar")
        };
        if is_karaok_word {
            return true;
        }
    }
    if text.contains("k_retime(") {
        return true;
    }
    for name in ["tenv.word", "tenv.char", "tenv.syll", "tenv.basechar"] {
        if mentions(text, name) {
            return true;
        }
    }
    if fx == "template" {
        let mut from = 0;
        while let Some((at, end)) = next_variable(text, from) {
            let name = lower(&text[at + 1..end]);
            if matches!(name.as_str(), "ci" | "slen" | "llen" | "len") {
                return true;
            }
            from = end;
        }
    }
    false
}

trait StrExt {
    fn empty_str(&self) -> bool;
}

impl StrExt for str {
    fn empty_str(&self) -> bool {
        self.is_empty()
    }
}

pub fn mode_of_line(mut value: &str) -> Option<Mode> {
    let bytes = value.as_bytes();
    let mut start = 0;
    while start < bytes.len() && is_space(bytes[start]) {
        start += 1;
    }
    let mut end = bytes.len();
    while end > start && is_space(bytes[end - 1]) {
        end -= 1;
    }
    value = &value[start..end];
    let folded = lower(value);
    if folded == lower(MODE_KARAOK) {
        Some(Mode::KaraOK)
    } else if folded == lower(MODE_STOCK) {
        Some(Mode::Stock)
    } else {
        None
    }
}

pub fn mode_of(mode_line: Option<&str>, subs: &[SubsEntry]) -> Mode {
    if let Some(set) = mode_line.and_then(mode_of_line) {
        return set;
    }
    for entry in subs {
        if entry.dialogue && entry.comment && karaok_only(&entry.effect, &entry.text) {
            return Mode::KaraOK;
        }
    }
    Mode::Stock
}

pub fn decided_mode(document: &SubtitleDocument) -> Option<Mode> {
    let mode_line = document.script_info(MODE_KEY.as_bytes());
    if let Some(bytes) = mode_line
        && let Ok(text) = std::str::from_utf8(bytes)
        && let Some(mode) = mode_of_line(text)
    {
        return Some(mode);
    }
    let mut decided = mode_line.is_some();
    let mut karaok = false;
    for line in document.lines() {
        if !line.comment {
            continue;
        }
        decided = decided || template_kind_of(line).is_some();
        if let (Ok(effect), Ok(text)) = (
            std::str::from_utf8(&line.effect),
            std::str::from_utf8(&line.text),
        ) {
            karaok = karaok || karaok_only(effect, text);
        }
        if decided && karaok {
            return Some(Mode::KaraOK);
        }
    }
    if !decided {
        None
    } else if karaok {
        Some(Mode::KaraOK)
    } else {
        Some(Mode::Stock)
    }
}

pub fn document_mode(document: &SubtitleDocument, without_templates: Mode) -> Mode {
    decided_mode(document).unwrap_or(without_templates)
}

pub fn session_document_mode(session: &DocumentSession) -> Mode {
    document_mode(
        session.document(),
        if session.is_new_document() {
            Mode::KaraOK
        } else {
            Mode::Stock
        },
    )
}

fn effect_words(effect: &str) -> Vec<&str> {
    let bytes = effect.as_bytes();
    let mut words = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        while at < bytes.len() && is_space(bytes[at]) {
            at += 1;
        }
        let from = at;
        while at < bytes.len() && !is_space(bytes[at]) {
            at += 1;
        }
        if at > from {
            words.push(&effect[from..at]);
        }
    }
    words
}

pub fn karaok_effect(stock_effect_text: &str) -> String {
    let words = effect_words(stock_effect_text);
    if words.is_empty() || lower(words[0]) != "template" {
        return stock_effect_text.to_owned();
    }
    let has_char = words.iter().any(|w| lower(w) == "char");
    let mut out = vec![words[0]];
    let mut char_placed = false;
    for &word in &words[1..] {
        let w = lower(word);
        if w == "pre-line" {
            out.push("line");
        } else if w == "line" {
            out.push("lsyl");
        } else if has_char && (w == "syl" || w == "char") {
            if !char_placed {
                char_placed = true;
                out.push("char");
            }
        } else {
            out.push(word);
        }
    }
    out.join(" ")
}

pub fn stock_effect(karaok_effect_text: &str) -> String {
    let mut words: Vec<String> = effect_words(karaok_effect_text)
        .into_iter()
        .map(ToOwned::to_owned)
        .collect();
    if words.is_empty() || lower(&words[0]) != "template" {
        return karaok_effect_text.to_owned();
    }
    for word in &mut words[1..] {
        let w = lower(word);
        if w == "line" {
            *word = "pre-line".to_owned();
        } else if w == "lsyl" {
            *word = "line".to_owned();
        }
    }
    words.join(" ")
}

struct Builder<F> {
    pool: Vec<Template>,
    once: Vec<usize>,
    line: Vec<usize>,
    named: Vec<usize>,
    syl: Vec<usize>,
    furi: Vec<usize>,
    word: Vec<usize>,
    chr: Vec<usize>,
    furichar: Vec<usize>,
    by_id: BTreeMap<String, usize>,
    problems: Vec<Problem>,
    to_number: F,
    mode: Mode,
}

impl<F: Fn(&str) -> Option<f64>> Builder<F> {
    fn new(to_number: F, mode: Mode) -> Self {
        Self {
            pool: Vec::new(),
            once: Vec::new(),
            line: Vec::new(),
            named: Vec::new(),
            syl: Vec::new(),
            furi: Vec::new(),
            word: Vec::new(),
            chr: Vec::new(),
            furichar: Vec::new(),
            by_id: BTreeMap::new(),
            problems: Vec::new(),
            to_number,
            mode,
        }
    }

    fn alloc(&mut self, template: Template) -> usize {
        let id = self.pool.len();
        self.pool.push(template);
        id
    }

    fn problem(&mut self, level: i32, where_at: &Where, message: String) {
        self.problems.push(Problem {
            level,
            where_at: Some(where_at.clone()),
            at: None,
            message,
        });
    }

    fn push_unit(&mut self, kind: &str, idx: usize) {
        match kind {
            "syl" => self.syl.push(idx),
            "furi" => self.furi.push(idx),
            "word" => self.word.push(idx),
            "furichar" => self.furichar.push(idx),
            _ => self.chr.push(idx),
        }
    }

    fn parse_loops(
        &mut self,
        idx: usize,
        rest: &mut &str,
        entry: &SubsEntry,
        where_at: &Where,
        what: &str,
    ) {
        let (times, after) = headtail(rest);
        if let Some(n) = (self.to_number)(times) {
            self.pool[idx].loops = n;
            *rest = after;
        } else {
            self.problem(
                3,
                where_at,
                format_template(
                    "Failed reading this repeat-count to a number: %s\nIn %s: %s\nEffect field: %s\n",
                    &[times, what, &entry.text, &entry.effect],
                ),
            );
            self.pool[idx].loops = 1.0;
        }
    }

    fn parse_code(&mut self, entry: &SubsEntry, mods: &str, where_at: &Where) {
        let idx = self.alloc(Template {
            code: true,
            text: entry.text.clone(),
            style: Some(entry.style.clone()),
            where_at: Some(where_at.clone()),
            ..Template::default()
        });
        let mut inserted = false;
        let mut rest = mods;
        while !rest.is_empty() {
            let (head, tail) = headtail(rest);
            rest = tail;
            let m = lower(head);
            match m.as_str() {
                "once" => {
                    self.once.push(idx);
                    inserted = true;
                }
                "line" => {
                    self.line.push(idx);
                    inserted = true;
                }
                "syl" | "furi" | "word" | "char" | "furichar" => {
                    self.push_unit(&m, idx);
                    inserted = true;
                }
                "all" => self.pool[idx].style = None,
                "noblank" => self.pool[idx].noblank = true,
                "multi" if self.mode == Mode::KaraOK => self.pool[idx].multi = true,
                "repeat" | "loop" => {
                    self.parse_loops(idx, &mut rest, entry, where_at, "template code line");
                }
                _ => {
                    self.problem(
                        3,
                        where_at,
                        format_template(
                            "Unknown modifier in code template: %s\nIn template code line: %s\nEffect field: %s\n",
                            &[&m, &entry.text, &entry.effect],
                        ),
                    );
                }
            }
        }
        if !inserted {
            self.once.push(idx);
        }
    }

    fn parse_text(&mut self, entry: &SubsEntry, mods: &str, where_at: &Where) {
        let mut idx = self.alloc(Template {
            style: Some(entry.style.clone()),
            layer: entry.layer,
            where_at: Some(where_at.clone()),
            ..Template::default()
        });
        let mut inserted = false;
        let mut klass: Option<String> = None;
        let mut rest = mods;
        while !rest.is_empty() {
            let (head, tail) = headtail(rest);
            rest = tail;
            let m = lower(head);
            let lc = line_class(self.mode, &m);
            if let Some((pre, unit)) = lc
                && !inserted
            {
                let (id_text, after) = headtail(rest);
                let folded_id = lower(id_text);
                let id = if folded_id.is_empty() || reserved(self.mode, &folded_id) {
                    None
                } else {
                    rest = after;
                    Some(folded_id)
                };
                if let Some(id_name) = id {
                    if let Some(&existing) = self.by_id.get(&id_name) {
                        idx = existing;
                    } else {
                        self.pool[idx].id = Some(id_name.clone());
                        self.by_id.insert(id_name, idx);
                        self.named.push(idx);
                    }
                } else {
                    self.line.push(idx);
                }
                inserted = true;
                self.pool[idx].isline = true;
                if pre {
                    self.pool[idx].pre.push_str(&entry.text);
                    if self.pool[idx].pre_where.is_none() {
                        self.pool[idx].pre_where = Some(where_at.clone());
                    }
                    self.pool[idx].pre_parts.push(Part {
                        text: entry.text.clone(),
                        where_at: where_at.clone(),
                    });
                } else if self.pool[idx].unit != Unit::None && self.pool[idx].unit != unit {
                    let current = unit_name(self.pool[idx].unit);
                    self.problem(
                        2,
                        where_at,
                        format_template(
                            "Unable to combine %s class templates with the %s class this template has\n",
                            &[&m, current],
                        ),
                    );
                } else {
                    self.pool[idx].unit = unit;
                    self.pool[idx].text.push_str(&entry.text);
                    if self.pool[idx].text_where.is_none() {
                        self.pool[idx].text_where = Some(where_at.clone());
                    }
                    self.pool[idx].text_parts.push(Part {
                        text: entry.text.clone(),
                        where_at: where_at.clone(),
                    });
                }
            } else if unit_class(self.mode, &m) && !self.pool[idx].isline {
                inserted = true;
                if self.mode == Mode::Stock {
                    self.push_unit(&m, idx);
                } else {
                    match klass.as_deref() {
                        None => {
                            self.push_unit(&m, idx);
                            klass = Some(m);
                        }
                        Some("syl") if m == "char" => {
                            self.syl.retain(|&x| x != idx);
                            self.chr.push(idx);
                            klass = Some(m);
                        }
                        Some(existing) if existing != m && !(existing == "char" && m == "syl") => {
                            let existing_owned = existing.to_owned();
                            self.problem(
                                2,
                                where_at,
                                format_template(
                                    "Unable to combine %s class templates with the %s class this template has\n",
                                    &[&m, &existing_owned],
                                ),
                            );
                        }
                        _ => {}
                    }
                }
            } else if lc.is_some() && inserted {
                self.problem(
                    2,
                    where_at,
                    format_template(
                        "Unable to combine %s class templates with other template classes\n",
                        &[&m],
                    ),
                );
            } else if unit_class(self.mode, &m) && self.pool[idx].isline {
                let msg = if self.mode == Mode::KaraOK {
                    "Unable to combine %s class template lines with line type classes\n"
                } else {
                    "Unable to combine %s class template lines with line or pre-line classes\n"
                };
                self.problem(2, where_at, format_template(msg, &[&m]));
            } else {
                match m.as_str() {
                    "all" => self.pool[idx].style = None,
                    "repeat" | "loop" => {
                        self.parse_loops(idx, &mut rest, entry, where_at, "template line");
                    }
                    "notext" => self.pool[idx].addtext = false,
                    "keeptags" => self.pool[idx].keeptags = true,
                    "multi" => self.pool[idx].multi = true,
                    "char" => self.pool[idx].perchar = true,
                    "noblank" => self.pool[idx].noblank = true,
                    "fx" | "fxgroup" | "style" => {
                        let (name, after) = headtail(rest);
                        let value = if name.is_empty() {
                            let msg = match m.as_str() {
                                "fx" => format_template(
                                    "No fx name following fx modifier\nIn template line: %s\nEffect field: %s\n",
                                    &[&entry.text, &entry.effect],
                                ),
                                "fxgroup" => format_template(
                                    "No fxgroup name following fxgroup modifier\nIn template linee: %s\nEffect field: %s\n",
                                    &[&entry.text, &entry.effect],
                                ),
                                _ => format_template(
                                    "No style matching string following style modifier\nIn template line: %s\nEffect field: %s\n",
                                    &[&entry.text, &entry.effect],
                                ),
                            };
                            self.problem(3, where_at, msg);
                            None
                        } else {
                            rest = after;
                            Some(name.to_owned())
                        };
                        match m.as_str() {
                            "fx" => self.pool[idx].fx = value,
                            "fxgroup" => self.pool[idx].fxgroup = value,
                            _ => self.pool[idx].stylegroup = value,
                        }
                    }
                    _ => {
                        self.problem(
                            3,
                            where_at,
                            format_template(
                                "Unknown modifier in template: %s\nIn template line: %s\nEffect field: %s\n",
                                &[&m, &entry.text, &entry.effect],
                            ),
                        );
                    }
                }
            }
        }
        if !inserted {
            self.syl.push(idx);
        }
        if !self.pool[idx].isline {
            self.pool[idx].text = entry.text.clone();
        }
    }

    fn finish(self) -> (Templates, Vec<Problem>) {
        let rcs: Vec<TemplateRef> = self.pool.into_iter().map(Rc::new).collect();
        let resolve = |ids: &[usize]| -> Vec<TemplateRef> {
            ids.iter().map(|&id| Rc::clone(&rcs[id])).collect()
        };
        let mut line = resolve(&self.line);
        line.extend(resolve(&self.named));
        let templates = Templates {
            once: resolve(&self.once),
            line,
            syl: resolve(&self.syl),
            furi: resolve(&self.furi),
            word: resolve(&self.word),
            chr: resolve(&self.chr),
            furichar: resolve(&self.furichar),
        };
        (templates, self.problems)
    }
}

pub fn parse_templates<F>(subs: &[SubsEntry], keep_fx: bool, to_number: F, mode: Mode) -> Parsed
where
    F: Fn(&str) -> Option<f64>,
{
    let mut builder = Builder::new(to_number, mode);
    let mut removed = Vec::new();
    let mut number = 0i32;

    for (k, entry) in subs.iter().enumerate() {
        let index = (k + 1 - removed.len()) as i32;
        let generated = entry.dialogue && entry.effect == "fx" && !entry.comment;
        if entry.dialogue && (keep_fx || !generated) {
            number += 1;
        }
        if entry.dialogue && entry.comment {
            let (head, mods) = headtail(&entry.effect);
            let fx = lower(head);
            let where_at = Where {
                index,
                number,
                kind: fx.clone(),
                effect: entry.effect.clone(),
                style: entry.style.clone(),
            };
            if fx == "code" {
                builder.parse_code(entry, mods, &where_at);
            } else if fx == "template" {
                builder.parse_text(entry, mods, &where_at);
            }
        } else if generated && !keep_fx {
            removed.push((k + 1) as i32);
        }
    }

    let (templates, problems) = builder.finish();
    Parsed {
        templates,
        removed,
        problems,
    }
}

/// Formats a floating-point number as Lua's `tostring` / C++ `to_chars(..., general, 14)` does.
pub fn number_text(v: f64) -> String {
    if v.is_nan() {
        return "nan".to_owned();
    }
    if v.is_infinite() {
        return if v.is_sign_negative() {
            "-inf".to_owned()
        } else {
            "inf".to_owned()
        };
    }
    if v == 0.0 {
        return if v.is_sign_negative() {
            "-0".to_owned()
        } else {
            "0".to_owned()
        };
    }
    let abs = v.abs();
    let exp = abs.exact_log10().floor() as i32;
    if (-4..14).contains(&exp) {
        let frac_digits = (13 - exp).max(0) as usize;
        let mut s = format!("{v:.frac_digits$}");
        if s.contains('.') {
            while s.ends_with('0') {
                s.pop();
            }
            if s.ends_with('.') {
                s.pop();
            }
        }
        s
    } else {
        let raw = format!("{v:.13e}");
        let (mantissa, exponent) = raw.split_once('e').unwrap();
        let trimmed = mantissa.trim_end_matches('0').trim_end_matches('.');
        let exp_val: i32 = exponent.parse().unwrap_or(0);
        if exp_val < 0 {
            format!("{trimmed}e-{:02}", -exp_val)
        } else {
            format!("{trimmed}e+{exp_val:02}")
        }
    }
}

pub fn value_text(v: &Value) -> String {
    match v {
        Value::Number(d) => number_text(*d),
        Value::Text(s) => s.clone(),
    }
}

fn replace_variables(s: &str, variables: &Variables) -> String {
    let mut out = String::with_capacity(s.len());
    let mut from = 0;
    while let Some((at, end)) = next_variable(s, from) {
        out.push_str(&s[from..at]);
        let name = lower(&s[at + 1..end]);
        match variables.get(&name) {
            Some(value) => out.push_str(&value_text(value)),
            None => {
                out.push('$');
                out.push_str(&name);
            }
        }
        from = end;
    }
    out.push_str(&s[from..]);
    out
}

fn part_where(
    parts: Option<&[Part]>,
    where_at: Option<&Where>,
    pos: usize,
    length: usize,
    convert: &dyn Fn(&str) -> String,
) -> Option<Where> {
    let parts = parts.filter(|p| p.len() >= 2);
    let Some(parts) = parts else {
        return where_at.cloned();
    };
    let mut found: Option<Where> = None;
    let mut at = 0;
    for part in parts {
        at += convert(&part.text).len();
        if found.is_none() && pos <= at {
            found = Some(part.where_at.clone());
        }
    }
    if at != length {
        return where_at.cloned();
    }
    found.or_else(|| where_at.cloned())
}

fn part_at(parts: Option<&[Part]>, pos: usize, length: usize, total: usize) -> Option<At> {
    let parts = parts.filter(|p| p.len() >= 2);
    let Some(parts) = parts else {
        return Some(At { start: pos, length });
    };
    let sum: usize = parts.iter().map(|p| p.text.len()).sum();
    if sum != total {
        return None;
    }
    let mut at = 0;
    for part in parts {
        if pos <= at + part.text.len() {
            if pos + length - 1 > at + part.text.len() {
                return None;
            }
            return Some(At {
                start: pos - at,
                length,
            });
        }
        at += part.text.len();
    }
    None
}

/// The seed of `math.random` for a template's run over a karaoke Line, whose `unit`s are its
/// syllables, words or characters. `block` is the template's seed and id joined by NUL.
pub fn template_random_seed(block: &str, line: &str, unit: u32) -> u64 {
    let mut hasher = Sha256::new();
    hasher.update(block.as_bytes());
    hasher.update([0u8]);
    hasher.update(line.as_bytes());
    if unit > 0 {
        hasher.update([0u8]);
        hasher.update(unit.to_string().as_bytes());
    }
    let digest = hasher.finalize();
    let low = u64::from_le_bytes(digest[..8].try_into().expect("sha256 is 32 bytes"));
    low & ((1 << 53) - 1)
}

/// Whether a problem the templater reported is Lua that failed, not text it left as it is.
pub fn is_lua_failure(message: &str) -> bool {
    [
        "Failed to parse Lua code: ",
        "Runtime error in template code: ",
        "Error parsing expression: ",
        "Runtime error in template expression: ",
    ]
    .iter()
    .any(|start| message.starts_with(start))
}

const TOO_MANY_LINES: &str = "The templates make too many lines; stopped at template ";

/// The error of a run that made more Lines than a file may have.
pub fn too_many_lines_error(template: i32) -> String {
    format!("{TOO_MANY_LINES}{template}")
}

/// The number of the template that [`too_many_lines_error`] in a run's message names.
pub fn too_many_lines_template(message: &str) -> Option<i32> {
    let (_, rest) = message.split_once(TOO_MANY_LINES)?;
    let end = rest.find(|c: char| !c.is_ascii_digit());
    rest[..end.unwrap_or(rest.len())].parse().ok()
}

pub fn run_text_template<E, R>(
    text: &str,
    variables: Option<&Variables>,
    where_at: Option<&Where>,
    parts: Option<&[Part]>,
    mut evaluate: E,
    mut report: R,
) -> String
where
    E: FnMut(&str) -> Evaluated,
    R: FnMut(i32, Option<Where>, Option<At>, String),
{
    let unchanged = |s: &str| s.to_owned();
    let expanded = if let Some(vars) = variables {
        let mut out = String::with_capacity(text.len());
        let mut from = 0;
        while let Some((at, end)) = next_variable(text, from) {
            out.push_str(&text[from..at]);
            let name = lower(&text[at + 1..end]);
            if let Some(value) = vars.get(&name) {
                out.push_str(&value_text(value));
            } else {
                let pos = at + 1;
                report(
                    2,
                    part_where(parts, where_at, pos, text.len(), &unchanged),
                    part_at(parts, pos, name.len() + 1, text.len()),
                    format_template(
                        "Unknown variable name: %s\nIn karaoke template: %s\n",
                        &[&name, text],
                    ),
                );
                out.push('$');
                out.push_str(&name);
            }
            from = end;
        }
        out.push_str(&text[from..]);
        out
    } else {
        text.to_owned()
    };

    let written_at = |pos: usize| -> Option<usize> {
        let Some(vars) = variables else {
            return Some(pos);
        };
        let mut from = 1usize;
        let mut at = 1usize;
        let mut scan = 0usize;
        while let Some((m_at, m_end)) = next_variable(text, scan) {
            let start = m_at + 1;
            let after = m_end + 1;
            if pos < at + start - from {
                return Some(from + pos - at);
            }
            at += start - from;
            let name = lower(&text[m_at + 1..m_end]);
            let value = vars.get(&name);
            let length = value.map_or(m_end - m_at, |v| value_text(v).len());
            if pos < at + length {
                return if value.is_some() {
                    None
                } else {
                    Some(start + pos - at)
                };
            }
            at += length;
            from = after;
            scan = m_end;
        }
        Some(from + pos - at)
    };

    let convert_expanded = |s: &str| match variables {
        Some(vars) => replace_variables(s, vars),
        None => s.to_owned(),
    };

    let mut out = String::with_capacity(expanded.len());
    let bytes = expanded.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let close = if bytes[i] == b'!' {
            expanded[i + 1..].find('!').map(|rel| i + 1 + rel)
        } else {
            None
        };
        let Some(close) = close else {
            let ch = expanded[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
            continue;
        };
        let expression = &expanded[i + 1..close];
        let pos = i + 1;
        let evaluated = evaluate(expression);
        match evaluated.kind {
            EvaluatedKind::Text => out.push_str(&evaluated.text),
            EvaluatedKind::Keep => {
                out.push('!');
                out.push_str(expression);
                out.push('!');
            }
            EvaluatedKind::ParseError | EvaluatedKind::RuntimeError => {
                let at = match (written_at(pos), written_at(pos + expression.len() + 1)) {
                    (Some(open), Some(shut)) => part_at(parts, open, shut - open + 1, text.len()),
                    _ => None,
                };
                let pattern = if evaluated.kind == EvaluatedKind::ParseError {
                    "Error parsing expression: %s\nExpression producing error: %s\nTemplate with expression: %s\n"
                } else {
                    "Runtime error in template expression: %s\nExpression producing error: %s\nTemplate with expression: %s\n"
                };
                report(
                    2,
                    part_where(parts, where_at, pos, expanded.len(), &convert_expanded),
                    at,
                    format_template(pattern, &[&evaluated.text, expression, text]),
                );
                out.push('!');
                out.push_str(expression);
                out.push('!');
            }
        }
        i = close + 1;
    }
    out
}
