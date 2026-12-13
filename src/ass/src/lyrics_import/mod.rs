mod krc;
mod lrc;
mod ttml;
mod xml;

use crate::reader::{Loaded, load_ass};
use crate::text::{is_space, trim, trim_right, valid_utf8};
use crate::writer::ass_time_text;

pub const MAX_TTML_DEPTH: usize = 64;
pub const MAX_LYRICS_FILE_SIZE: usize = 1 << 20;
pub const TTML_BYTES_PER_NODE: usize = 8;
pub const MAX_LYRICS_GROWTH: usize = 16;

pub(crate) const MAX_LYRICS_LINES: usize = 10_000;
pub(crate) const LATEST_LYRICS_TIME: i64 = 360_000_000;

/// Failure category returned when importing LRC, TTML, KRC, or QRC lyrics fails.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LyricsProblemKind {
    NotUtf8,
    UnreadableTime,
    TimeGoesBack,
    EndBeforeBegin,
    MissingTime,
    RepeatedWordLine,
    NotWellFormed,
    NotTtml,
    TooDeep,
    TooLarge,
    NoLyrics,
    OutsideParent,
    Encrypted,
}

/// Detailed lyrics import failure with 1-based line number (0 if not tied to a line) and excerpt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LyricsProblem {
    pub kind: LyricsProblemKind,
    pub line: usize,
    pub excerpt: Vec<u8>,
}

impl LyricsProblem {
    pub fn new(kind: LyricsProblemKind, line: usize, excerpt: impl Into<Vec<u8>>) -> Self {
        Self {
            kind,
            line,
            excerpt: excerpt.into(),
        }
    }
}

impl Default for LyricsProblem {
    fn default() -> Self {
        Self {
            kind: LyricsProblemKind::NoLyrics,
            line: 0,
            excerpt: Vec::new(),
        }
    }
}

/// Supported lyrics file formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LyricsFormat {
    Lrc,
    Ttml,
    Krc,
    Qrc,
}

/// Controls how open-ended lines or trailing words determine their end timestamp.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LyricsOptions {
    pub gap: Option<i64>,
    pub last_line: i64,
}

impl Default for LyricsOptions {
    fn default() -> Self {
        Self {
            gap: None,
            last_line: 5_000,
        }
    }
}

/// Metadata summary produced alongside an imported ASS document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LyricsFacts {
    pub format: LyricsFormat,
    pub word_timed: bool,
    pub lines: usize,
    pub title: Vec<u8>,
    pub artist: Vec<u8>,
    pub offset: i64,
}

/// Imported ASS document plus summary facts.
#[derive(Debug, Clone)]
pub struct ImportedLyrics {
    pub load: Loaded,
    pub facts: LyricsFacts,
}

/// Text encoding detected from BOM or UTF-8 validation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LyricsEncoding {
    Utf8,
    Utf16Le,
    Utf16Be,
    Gb18030,
    Big5,
    ShiftJis,
    EucKr,
}

