use std::collections::HashMap;
use std::ops::Range;

pub type TextsKey = Vec<u64>;
pub type NamesProvider = Box<dyn Fn() -> Vec<String> + Send + Sync>;
pub type TextsProvider = Box<dyn Fn() -> Vec<String> + Send + Sync>;
pub type TextsKeyProvider = Box<dyn Fn() -> TextsKey + Send + Sync>;

const TEXT_PLACEHOLDER: &str = "\u{2039}text\u{203A}";
const FONT_PLACEHOLDER: &str = "\u{2039}font\u{203A}";
const FOLDER_PLACEHOLDER: &str = "\u{2039}folder\u{203A}";
const TOKEN_PLACEHOLDER: &str = "\u{2039}token\u{203A}";

const ACCOUNT_TOKEN_PREFIXES: [&[u8]; 4] = [b"hka_", b"hkr_", b"ghu_", b"ghr_"];

const KNOWN_EXTENSIONS: &[&str] = &[
    "7z",
    "aac",
    "ac3",
    "aegisub",
    "ass",
    "avi",
    "avs",
    "bmp",
    "cfg",
    "dts",
    "eac3",
    "flac",
    "flv",
    "gif",
    "hikarisub",
    "hss",
    "idx",
    "ini",
    "jpeg",
    "jpg",
    "json",
    "kf",
    "log",
    "lua",
    "m2ts",
    "m4a",
    "m4v",
    "md",
    "mka",
    "mkv",
    "moon",
    "mov",
    "mp3",
    "mp4",
    "mpeg",
    "mpg",
    "mts",
    "oga",
    "ogg",
    "ogm",
    "ogv",
    "opus",
    "otf",
    "pdf",
    "pfb",
    "png",
    "qp",
    "rar",
    "sbv",
    "smi",
    "srt",
    "ssa",
    "sub",
    "sup",
    "ts",
    "ttc",
    "ttf",
    "ttml",
    "txt",
    "vob",
    "vpy",
    "vtt",
    "w64",
    "wav",
    "webm",
    "webp",
    "wma",
    "wmv",
    "woff",
    "woff2",
    "wwxd",
    "xml",
    "xvid",
    "y4m",
    "zip",
];

const QUOTE_PAIRS: [(char, char); 7] = [
    ('\u{201C}', '\u{201D}'),
    ('"', '"'),
    ('\u{2018}', '\u{2019}'),
    ('\u{00AB}', '\u{00BB}'),
    ('\u{300C}', '\u{300D}'),
    ('\u{300E}', '\u{300F}'),
    ('\'', '\''),
];

fn is_known_extension(ext: &str) -> bool {
    if ext.is_empty() || ext.len() > 10 || !ext.is_ascii() {
        return false;
    }
    let mut lower = [0u8; 10];
    for (dst, &src) in lower.iter_mut().zip(ext.as_bytes()) {
        *dst = src.to_ascii_lowercase();
    }
    let key = std::str::from_utf8(&lower[..ext.len()]).unwrap_or("");
    KNOWN_EXTENSIONS.binary_search(&key).is_ok()
}

fn is_plain_ext(ext: &str) -> bool {
    !ext.is_empty()
        && ext.len() <= 10
        && ext
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'+' | b'-'))
}

fn file_name_of(path: &str) -> &str {
    match path.rfind(['/', '\\']) {
        Some(pos) => &path[pos + 1..],
        None => path,
    }
}

fn is_placeholder_only(s: &str) -> bool {
    if let Some(inner) = s
        .strip_prefix('\u{2039}')
        .and_then(|r| r.strip_suffix('\u{203A}'))
    {
        return !inner.is_empty() && inner.bytes().all(|b| b.is_ascii_lowercase());
    }
    if let Some(rest) = s.strip_prefix("file") {
        let digits_end = rest.bytes().take_while(|b| b.is_ascii_digit()).count();
        if digits_end == 0 {
            return false;
        }
        let tail = &rest[digits_end..];
        if tail.is_empty() {
            return true;
        }
        if let Some(ext) = tail.strip_prefix('.') {
            return !ext.is_empty()
                && ext
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
        }
    }
    false
}

fn is_file_placeholder_prefix(s: &str) -> bool {
    let Some(rest) = s.strip_prefix("file") else {
        return false;
    };
    let digits = rest.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digits == 0 {
        return false;
    }
    let Some(ext_tail) = rest[digits..].strip_prefix('.') else {
        return false;
    };
    !ext_tail.is_empty() && ext_tail.split('.').all(is_known_extension)
}

fn is_font_prefix(before: &str) -> bool {
    let trimmed = before.trim_end();
    let bytes = trimmed.as_bytes();
    let lower_end = if bytes.len() >= 5 && bytes[bytes.len() - 5..].eq_ignore_ascii_case(b"fonts") {
        Some(bytes.len() - 5)
    } else if bytes.len() >= 4 && bytes[bytes.len() - 4..].eq_ignore_ascii_case(b"font") {
        Some(bytes.len() - 4)
    } else {
        None
    };
    let Some(start) = lower_end else {
        return false;
    };
    start == 0
        || !trimmed[..start]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_alphanumeric() || c == '_')
}

fn is_path_delimiter(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            '"' | '\u{201C}' | '\u{201D}' | '\u{00AB}' | '\u{00BB}' | '<' | '>' | '|'
        )
}

fn lowercase_by_char(text: &str) -> String {
    text.chars()
        .flat_map(char::to_lowercase)
        .map(|c| if c == 'ς' { 'σ' } else { c })
        .collect()
}

fn range_before_lowercasing(text: &str, lowered: Range<usize>) -> Range<usize> {
    let mut lowered_at = 0;
    let mut start = 0;
    for (at, c) in text.char_indices() {
        if lowered_at >= lowered.end {
            return start..at;
        }
        if lowered_at <= lowered.start {
            start = at;
        }
        lowered_at += c.to_lowercase().map(char::len_utf8).sum::<usize>();
    }
    start..text.len()
}

