#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KaraokeSyllable {
    pub duration: i32,
    pub start: i32,
    pub end: i32,
    pub tag: String,
    pub text: String,
    pub stripped: String,
}

fn wx_mid(s: &[u16], first: usize, count: usize) -> Vec<u16> {
    if first > s.len() {
        return Vec::new();
    }
    let clamped = count.min(s.len() - first);
    s[first..first + clamped].to_vec()
}

fn wx_find_last(s: &[u16], ch: u16) -> Option<usize> {
    s.iter().rposition(|&c| c == ch)
}

fn wx_find(s: &[u16], ch: u16, from: usize) -> Option<usize> {
    if from >= s.len() {
        return None;
    }
    s[from..].iter().position(|&c| c == ch).map(|i| from + i)
}

fn wx_replace_empty_braces(s: &[u16]) -> Vec<u16> {
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        if i + 1 < s.len() && s[i] == u16::from(b'{') && s[i + 1] == u16::from(b'}') {
            i += 2;
        } else {
            out.push(s[i]);
            i += 1;
        }
    }
    out
}

fn without_blocks(s: &[u16]) -> Vec<u16> {
    let mut out = Vec::with_capacity(s.len());
    let mut at = 0;
    while let Some(open) = wx_find(s, u16::from(b'{'), at) {
        let Some(close) = wx_find(s, u16::from(b'}'), open) else {
            break;
        };
        out.extend_from_slice(&s[at..open]);
        at = close + 1;
    }
    out.extend_from_slice(&s[at..]);
    out
}

fn wx_to_c_double(text: &[u16]) -> bool {
    if text.is_empty() {
        return false;
    }
    let mut ascii = String::with_capacity(text.len());
    for &c in text {
        if c > 0x7F {
            return false;
        }
        ascii.push(c as u8 as char);
    }
    let trimmed = ascii.trim_start();
    !trimmed.is_empty() && trimmed.parse::<f64>().is_ok()
}

fn atoi_prefix(s: &str) -> i32 {
    let s = s.trim_start();
    let bytes = s.as_bytes();
    if bytes.is_empty() {
        return 0;
    }
    let (neg, start) = match bytes[0] {
        b'-' => (true, 1),
        b'+' => (false, 1),
        _ => (false, 0),
    };
    let mut acc: i64 = 0;
    for &b in &bytes[start..] {
        if !b.is_ascii_digit() {
            break;
        }
        acc = acc.saturating_mul(10).saturating_add(i64::from(b - b'0'));
    }
    if neg {
        (-acc).clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
    } else {
        acc.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
    }
}

struct KaraokeTag {
    name: Vec<u16>,
    value: Vec<u16>,
    start_text_pos: usize,
}

fn karaoke_tags(txt: &[u16]) -> Vec<KaraokeTag> {
    let names: [&[u16]; 4] = [
        &[u16::from(b'k'), u16::from(b'f')],
        &[u16::from(b'k'), u16::from(b'o')],
        &[u16::from(b'k')],
        &[u16::from(b'K')],
    ];
    let mut out = Vec::new();
    let len = txt.len();
    if len < 1 {
        return out;
    }
    let mut pos = 0;
    let mut tags_block = false;
    while pos < len {
        let ch = txt[pos];
        if ch == u16::from(b'}') {
            tags_block = false;
        } else if ch == u16::from(b'{') || pos >= len - 1 {
            tags_block = true;
            if pos >= len - 1 {
                pos += 1;
            }
        } else if tags_block && ch == u16::from(b'\\') {
            pos += 1;
            let slash = wx_find(txt, u16::from(b'\\'), pos);
            let bracket = wx_find(txt, u16::from(b'}'), pos);
            let tag_end = match (slash, bracket) {
                (None, None) => len,
                (Some(s), None) => s,
                (None, Some(b)) => b,
                (Some(s), Some(b)) => s.min(b),
            };
            let mut tag = txt[pos..tag_end].to_vec();
            if tag.last() == Some(&u16::from(b')')) {
                tag.pop();
            }
            for name in names {
                if tag.len() <= name.len() || !tag.starts_with(name) {
                    continue;
                }
                let first = tag[name.len()];
                let valid_first = first == u16::from(b'(')
                    || (u16::from(b'0')..=u16::from(b'9')).contains(&first)
                    || first == u16::from(b'.')
                    || first == u16::from(b'-')
                    || first == u16::from(b'+');
                if !valid_first {
                    continue;
                }
                let mut start_text_pos = pos + name.len();
                let mut value = tag[name.len()..].to_vec();
                let parsed_value = if first == u16::from(b'(') {
                    start_text_pos += 1;
                    let open = value
                        .iter()
                        .position(|&c| c == u16::from(b'('))
                        .map_or(0, |i| i + 1);
                    let after = &value[open..];
                    let close = after
                        .iter()
                        .position(|&c| c == u16::from(b')'))
                        .unwrap_or(after.len());
                    after[..close].to_vec()
                } else {
                    if !wx_to_c_double(&value) {
                        let mut digits = Vec::new();
                        for &c in &value {
                            let is_num = (u16::from(b'0')..=u16::from(b'9')).contains(&c)
                                || c == u16::from(b'.')
                                || c == u16::from(b'-')
                                || c == u16::from(b'+');
                            if !is_num {
                                break;
                            }
                            digits.push(c);
                        }
                        value = digits;
                    }
                    value
                };
                out.push(KaraokeTag {
                    name: name.to_vec(),
                    value: parsed_value,
                    start_text_pos,
                });
                pos = tag_end - 1;
                break;
            }
        }
        pos += 1;
    }
    out
}