#[derive(Debug, Clone)]
pub(crate) struct LyricWord {
    pub begin: i64,
    pub end: i64,
    pub text: Vec<u8>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct LyricLine {
    pub start: i64,
    pub end: i64,
    pub words: Vec<LyricWord>,
    pub text: Vec<u8>,
    pub actor: Vec<u8>,
}

pub(crate) struct LyricSheet {
    pub format: LyricsFormat,
    pub title: Option<Vec<u8>>,
    pub artist: Vec<u8>,
    pub offset: i64,
    pub lines: Vec<LyricLine>,
    pub budget: usize,
    pub spent: usize,
}

impl LyricSheet {
    pub fn new(format: LyricsFormat, budget: usize) -> Self {
        Self {
            format,
            title: None,
            artist: Vec::new(),
            offset: 0,
            lines: Vec::new(),
            budget,
            spent: 0,
        }
    }
}

pub(crate) const fn lyrics_budget(file_size: usize) -> usize {
    MAX_LYRICS_GROWTH * file_size + (1 << 20)
}

pub(crate) fn spend(
    sheet: &mut LyricSheet,
    text_bytes: usize,
    actor_bytes: usize,
    words: usize,
) -> bool {
    sheet.spent = sheet
        .spent
        .saturating_add(text_bytes)
        .saturating_add(actor_bytes)
        .saturating_add(words.saturating_mul(16))
        .saturating_add(64);
    sheet.spent <= sheet.budget && sheet.lines.len() < MAX_LYRICS_LINES
}

pub(crate) fn clamped_number(digits: &[u8]) -> i64 {
    let mut n: i64 = 0;
    for &c in digits {
        n = (n.saturating_mul(10).saturating_add(i64::from(c - b'0'))).min(1_000_000_000_000);
    }
    n
}

pub(crate) fn line_at(text: &[u8], from: usize) -> (usize, usize) {
    let end = text[from..]
        .iter()
        .position(|&b| b == b'\r' || b == b'\n')
        .map_or(text.len(), |rel| from + rel);
    let crlf = end + 1 < text.len() && text[end] == b'\r' && text[end + 1] == b'\n';
    (end, end + if crlf { 2 } else { 1 })
}

pub(crate) fn open_end(begin: i64, next: Option<i64>, options: LyricsOptions) -> i64 {
    match next {
        None => begin
            .saturating_add(options.last_line.max(0))
            .min(LATEST_LYRICS_TIME),
        Some(next_time) => {
            let gapped = next_time.saturating_sub(options.gap.unwrap_or(0).max(0));
            let target = if gapped > begin { gapped } else { next_time };
            target.max(begin)
        }
    }
}

fn centiseconds(ms: i64) -> i64 {
    (ms + 5) / 10
}

fn field(text: &[u8], name: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    for &c in text {
        if c != b',' || !name {
            out.push(if c < 0x20 { b' ' } else { c });
        }
    }
    let trimmed = trim(&out).to_vec();
    if name && trimmed.starts_with(b"[") {
        let mut prefixed = Vec::with_capacity(3 + trimmed.len());
        prefixed.extend_from_slice("\u{2060}".as_bytes());
        prefixed.extend_from_slice(&trimmed);
        prefixed
    } else {
        trimmed
    }
}

pub(crate) fn title_field(text: &[u8]) -> Vec<u8> {
    let mut words = Vec::with_capacity(text.len());
    for &c in text {
        if !is_space(c) || (!words.is_empty() && words.last() != Some(&b' ')) {
            words.push(if is_space(c) { b' ' } else { c });
        }
    }
    field(&words, false)
}

pub(crate) fn literal_text(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    for (i, &c) in text.iter().enumerate() {
        if c == b'{' {
            out.extend_from_slice("\u{FF5B}".as_bytes());
        } else if c == b'}' {
            out.extend_from_slice("\u{FF5D}".as_bytes());
        } else {
            out.push(c);
            if c == b'\\' && (i + 1 == text.len() || matches!(text[i + 1], b'N' | b'n' | b'h')) {
                out.extend_from_slice("\u{2060}".as_bytes());
            }
        }
    }
    out
}

pub(crate) fn karaoke_text(line: &mut LyricLine) -> Vec<u8> {
    let start = centiseconds(line.start);
    let mut end = centiseconds(line.end);
    let mut cursor = start;
    let mut text = Vec::new();
    let mut syllable = |length: i64, words: &[u8]| {
        text.extend_from_slice(b"{\\k");
        text.extend_from_slice(length.to_string().as_bytes());
        text.push(b'}');
        text.extend_from_slice(words);
    };
    for i in 0..line.words.len() {
        let word_begin = centiseconds(line.words[i].begin);
        let begin = word_begin.max(cursor);
        let mut stop = centiseconds(line.words[i].end);
        if i + 1 < line.words.len() {
            stop = stop.min(centiseconds(line.words[i + 1].begin));
        }
        stop = stop.max(begin);
        if begin > cursor {
            syllable(begin - cursor, b"");
        }
        let words = if i + 1 == line.words.len() {
            trim_right(&line.words[i].text)
        } else {
            &line.words[i].text
        };
        syllable(stop - begin, words);
        cursor = stop;
    }
    if end > cursor {
        syllable(end - cursor, b"");
    } else {
        end = cursor;
    }
    line.start = start * 10;
    line.end = end * 10;
    text
}

pub(crate) fn lyrics_document(mut sheet: LyricSheet) -> ImportedLyrics {
    let title = sheet.title.as_deref().map(title_field).unwrap_or_default();
    let artist = title_field(&sheet.artist);
    let word_timed = sheet.lines.iter().any(|l| !l.words.is_empty());
    let facts = LyricsFacts {
        format: sheet.format,
        word_timed,
        lines: sheet.lines.len(),
        title: title.clone(),
        artist,
        offset: sheet.offset,
    };
    let header_title: &[u8] = if title.is_empty() {
        b"HikariSub Ass File"
    } else {
        &title
    };
    let mut script = Vec::with_capacity(512 + sheet.lines.len() * 64);
    script.extend_from_slice(b"[Script Info]\r\nTitle: ");
    script.extend_from_slice(header_title);
    script.extend_from_slice(
        concat!(
            "\r\nPlayResX: 1280\r\n",
            "PlayResY: 720\r\n",
            "ScaledBorderAndShadow: yes\r\n",
            "WrapStyle: 0\r\n",
            "ScriptType: v4.00+\r\n",
            "Last Style Storage: Default\r\n",
            "YCbCr Matrix: TV.601\r\n",
            "\r\n",
            "[V4+ Styles]\r\n",
            "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, ",
            "Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, ",
            "MarginL, MarginR, MarginV, Encoding\r\n",
            "Style: Default,Garamond,40,&H00FFFFFF,&H00000000,&H00FF0000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,20,20,20,1\r\n",
            "\r\n",
            "[Events]\r\n",
            "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\r\n",
        )
        .as_bytes(),
    );
    for line in &mut sheet.lines {
        let text = if line.words.is_empty() {
            field(&line.text, false)
        } else {
            let k = karaoke_text(line);
            field(&k, false)
        };
        script.extend_from_slice(b"Dialogue: 0,");
        script.extend_from_slice(ass_time_text(line.start).as_bytes());
        script.push(b',');
        script.extend_from_slice(ass_time_text(line.end).as_bytes());
        script.extend_from_slice(b",Default,");
        script.extend_from_slice(&field(&line.actor, true));
        script.extend_from_slice(b",0,0,0,,");
        script.extend_from_slice(&text);
        script.extend_from_slice(b"\r\n");
    }
    sheet.lines.clear();
    ImportedLyrics {
        load: load_ass(&script),
        facts,
    }
}

/// Returns whether `extension` (lowercase, without dot) is a supported lyrics extension.
pub fn is_lyrics_extension(extension: &str) -> bool {
    lyrics_format_of(extension).is_some()
}

/// Maps a lowercase extension (`"lrc"`, `"ttml"`, `"krc"`, `"qrc"`) to its [`LyricsFormat`].
pub fn lyrics_format_of(extension: &str) -> Option<LyricsFormat> {
    match extension {
        "lrc" => Some(LyricsFormat::Lrc),
        "ttml" => Some(LyricsFormat::Ttml),
        "krc" => Some(LyricsFormat::Krc),
        "qrc" => Some(LyricsFormat::Qrc),
        _ => None,
    }
}

/// Detects an evident BOM encoding or valid UTF-8 from raw bytes.
pub fn evident_lyrics_encoding(bytes: &[u8]) -> Option<LyricsEncoding> {
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return Some(LyricsEncoding::Utf8);
    }
    if bytes.starts_with(&[0xFF, 0xFE]) {
        return Some(LyricsEncoding::Utf16Le);
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        return Some(LyricsEncoding::Utf16Be);
    }
    if valid_utf8(bytes) {
        return Some(LyricsEncoding::Utf8);
    }
    None
}