fn find_case_insensitive(haystack: &str, needle: &str, from: usize) -> Option<Range<usize>> {
    if needle.is_empty() || from > haystack.len() {
        return None;
    }
    if haystack.is_ascii() && needle.is_ascii() {
        let hb = haystack.as_bytes();
        let nb = needle.as_bytes();
        if nb.len() > hb.len().saturating_sub(from) {
            return None;
        }
        let first_lo = nb[0].to_ascii_lowercase();
        let first_hi = nb[0].to_ascii_uppercase();
        for i in from..=(hb.len() - nb.len()) {
            let b = hb[i];
            if (b == first_lo || b == first_hi) && hb[i..i + nb.len()].eq_ignore_ascii_case(nb) {
                return Some(i..i + nb.len());
            }
        }
        return None;
    }
    let needle_lower = lowercase_by_char(needle);
    let at = lowercase_by_char(&haystack[from..]).find(&needle_lower)?;
    let found = range_before_lowercasing(&haystack[from..], at..at + needle_lower.len());
    Some(from + found.start..from + found.end)
}

/// Privacy scrubber for crash reports and log tails, preserving `qt-final` scrubbing rules.
#[derive(Default)]
pub struct CrashScrubber {
    files: HashMap<String, String>,
    names: Option<NamesProvider>,
    texts: Option<(TextsProvider, TextsKeyProvider)>,
    cached_key: Option<TextsKey>,
    cached_texts: Vec<String>,
    prefix_index: HashMap<[u8; 4], Vec<usize>>,
}

impl CrashScrubber {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_known_names(&mut self, names: NamesProvider) {
        self.names = Some(names);
    }

    pub fn set_known_texts(&mut self, texts: TextsProvider, key: TextsKeyProvider) {
        self.texts = Some((texts, key));
        self.cached_key = None;
        self.cached_texts.clear();
        self.prefix_index.clear();
    }

    pub fn placeholder(&mut self, file_name: &str) -> String {
        let key = file_name.to_lowercase();
        if let Some(existing) = self.files.get(&key) {
            return existing.clone();
        }
        let next_num = self.files.len() + 1;
        let ext = file_name
            .rfind('.')
            .filter(|&dot| dot > 0)
            .map(|dot| file_name[dot + 1..].to_ascii_lowercase())
            .filter(|ext| is_plain_ext(ext));
        let placeholder = match ext {
            Some(ext) => format!("file{next_num}.{ext}"),
            None => format!("file{next_num}"),
        };
        self.files.insert(key, placeholder.clone());
        placeholder
    }

    fn ensure_keyed_index(&mut self) {
        let Some((texts_fn, key_fn)) = &self.texts else {
            return;
        };
        let key = key_fn();
        if self.cached_key.as_ref() == Some(&key) {
            return;
        }
        self.cached_key = Some(key);
        self.cached_texts.clear();
        self.prefix_index.clear();
        let mut texts = texts_fn();
        texts.retain(|t| t.trim().chars().count() >= 4 && t.len() >= 4);
        texts.sort_unstable_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
        texts.dedup();
        self.prefix_index.reserve(texts.len());
        for (idx, text) in texts.iter().enumerate() {
            let b = text.as_bytes();
            let n = b.len();
            let suffix = [b[n - 4], b[n - 3], b[n - 2], b[n - 1]];
            self.prefix_index.entry(suffix).or_default().push(idx);
        }
        self.cached_texts = texts;
    }

    fn scrub_known_texts(&mut self, mut text: String) -> String {
        if text.len() < 4 {
            return text;
        }
        self.ensure_keyed_index();
        if self.prefix_index.is_empty() {
            return text;
        }
        let mut candidates: Vec<usize> = Vec::new();
        let bytes = text.as_bytes();
        for (start, w) in bytes.windows(4).enumerate() {
            let end = start + 4;
            let suffix = [w[0], w[1], w[2], w[3]];
            if let Some(indices) = self.prefix_index.get(&suffix) {
                for &idx in indices {
                    let needle = self.cached_texts[idx].as_bytes();
                    if end >= needle.len() && &bytes[end - needle.len()..end] == needle {
                        candidates.push(idx);
                    }
                }
            }
        }
        candidates.sort_unstable();
        candidates.dedup();
        for idx in candidates {
            let needle = &self.cached_texts[idx];
            if text.contains(needle) {
                text = text.replace(needle, TEXT_PLACEHOLDER);
            }
        }
        text
    }

    fn collect_known_names(&self) -> Vec<String> {
        let Some(names_fn) = &self.names else {
            return Vec::new();
        };
        let mut names: Vec<String> = names_fn()
            .into_iter()
            .map(|n| file_name_of(&n).to_owned())
            .filter(|n| n.chars().count() >= 3)
            .collect();
        names.sort_unstable_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
        names.dedup();
        names
    }

    fn scrub_after_known_texts(&mut self, mut text: String, known_names: &[String]) -> String {
        text = scrub_account_tokens(text);
        text = strip_file_urls(text);
        text = self.scrub_paths(text);
        for name in known_names {
            let mut from = 0;
            while let Some(found) = find_case_insensitive(&text, name, from) {
                let ph = self.placeholder(name);
                from = found.start + ph.len();
                text.replace_range(found, &ph);
            }
        }
        text = self.scrub_bare_files(text);
        scrub_quotes(text)
    }

    /// Scrubs several fields together, querying the name provider once for the batch.
    pub fn scrub_batch<const N: usize>(&mut self, inputs: [&str; N]) -> [String; N] {
        let mut texts = inputs.map(|input| self.scrub_known_texts(input.to_owned()));
        let names = self.collect_known_names();
        for item in &mut texts {
            if item.is_empty() {
                continue;
            }
            let owned = std::mem::take(item);
            *item = self.scrub_after_known_texts(owned, &names);
        }
        texts
    }