fn utf8_of(units: &[u16]) -> String {
    String::from_utf16_lossy(units)
}

/// Splits an ASS line into karaoke syllables matching Aegisub's `parse_karaoke_data`.
/// Index 0 is an empty syllable; without a karaoke tag, index 1 spans the entire line.
pub fn karaoke_syllables(raw: &str, start_ms: i64, end_ms: i64) -> Vec<KaraokeSyllable> {
    let text: Vec<u16> = raw.encode_utf16().collect();
    let mut out = vec![KaraokeSyllable::default()];
    let mut ktime: i32 = 0;
    let tags = karaoke_tags(&text);
    let mut last_position: usize = 0;

    for (i, tdata) in tags.iter().enumerate() {
        let next_kstart: i64 = if i + 1 < tags.len() {
            let next_pos = tags[i + 1].start_text_pos;
            let newtxt = wx_mid(&text, last_position, next_pos.saturating_sub(last_position));
            match wx_find_last(&newtxt, u16::from(b'{')) {
                None => {
                    let after_close = wx_find_last(&newtxt, u16::from(b'}')).map_or(0, |p| p + 1);
                    if let Some(first_slash) = wx_find(&newtxt, u16::from(b'\\'), after_close) {
                        first_slash as i64 - 1
                    } else {
                        next_pos as i64
                    }
                }
                Some(bracket_start) => last_position as i64 + bracket_start as i64 - 1,
            }
        } else {
            text.len() as i64
        };

        let kdur = atoi_prefix(&utf8_of(&tdata.value)).saturating_mul(10);
        let ktext = if next_kstart >= 0 {
            let prefix_len = tdata
                .start_text_pos
                .saturating_sub(last_position)
                .saturating_sub(tdata.name.len() + 1);
            let mut combined = wx_mid(&text, last_position, prefix_len);
            let new_start = tdata.start_text_pos + tdata.value.len();
            let suffix_end = next_kstart as usize;
            if suffix_end + 1 > new_start {
                combined.extend_from_slice(&wx_mid(&text, new_start, suffix_end + 1 - new_start));
            }
            wx_replace_empty_braces(&combined)
        } else {
            Vec::new()
        };
        let start = ktime;
        ktime = ktime.saturating_add(kdur);
        out.push(KaraokeSyllable {
            duration: kdur,
            start,
            end: ktime,
            tag: utf8_of(&tdata.name),
            text: utf8_of(&ktext),
            stripped: utf8_of(&without_blocks(&ktext)),
        });
        last_position = (next_kstart + 1).max(0) as usize;
    }

    if out.len() < 2 {
        let duration = (end_ms - start_ms) as i32;
        out.push(KaraokeSyllable {
            duration,
            start: 0,
            end: duration,
            tag: "k".to_owned(),
            text: utf8_of(&text),
            stripped: utf8_of(&without_blocks(&text)),
        });
    }
    out
}