/// Recognises vendor-encrypted Kugou KRC or QQ Music QRC payloads that HikariSub refuses to decrypt.
pub fn lyrics_encrypted(bytes: &[u8], format: LyricsFormat) -> bool {
    if !matches!(format, LyricsFormat::Krc | LyricsFormat::Qrc) {
        return false;
    }
    if bytes.starts_with(b"krc1") || bytes.starts_with(&[0x98, 0x25, 0xB0, 0xAC]) {
        return true;
    }
    if bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]) {
        return false;
    }
    let hex = bytes.iter().take_while(|&&b| b.is_ascii_hexdigit()).count();
    if hex >= 32 && bytes[hex..].iter().all(|&b| is_space(b)) {
        return true;
    }
    bytes.contains(&0)
}

/// Imports UTF-8 lyrics bytes in `format` with `options`.
pub fn read_lyrics(
    bytes: &[u8],
    format: LyricsFormat,
    options: LyricsOptions,
) -> Result<ImportedLyrics, LyricsProblem> {
    match format {
        LyricsFormat::Lrc => lrc::read_lrc(bytes, options),
        LyricsFormat::Ttml => ttml::read_ttml(bytes),
        LyricsFormat::Krc => krc::read_krc(bytes),
        LyricsFormat::Qrc => krc::read_qrc(bytes),
    }
}

/// Imports UTF-8 LRC lyrics with default options.
pub fn import_lrc(bytes: &[u8]) -> Result<Loaded, LyricsProblem> {
    read_lyrics(bytes, LyricsFormat::Lrc, LyricsOptions::default()).map(|l| l.load)
}

/// Imports UTF-8 TTML lyrics.
pub fn import_ttml(bytes: &[u8]) -> Result<Loaded, LyricsProblem> {
    read_lyrics(bytes, LyricsFormat::Ttml, LyricsOptions::default()).map(|l| l.load)
}

/// Imports lyrics bytes by extension, refusing encrypted KRC/QRC payloads.
pub fn import_lyrics(bytes: &[u8], extension: &str) -> Result<Loaded, LyricsProblem> {
    let Some(format) = lyrics_format_of(extension) else {
        return Err(LyricsProblem::new(LyricsProblemKind::NoLyrics, 0, []));
    };
    if lyrics_encrypted(bytes, format) {
        return Err(LyricsProblem::new(LyricsProblemKind::Encrypted, 0, []));
    }
    read_lyrics(bytes, format, LyricsOptions::default()).map(|l| l.load)
}