    pub fn scrub(&mut self, input: &str) -> String {
        let text = self.scrub_known_texts(input.to_owned());
        let names = self.collect_known_names();
        self.scrub_after_known_texts(text, &names)
    }

    fn scrub_paths(&mut self, input: String) -> String {
        if !input.contains('/') && !input.contains('\\') {
            return input;
        }
        let mut out = String::with_capacity(input.len());
        let bytes = input.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            if let Some((path_end, is_file)) = match_path_at(&input, i) {
                let token = &input[i..path_end];
                if is_file {
                    let ph = self.placeholder(file_name_of(token));
                    out.push_str(&ph);
                } else {
                    out.push_str(FOLDER_PLACEHOLDER);
                }
                i = path_end;
                continue;
            }
            let ch = input[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
        out
    }

    fn scrub_bare_files(&mut self, input: String) -> String {
        if !input.contains('.') {
            return input;
        }
        let mut out: Option<String> = None;
        let mut copied_until = 0;
        let mut scan_floor = 0;
        let mut scan = 0;
        while let Some(rel_dot) = input[scan..].find('.') {
            let dot_pos = scan + rel_dot;
            let after = &input[dot_pos + 1..];
            let ext_len = after
                .bytes()
                .take_while(|b| b.is_ascii_alphanumeric())
                .count();
            let is_ext = ext_len > 0
                && is_known_extension(&after[..ext_len])
                && !after[ext_len..]
                    .chars()
                    .next()
                    .is_some_and(char::is_alphanumeric);
            if !is_ext {
                scan = dot_pos + 1;
                continue;
            }
            let ext_end = extend_chained_extensions(&input, dot_pos + 1 + ext_len);
            let word_start = find_bare_word_start(&input, scan_floor, dot_pos);
            if word_start == dot_pos {
                scan_floor = ext_end;
                scan = ext_end;
                continue;
            }
            let word = &input[word_start..ext_end];
            if is_placeholder_only(word) || is_file_placeholder_prefix(word) {
                scan_floor = ext_end;
                scan = ext_end;
                continue;
            }

            let file_start = find_bare_filename_start(&input, scan_floor, word_start);
            let token = &input[file_start..ext_end];
            let ph = self.placeholder(token);
            let buf = out.get_or_insert_with(|| String::with_capacity(input.len()));
            buf.push_str(&input[copied_until..file_start]);
            buf.push_str(&ph);
            copied_until = ext_end;
            scan_floor = ext_end;
            scan = ext_end;
        }
        match out {
            Some(mut buf) => {
                buf.push_str(&input[copied_until..]);
                buf
            }
            None => input,
        }
    }
}

fn strip_file_urls(input: String) -> String {
    if !input.contains(':') {
        return input;
    }
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < input.len() {
        if input
            .as_bytes()
            .get(i..i + 5)
            .is_some_and(|s| s.eq_ignore_ascii_case(b"file:"))
        {
            let mut j = i + 5;
            while j < input.len() && input.as_bytes()[j] == b'/' {
                j += 1;
            }
            let after = &input[j..];
            let is_drive = after.len() >= 2
                && after.as_bytes()[0].is_ascii_alphabetic()
                && after.as_bytes()[1] == b':';
            if is_drive || j > i + 5 {
                out.push('/');
                i = j;
                continue;
            }
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn is_path_line_stop(c: char) -> bool {
    matches!(
        c,
        '\n' | '\r'
            | '\t'
            | '"'
            | '\u{201C}'
            | '\u{201D}'
            | '\u{00AB}'
            | '\u{00BB}'
            | '<'
            | '>'
            | '|'
    )
}

fn match_path_at(text: &str, i: usize) -> Option<(usize, bool)> {
    let bytes = text.as_bytes();
    let prev = if i == 0 {
        None
    } else {
        text[..i].chars().next_back()
    };
    let starts_drive = i + 2 < bytes.len()
        && bytes[i].is_ascii_alphabetic()
        && bytes[i + 1] == b':'
        && (bytes[i + 2] == b'/' || bytes[i + 2] == b'\\')
        && !prev.is_some_and(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '\\' | '/'));
    let starts_unc = i + 2 < bytes.len()
        && bytes[i] == b'\\'
        && bytes[i + 1] == b'\\'
        && !bytes[i + 2].is_ascii_whitespace()
        && bytes[i + 2] != b'\\';
    let starts_tilde = i + 2 < bytes.len()
        && bytes[i] == b'~'
        && bytes[i + 1] == b'/'
        && !bytes[i + 2].is_ascii_whitespace()
        && !prev.is_some_and(|c| {
            c.is_alphanumeric() || matches!(c, '_' | '.' | ':' | '/' | '~' | '\\')
        });
    let starts_root = i + 1 < bytes.len()
        && bytes[i] == b'/'
        && !bytes[i + 1].is_ascii_whitespace()
        && !prev.is_some_and(|c| {
            c.is_alphanumeric() || matches!(c, '_' | '.' | ':' | '/' | '~' | '\\')
        });

    if !(starts_drive || starts_unc || starts_tilde || starts_root) {
        return None;
    }

    let mut line_end = text.len();
    for (rel, ch) in text[i..].char_indices() {
        if is_path_line_stop(ch) {
            line_end = i + rel;
            break;
        }
    }
    let span = &text[i..line_end];
    for (dot_rel, _) in span.match_indices('.') {
        if dot_rel == 0 {
            continue;
        }
        let after = &span[dot_rel + 1..];
        let ext_len = after
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric())
            .count();
        if ext_len > 0
            && is_known_extension(&after[..ext_len])
            && !after[ext_len..]
                .chars()
                .next()
                .is_some_and(char::is_alphanumeric)
        {
            return Some((i + dot_rel + 1 + ext_len, true));
        }
    }

    let mut end = i;
    for (rel, ch) in text[i..].char_indices() {
        if is_path_delimiter(ch) {
            break;
        }
        end = i + rel + ch.len_utf8();
    }
    if end <= i + 1 {
        return None;
    }
    loop {
        let mut cursor = end;
        while cursor < text.len() && matches!(text.as_bytes()[cursor], b' ' | b'\t') {
            cursor += 1;
        }
        if cursor == end || cursor >= text.len() {
            break;
        }
        let mut seg_end = cursor;
        let mut saw_sep = false;
        for (rel, ch) in text[cursor..].char_indices() {
            if is_path_delimiter(ch) {
                break;
            }
            if ch == '/' || ch == '\\' {
                saw_sep = true;
            }
            seg_end = cursor + rel + ch.len_utf8();
        }
        if saw_sep && seg_end > cursor {
            end = seg_end;
        } else {
            break;
        }
    }
    Some((end, false))
}

const MAX_BARE_FILENAME_BYTES: usize = 256;

const ENGLISH_PROSE_DIRECT: &[&str] = &[
    "after",
    "and",
    "as",
    "at",
    "attach",
    "attached",
    "attaching",
    "because",
    "before",
    "burn",
    "burned",
    "burning",
    "but",
    "by",
    "can't",
    "cannot",
    "check",
    "checked",
    "checking",
    "close",
    "closed",
    "closing",
    "compile",
    "compiled",
    "compiling",
    "convert",
    "converted",
    "converting",
    "copied",
    "copy",
    "copying",
    "could",
    "couldn't",
    "create",
    "created",
    "creating",
    "decode",
    "decoded",
    "decoding",
    "delete",
    "deleted",
    "deleting",
    "detach",
    "detached",
    "discard",
    "discarded",
    "discarding",
    "drop",
    "dropped",
    "dropping",
    "export",
    "exported",
    "exporting",
    "extract",
    "extracted",
    "extracting",
    "failed",
    "find",
    "for",
    "found",
    "from",
    "ignore",
    "ignored",
    "ignoring",
    "import",
    "imported",
    "importing",
    "in",
    "index",
    "indexed",
    "indexing",
    "instead",
    "into",
    "keep",
    "keeping",
    "kept",
    "load",
    "loaded",
    "loading",
    "merge",
    "merged",
    "merging",
    "missing",
    "move",
    "moved",
    "moving",
    "mux",
    "muxed",
    "muxing",
    "not",
    "of",
    "on",
    "onto",
    "open",
    "opened",
    "opening",
    "or",
    "parse",
    "parsed",
    "parsing",
    "read",
    "reading",
    "reload",
    "reloaded",
    "reloading",
    "remove",
    "removed",
    "removing",
    "rename",
    "renamed",
    "renaming",
    "render",
    "rendered",
    "rendering",
    "replace",
    "replaced",
    "replacing",
    "restore",
    "restored",
    "restoring",
    "save",
    "saved",
    "saving",
    "scan",
    "scanned",
    "scanning",
    "skip",
    "skipped",
    "skipping",
    "than",
    "then",
    "to",
    "unable",
    "update",
    "updated",
    "updating",
    "use",
    "used",
    "using",
    "watch",
    "watching",
    "with",
    "without",
    "write",
    "writing",
    "wrote",
];

const ENGLISH_PROSE_TITLE_AMBIGUOUS: &[&str] = &[
    "after", "and", "as", "at", "before", "but", "by", "for", "from", "in", "into", "of", "on",
    "onto", "or", "than", "then", "to", "with", "without",
];

const ENGLISH_PROSE_CONTEXT: &[&str] = &[
    "a",
    "active",
    "all",
    "already",
    "also",
    "an",
    "are",
    "attachment",
    "attachments",
    "audio",
    "backup",
    "be",
    "been",
    "block",
    "blocks",
    "buffer",
    "bytes",
    "cache",
    "called",
    "chapter",
    "chapters",
    "charset",
    "checksum",
    "config",
    "corrupt",
    "current",
    "data",
    "destination",
    "dialog",
    "dialogue",
    "did",
    "directory",
    "dirty",
    "do",
    "document",
    "does",
    "empty",
    "encoding",
    "entries",
    "entry",
    "error",
    "event",
    "events",
    "exist",
    "exists",
    "file",
    "files",
    "folder",
    "font",
    "fonts",
    "format",
    "frame",
    "frames",
    "graph",
    "had",
    "has",
    "have",
    "header",
    "headers",
    "here",
    "if",
    "input",
    "invalid",
    "is",
    "its",
    "keyframe",
    "keyframes",
    "layout",
    "layouts",
    "line",
    "lines",
    "local",
    "log",
    "macro",
    "manifest",
    "match",
    "matches",
    "may",
    "metadata",
    "might",
    "must",
    "named",
    "no",
    "node",
    "nodes",
    "notice",
    "now",
    "options",
    "original",
    "output",
    "packet",
    "packets",
    "panel",
    "path",
    "peaks",
    "plugin",
    "project",
    "remain",
    "remains",
    "remote",
    "report",
    "rule",
    "rules",
    "schema",
    "script",
    "section",
    "sections",
    "settings",
    "should",
    "signature",
    "some",
    "source",
    "stale",
    "stay",
    "stays",
    "still",
    "stream",
    "streams",
    "style",
    "styles",
    "subtitle",
    "subtitles",
    "syntax",
    "tab",
    "tab's",
    "tag",
    "tags",
    "target",
    "that",
    "the",
    "there",
    "this",
    "timecode",
    "timecodes",
    "track",
    "tracks",
    "unexpected",
    "unknown",
    "unsaved",
    "version",
    "video",
    "warning",
    "was",
    "waveform",
    "were",
    "when",
    "while",
    "will",
    "would",
    "your",
];

const THAI_PROSE_PREFIXES: &[&str] = &[
    "กำลังเปิด",
    "กับ",
    "ของ",
    "คัดลอก",
    "จาก",
    "ด้วย",
    "ที่",
    "ทิ้ง",
    "นำเข้า",
    "บันทึก",
    "ปิด",
    "พบ",
    "ย้าย",
    "ยังบันทึก",
    "รีโหลด",
    "ลบ",
    "ส่งออก",
    "สำหรับ",
    "หรือ",
    "อ่าน",
    "เขียน",
    "เป็น",
    "เปิด",
    "เปิดใหม่เป็น",
    "แปลงเป็น",
    "และ",
    "แล้ว",
    "โฟลเดอร์",
    "โดย",
    "โหลด",
    "ใน",
    "ไปที่",
    "ไปยัง",
    "ไฟล์",
    "ไม่พบ",
];

const THAI_PROSE_SUFFIXES: &[&str] = &[
    "กำลังเปิด",
    "เนื่องจาก",
    "บันทึกเป็น",
    "ยังบันทึก",
    "ลงใน",
    "สำหรับ",
    "อยู่ใน",
    "ออกแล้ว",
    "เปิดใหม่เป็น",
    "แปลงเป็น",
    "ไปที่",
    "ไปยัง",
    "ไว้ที่",
    "ไว้ใน",
];

fn is_ascii_word_in(sorted_list: &[&str], word: &str) -> bool {
    if word.is_empty() || word.len() > 24 || !word.is_ascii() {
        return false;
    }
    let mut lower = [0u8; 24];
    for (dst, &src) in lower.iter_mut().zip(word.as_bytes()) {
        *dst = src.to_ascii_lowercase();
    }
    let key = std::str::from_utf8(&lower[..word.len()]).unwrap_or("");
    sorted_list.binary_search(&key).is_ok()
}

fn is_lowercase_ascii(word: &str) -> bool {
    word.bytes().any(|b| b.is_ascii_lowercase()) && !word.bytes().any(|b| b.is_ascii_uppercase())
}

fn is_prose_word_any(word: &str) -> bool {
    is_ascii_word_in(ENGLISH_PROSE_DIRECT, word) || is_ascii_word_in(ENGLISH_PROSE_CONTEXT, word)
}

fn is_log_timestamp(tok: &str) -> bool {
    let b = tok.as_bytes();
    if b.len() < 8 {
        return false;
    }
    let hms = b[0].is_ascii_digit()
        && b[1].is_ascii_digit()
        && b[2] == b':'
        && b[3].is_ascii_digit()
        && b[4].is_ascii_digit()
        && b[5] == b':'
        && b[6].is_ascii_digit()
        && b[7].is_ascii_digit();
    if !hms {
        return false;
    }
    if b.len() == 8 {
        return true;
    }
    matches!(b[8], b'.' | b',') && b.len() > 9 && b[9..].iter().all(u8::is_ascii_digit)
}

fn is_log_severity(tok: &str) -> bool {
    matches!(
        tok.to_ascii_lowercase().as_str(),
        "info" | "warn" | "warning" | "error" | "debug" | "trace" | "notice" | "fatal" | "critical"
    )
}

fn has_opening_single_quote(text: &str, floor: usize, end: usize) -> bool {
    for (rel, ch) in text[floor..end].char_indices() {
        if ch != '\'' {
            continue;
        }
        let pos = floor + rel;
        let prev_alnum = text[..pos]
            .chars()
            .next_back()
            .is_some_and(char::is_alphanumeric);
        if !prev_alnum {
            return true;
        }
    }
    false
}

fn is_bare_hard_delimiter(text: &str, floor: usize, idx: usize, ch: char) -> bool {
    if matches!(
        ch,
        '\n' | '\r'
            | '\t'
            | '"'
            | '\u{201C}'
            | '\u{201D}'
            | '\u{2018}'
            | '\u{2019}'
            | '\u{00AB}'
            | '\u{00BB}'
            | '\u{300C}'
            | '\u{300D}'
            | '\u{300E}'
            | '\u{300F}'
            | '<'
            | '>'
            | '|'
            | '/'
            | '\\'
            | '\u{00B7}'
            | '\u{FF1A}'
    ) {
        return true;
    }
    if ch == '\'' {
        let prev = text[..idx].chars().next_back();
        let next = text[idx + 1..].chars().next();
        if prev.is_some_and(char::is_alphanumeric) && next.is_some_and(char::is_alphanumeric) {
            return false;
        }
        if matches!(prev, Some('s' | 'S'))
            && text[..idx - 1]
                .chars()
                .next_back()
                .is_some_and(char::is_alphanumeric)
            && !has_opening_single_quote(text, floor, idx)
        {
            return false;
        }
        return true;
    }
    if matches!(ch, ':' | ';') {
        return text[idx + 1..]
            .chars()
            .next()
            .is_some_and(char::is_whitespace);
    }
    false
}

fn extend_chained_extensions(text: &str, mut ext_end: usize) -> usize {
    loop {
        if text.as_bytes().get(ext_end) != Some(&b'.') {
            return ext_end;
        }
        let after = &text[ext_end + 1..];
        let ext_len = after
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric())
            .count();
        if ext_len > 0
            && is_known_extension(&after[..ext_len])
            && !after[ext_len..]
                .chars()
                .next()
                .is_some_and(char::is_alphanumeric)
        {
            ext_end += 1 + ext_len;
        } else {
            return ext_end;
        }
    }
}

fn find_bare_word_start(text: &str, floor: usize, dot_pos: usize) -> usize {
    let min_start = ceil_char_boundary(
        text,
        dot_pos.saturating_sub(MAX_BARE_FILENAME_BYTES).max(floor),
    );
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;
    let mut start = dot_pos;
    for (rel, ch) in text[min_start..dot_pos].char_indices().rev() {
        let idx = min_start + rel;
        if ch.is_whitespace() || is_bare_hard_delimiter(text, min_start, idx, ch) {
            break;
        }
        match ch {
            ')' => paren_depth += 1,
            '(' => {
                if paren_depth == 0 {
                    break;
                }
                paren_depth -= 1;
            }
            ']' => bracket_depth += 1,
            '[' => {
                if bracket_depth == 0 {
                    break;
                }
                bracket_depth -= 1;
            }
            _ => {}
        }
        start = idx;
    }
    start
}

fn is_sentence_period_token(tok: &str) -> bool {
    let Some(stem) = tok.strip_suffix('.') else {
        return false;
    };
    stem.len() >= 4
        && stem.bytes().all(|b| b.is_ascii_alphabetic())
        && !matches!(
            stem.to_ascii_lowercase().as_str(),
            "chap" | "part" | "feat" | "prod" | "prof" | "capt" | "pres"
        )
}

fn ceil_char_boundary(text: &str, mut idx: usize) -> usize {
    while idx < text.len() && !text.is_char_boundary(idx) {
        idx += 1;
    }
    idx
}

fn is_thai_prose_boundary(tok: &str) -> bool {
    THAI_PROSE_SUFFIXES
        .iter()
        .any(|suffix| tok.ends_with(suffix))
}

fn consume_prose_prefix(text: &str, slice: &[(usize, usize)]) -> usize {
    let mut consumed = 0usize;
    while consumed < slice.len() {
        let (s, e) = slice[consumed];
        let tok = &text[s..e];
        if THAI_PROSE_PREFIXES.contains(&tok) {
            consumed += 1;
            continue;
        }
        if consumed > 0
            && tok.bytes().all(|b| b.is_ascii_digit())
            && consumed + 1 < slice.len()
            && {
                let next = &text[slice[consumed + 1].0..slice[consumed + 1].1];
                is_lowercase_ascii(next) && is_prose_word_any(next)
            }
        {
            consumed += 1;
            continue;
        }
        if is_ascii_word_in(ENGLISH_PROSE_DIRECT, tok) {
            let ambiguous = is_ascii_word_in(ENGLISH_PROSE_TITLE_AMBIGUOUS, tok);
            if !ambiguous
                || is_lowercase_ascii(tok)
                || (consumed + 1 < slice.len()
                    && is_lowercase_ascii(&text[slice[consumed + 1].0..slice[consumed + 1].1])
                    && is_prose_word_any(&text[slice[consumed + 1].0..slice[consumed + 1].1]))
            {
                consumed += 1;
                continue;
            }
            break;
        }
        if is_ascii_word_in(ENGLISH_PROSE_CONTEXT, tok) {
            let next_is_lower_prose = consumed + 1 < slice.len() && {
                let next = &text[slice[consumed + 1].0..slice[consumed + 1].1];
                is_lowercase_ascii(next) && is_prose_word_any(next)
            };
            if is_lowercase_ascii(tok) || next_is_lower_prose {
                consumed += 1;
                continue;
            }
            break;
        }
        break;
    }
    consumed
}

fn find_bare_filename_start(text: &str, floor: usize, word_start: usize) -> usize {
    let min_start = ceil_char_boundary(
        text,
        word_start
            .saturating_sub(MAX_BARE_FILENAME_BYTES)
            .max(floor),
    );
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;
    let mut hard_start = min_start;
    let mut hit_delimiter = min_start == floor;

    for (rel, ch) in text[min_start..word_start].char_indices().rev() {
        let idx = min_start + rel;
        if is_bare_hard_delimiter(text, min_start, idx, ch) {
            hard_start = idx + ch.len_utf8();
            hit_delimiter = true;
            break;
        }
        match ch {
            ')' => paren_depth += 1,
            '(' => {
                if paren_depth == 0 {
                    hard_start = idx + 1;
                    hit_delimiter = true;
                    break;
                }
                paren_depth -= 1;
            }
            ']' => bracket_depth += 1,
            '[' => {
                if bracket_depth == 0 {
                    hard_start = idx + 1;
                    hit_delimiter = true;
                    break;
                }
                bracket_depth -= 1;
            }
            _ => {}
        }
    }

    if !hit_delimiter
        && hard_start > 0
        && !text[..hard_start]
            .chars()
            .next_back()
            .is_some_and(char::is_whitespace)
    {
        if let Some(ws) = text[hard_start..word_start].find(char::is_whitespace) {
            hard_start += ws;
        } else {
            return word_start;
        }
    }

    let mut tokens: Vec<(usize, usize)> = Vec::new();
    let mut cursor = hard_start;
    while cursor < word_start {
        let rest = &text[cursor..word_start];
        let trimmed = rest.trim_start();
        let ws_len = rest.len() - trimmed.len();
        cursor += ws_len;
        if cursor >= word_start {
            break;
        }
        let tok_len = trimmed.find(char::is_whitespace).unwrap_or(trimmed.len());
        tokens.push((cursor, cursor + tok_len));
        cursor += tok_len;
    }

    if tokens.is_empty() {
        return word_start;
    }

    let mut start_idx = 0usize;
    for (i, &(s, e)) in tokens.iter().enumerate() {
        let tok = &text[s..e];
        if is_placeholder_only(tok)
            || is_file_placeholder_prefix(tok)
            || is_sentence_period_token(tok)
            || is_thai_prose_boundary(tok)
        {
            start_idx = i + 1;
        }
    }
    if start_idx < tokens.len() && text[tokens[start_idx].0..tokens[start_idx].1] == *"," {
        start_idx += 1;
    }
    if start_idx < tokens.len() && is_log_timestamp(&text[tokens[start_idx].0..tokens[start_idx].1])
    {
        start_idx += 1;
        if start_idx < tokens.len()
            && is_log_severity(&text[tokens[start_idx].0..tokens[start_idx].1])
        {
            start_idx += 1;
        }
    }

    let slice = &tokens[start_idx..];
    let mut consumed = consume_prose_prefix(text, slice);
    if consumed == 0 && slice.len() >= 2 {
        let first = &text[slice[0].0..slice[0].1];
        let second = &text[slice[1].0..slice[1].1];
        let first_is_identifier = !first.is_empty()
            && first
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'));
        let second_is_verb_or_status = is_lowercase_ascii(second)
            && ((is_ascii_word_in(ENGLISH_PROSE_DIRECT, second)
                && !is_ascii_word_in(ENGLISH_PROSE_TITLE_AMBIGUOUS, second))
                || matches!(second, "error" | "warning" | "failed"));
        if first_is_identifier && second_is_verb_or_status {
            consumed = 1 + consume_prose_prefix(text, &slice[1..]);
        }
    }

    let final_idx = start_idx + consumed;
    if final_idx >= tokens.len() {
        word_start
    } else {
        let mut pos = tokens[final_idx].0;
        if let Some(after_comma) = text[pos..word_start].strip_prefix(',')
            && after_comma.chars().next().is_some_and(char::is_whitespace)
        {
            pos += 1;
            while let Some(ch) = text[pos..word_start]
                .chars()
                .next()
                .filter(|c| c.is_whitespace())
            {
                pos += ch.len_utf8();
            }
        }
        pos
    }
}

fn scrub_quotes(mut text: String) -> String {
    for (open, close) in QUOTE_PAIRS {
        if !text.contains(open) {
            continue;
        }
        let mut cursor = 0;
        while cursor < text.len() {
            let Some(rel_open) = text[cursor..].find(open) else {
                break;
            };
            let at = cursor + rel_open;
            if open == '\''
                && at > 0
                && text[..at]
                    .chars()
                    .next_back()
                    .is_some_and(char::is_alphanumeric)
            {
                cursor = at + open.len_utf8();
                continue;
            }
            let inner_start = at + open.len_utf8();
            let Some(rel_close) = text[inner_start..].find(close) else {
                break;
            };
            let end = inner_start + rel_close;
            let inner = &text[inner_start..end];
            if inner.is_empty() || is_placeholder_only(inner) {
                cursor = end + close.len_utf8();
                continue;
            }
            let replacement = if is_font_prefix(&text[..at]) {
                FONT_PLACEHOLDER
            } else {
                TEXT_PLACEHOLDER
            };
            text.replace_range(inner_start..end, replacement);
            cursor = inner_start + replacement.len() + close.len_utf8();
        }
    }
    text
}

fn is_token_body_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')
}

fn match_account_token_at(bytes: &[u8], i: usize) -> Option<usize> {
    if i > 0 {
        let prev = bytes[i - 1];
        if prev.is_ascii_alphanumeric() || prev == b'_' {
            return None;
        }
    }
    let rest = bytes.get(i..)?;
    if !ACCOUNT_TOKEN_PREFIXES
        .iter()
        .any(|prefix| rest.starts_with(prefix))
    {
        return None;
    }
    let mut end = i + 4;
    let body_start = end;
    while end < bytes.len() {
        let b = bytes[end];
        if is_token_body_byte(b)
            || (b == b'.' && bytes.get(end + 1).is_some_and(|&n| is_token_body_byte(n)))
        {
            end += 1;
        } else {
            break;
        }
    }
    (end > body_start).then_some(end)
}

fn scrub_account_tokens(input: String) -> String {
    if !input.contains('_') {
        return input;
    }
    let bytes = input.as_bytes();
    let mut out: Option<String> = None;
    let mut copied_until = 0;
    let mut i = 0;
    while i < bytes.len() {
        if let Some(end) = match_account_token_at(bytes, i) {
            let buf = out.get_or_insert_with(|| String::with_capacity(input.len()));
            buf.push_str(&input[copied_until..i]);
            buf.push_str(TOKEN_PLACEHOLDER);
            copied_until = end;
            i = end;
            continue;
        }
        i += 1;
    }
    match out {
        Some(mut buf) => {
            buf.push_str(&input[copied_until..]);
            buf
        }
        None => input,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrubs_account_and_github_app_token_prefixes_everywhere() {
        let mut scrubber = CrashScrubber::new();
        let line = concat!(
            "Authorization: Bearer hka_0123456789abcdef_XYZ ",
            "refresh=hkr_rot987-654.part ",
            "https://x-access-token:ghu_AppToken12345@github.com/org/repo.git ",
            "\"ghr_RefreshToken99\" ",
            "trailing hka_short99. ",
            "keep myhka_notatoken and plain_word"
        );
        let scrubbed = scrubber.scrub(line);
        for secret in [
            "hka_0123456789abcdef_XYZ",
            "hkr_rot987-654.part",
            "ghu_AppToken12345",
            "ghr_RefreshToken99",
            "hka_short99",
        ] {
            assert!(
                !scrubbed.contains(secret),
                "leaked token {secret} in: {scrubbed}"
            );
        }
        assert!(scrubbed.contains("Authorization: Bearer \u{2039}token\u{203A}"));
        assert!(scrubbed.contains("refresh=\u{2039}token\u{203A}"));
        assert!(scrubbed.contains("\"\u{2039}token\u{203A}\""));
        assert!(scrubbed.contains("trailing \u{2039}token\u{203A}."));
        assert!(scrubbed.contains("myhka_notatoken"));
        assert!(scrubbed.contains("plain_word"));

        for table in [
            KNOWN_EXTENSIONS,
            ENGLISH_PROSE_DIRECT,
            ENGLISH_PROSE_TITLE_AMBIGUOUS,
            ENGLISH_PROSE_CONTEXT,
        ] {
            assert!(
                table.windows(2).all(|w| w[0] < w[1]),
                "binary-searched table must stay strictly sorted"
            );
        }
    }

    #[test]
    fn scrubs_complete_anime_unicode_and_path_filenames_without_over_redacting_prose() {
        let cases = [
            (
                "แปลงเป็น file2.hss แล้ว: [Alphabet-Works] Kumo desu ga, Nani ka - 01.ass ยังคงอยู่ในโฟลเดอร์",
                "แปลงเป็น file2.hss แล้ว: file1.ass ยังคงอยู่ในโฟลเดอร์",
                &["Alphabet-Works", "Kumo", "Nani"][..],
            ),
            (
                "แปลงเป็น [Alphabet-Works] Kumo desu ga, Nani ka - 01.hss แล้ว",
                "แปลงเป็น file1.hss แล้ว",
                &["Alphabet-Works", "Kumo", "Nani"][..],
            ),
            (
                "Saved [SubGroup] Made in Abyss (2025) - 01 [1080p].ass",
                "Saved file1.ass",
                &["SubGroup", "Made", "Abyss", "1080p"][..],
            ),
            (
                "Could not open [SubGroup] 蜘蛛ですが、なにか？ - 第01話.ass",
                "Could not open file1.ass",
                &["SubGroup", "蜘蛛", "第01話"][..],
            ),
            (
                "แปลงเป็น ซับไทย ตอนที่ 01 [Final].hss แล้ว: ซับไทย ตอนที่ 01 [Final].ass ยังคงอยู่ในโฟลเดอร์",
                "แปลงเป็น file1.hss แล้ว: file2.ass ยังคงอยู่ในโฟลเดอร์",
                &["ซับไทย", "ตอนที่", "Final"][..],
            ),
            (
                "Saved /home/alice/Projects/[Alphabet-Works] Kumo desu ga, Nani ka - 01.ass",
                "Saved file1.ass",
                &["alice", "Projects", "Alphabet-Works", "Kumo"][..],
            ),
            (
                r"Read C:\Users\Alice\Subs\[SubGroup] 蜘蛛ですが - 01 [Final].mkv now",
                "Read file1.mkv now",
                &["Alice", "SubGroup", "蜘蛛", "Final"][..],
            ),
            (
                "Renamed Old Show - 01.ass to New Show - 01.hss",
                "Renamed file1.ass to file2.hss",
                &["Old Show", "New Show"][..],
            ),
            (
                "The Apothecary Diaries - 01.ass failed to load",
                "file1.ass failed to load",
                &["Apothecary", "Diaries"][..],
            ),
            (
                "Fix minor errors was removed. Your rules stay in custom-rules.ini, unused.",
                "Fix minor errors was removed. Your rules stay in file1.ini, unused.",
                &["custom-rules"][..],
            ),
            (
                "Error: [Sub] Dr. Stone - 01.ass (missing font)",
                "Error: file1.ass (missing font)",
                &["Sub", "Stone"][..],
            ),
            (
                "Saved [SubGroup] Steins;Gate - 01.ass",
                "Saved file1.ass",
                &["SubGroup", "Steins", "Gate"][..],
            ),
            (
                "Saved [SubGroup] Girls' Last Tour - 01.ass",
                "Saved file1.ass",
                &["SubGroup", "Girls", "Last", "Tour"][..],
            ),
            (
                "Saved file1.secret_show_name.ass",
                "Saved file1.ass",
                &["secret_show_name"][..],
            ),
            (
                "05:41:45 Info    Saved foo.ass",
                "05:41:45 Info    Saved file1.ass",
                &["foo.ass"][..],
            ),
            (
                "05:41:45 Info    [Alphabet-Works] Kumo desu ga, Nani ka - 01.ass",
                "05:41:45 Info    file1.ass",
                &["Alphabet-Works", "Kumo", "Nani"][..],
            ),
            (
                "นำฟีเจอร์ “แก้ไขข้อผิดพลาดเล็กน้อย” ออกแล้ว กฎที่ตั้งไว้ยังอยู่ใน custom-rules.ini โดยไม่ได้ใช้งาน",
                "นำฟีเจอร์ “\u{2039}text\u{203A}” ออกแล้ว กฎที่ตั้งไว้ยังอยู่ใน file1.ini โดยไม่ได้ใช้งาน",
                &["custom-rules"][..],
            ),
            (
                "FFMS2 indexed episode.mkv",
                "FFMS2 indexed file1.mkv",
                &["episode.mkv"][..],
            ),
            (
                "Converted 12 lines from episode.ass",
                "Converted 12 lines from file1.ass",
                &["episode.ass"][..],
            ),
            (
                "Error parsing header of episode.ass",
                "Error parsing header of file1.ass",
                &["episode.ass"][..],
            ),
            (
                "file1.ass , \u{3000}foo.ass",
                "file1.ass , \u{3000}file1.ass",
                &["foo.ass"][..],
            ),
            (
                "file1.ass ,\u{00A0}bar.ass",
                "file1.ass ,\u{00A0}file1.ass",
                &["bar.ass"][..],
            ),
        ];

        for (input, expected, forbidden) in cases {
            let mut scrubber = CrashScrubber::new();
            let scrubbed = scrubber.scrub(input);
            assert_eq!(scrubbed, expected, "input={input}");
            for leak in forbidden {
                assert!(!scrubbed.contains(leak), "leaked {leak:?} from {input:?}");
            }
        }

        let mut repeated_scrubber = CrashScrubber::new();
        let repeated = format!("file1.{}", "!a.ass".repeat(4000));
        let scrubbed_repeated = repeated_scrubber.scrub(&repeated);
        assert!(
            !scrubbed_repeated.contains("!a.ass"),
            "repeated bare filenames must be scrubbed in linear time"
        );

        let untouched_prose = [
            "Qt 6.11.2 ready",
            "Converted 12 lines in 0.4s",
            "แปลงเป็น .hss",
            "นำฟีเจอร์ แก้ไขข้อผิดพลาดเล็กน้อย ออกแล้ว กฎที่ตั้งไว้ยังอยู่ใน โฟลเดอร์ โดยไม่ได้ใช้งาน",
            "See https://example.org/docs",
            "1/2 done",
        ];
        for prose in untouched_prose {
            let mut scrubber = CrashScrubber::new();
            assert_eq!(scrubber.scrub(prose), prose, "over-redacted prose={prose}");
        }
    }
}
