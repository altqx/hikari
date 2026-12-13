// Ported from YTSubConverter 1.6.5, Copyright (c) 2018 arcusmaximus, MIT licence (see THIRDPARTY).

pub type U16 = Vec<u16>;
pub type Ticks = i64;

pub const TICKS_PER_MS: Ticks = 10_000;

pub type ConvResult<T> = Result<T, String>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Color {
    empty: bool,
    argb: u32,
}

impl Default for Color {
    fn default() -> Self {
        Self {
            empty: true,
            argb: 0,
        }
    }
}

impl Color {
    pub const fn empty() -> Self {
        Self {
            empty: true,
            argb: 0,
        }
    }

    pub const fn from_argb_u32(argb: u32) -> Self {
        Self { empty: false, argb }
    }

    pub fn from_argb(a: i32, r: i32, g: i32, b: i32) -> ConvResult<Self> {
        for v in [a, r, g, b] {
            if !(0..=255).contains(&v) {
                return Err("Color component out of range.".to_string());
            }
        }
        Ok(Self::from_argb_u32(
            ((a as u32) << 24) | ((r as u32) << 16) | ((g as u32) << 8) | (b as u32),
        ))
    }

    pub fn from_rgb(r: i32, g: i32, b: i32) -> ConvResult<Self> {
        Self::from_argb(255, r, g, b)
    }

    pub const fn is_empty(self) -> bool {
        self.empty
    }

    pub const fn to_argb(self) -> u32 {
        self.argb
    }

    pub const fn a(self) -> i32 {
        (self.argb >> 24) as i32
    }

    pub const fn r(self) -> i32 {
        ((self.argb >> 16) & 0xFF) as i32
    }

    pub const fn g(self) -> i32 {
        ((self.argb >> 8) & 0xFF) as i32
    }

    pub const fn b(self) -> i32 {
        (self.argb & 0xFF) as i32
    }
}

pub fn change_alpha(color: Color, alpha: i32) -> Color {
    Color::from_argb_u32(((alpha as u32) << 24) | (color.to_argb() & 0x00FF_FFFF))
}

pub fn is_dark(color: Color) -> bool {
    color.r().max(color.g()).max(color.b()) < 128
}

pub fn brighten(color: Color) -> ConvResult<Color> {
    let r = color.r().max(1);
    let g = color.g().max(1);
    let b = color.b().max(1);
    let factor = 255.0_f32 / (r.max(g).max(b) as f32);
    let scaled = |v: i32| ((v as f32 * factor) as f64).round_ties_even() as u8 as i32;
    Color::from_argb(color.a(), scaled(r), scaled(g), scaled(b))
}

pub fn to_html(color: Color) -> U16 {
    if color.is_empty() {
        return Vec::new();
    }
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = Vec::with_capacity(7);
    out.push(b'#' as u16);
    let rgb = color.to_argb() & 0x00FF_FFFF;
    for shift in [20u32, 16, 12, 8, 4, 0] {
        out.push(HEX[((rgb >> shift) & 0xF) as usize] as u16);
    }
    out
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PointF {
    pub x: f32,
    pub y: f32,
}

#[derive(Clone, Debug)]
pub struct NetDict<K, V> {
    slots: Vec<Option<(K, V)>>,
    free: Vec<usize>,
    count: usize,
}

impl<K, V> Default for NetDict<K, V> {
    fn default() -> Self {
        Self {
            slots: Vec::new(),
            free: Vec::new(),
            count: 0,
        }
    }
}

impl<K: PartialEq + Copy, V: Clone> NetDict<K, V> {
    pub fn len(&self) -> usize {
        self.count
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    pub fn find(&self, key: K) -> Option<&V> {
        for slot in &self.slots {
            if let Some((k, v)) = slot
                && *k == key
            {
                return Some(v);
            }
        }
        None
    }

    pub fn find_mut(&mut self, key: K) -> Option<&mut V> {
        for slot in &mut self.slots {
            if let Some((k, v)) = slot
                && *k == key
            {
                return Some(v);
            }
        }
        None
    }

    pub fn contains(&self, key: K) -> bool {
        self.find(key).is_some()
    }

    pub fn at(&self, key: K) -> ConvResult<&V> {
        self.find(key)
            .ok_or_else(|| "The given key was not present in the dictionary.".to_string())
    }

    pub fn get_or_default(&self, key: K) -> V
    where
        V: Default,
    {
        self.find(key).cloned().unwrap_or_default()
    }

    pub fn set(&mut self, key: K, value: V) {
        if let Some(existing) = self.find_mut(key) {
            *existing = value;
            return;
        }
        let _ = self.add(key, value);
    }

    pub fn add(&mut self, key: K, value: V) -> ConvResult<()> {
        if self.contains(key) {
            return Err("An item with the same key has already been added.".to_string());
        }
        self.count += 1;
        if let Some(i) = self.free.pop() {
            self.slots[i] = Some((key, value));
        } else {
            self.slots.push(Some((key, value)));
        }
        Ok(())
    }

    pub fn remove(&mut self, key: K) -> bool {
        for (i, slot) in self.slots.iter_mut().enumerate() {
            if let Some((k, _)) = slot
                && *k == key
            {
                *slot = None;
                self.free.push(i);
                self.count -= 1;
                return true;
            }
        }
        false
    }

    pub fn remove_if(&mut self, mut pred: impl FnMut(K, &V) -> bool) {
        let to_remove: Vec<K> = self
            .slots
            .iter()
            .filter_map(|slot| slot.as_ref().filter(|(k, v)| pred(*k, v)).map(|(k, _)| *k))
            .collect();
        for key in to_remove {
            self.remove(key);
        }
    }

    pub fn clear(&mut self) {
        self.slots.clear();
        self.free.clear();
        self.count = 0;
    }

    pub fn entries(&self) -> Vec<(K, V)> {
        self.slots.iter().flatten().cloned().collect()
    }

    pub fn keys(&self) -> Vec<K> {
        self.slots.iter().flatten().map(|(k, _)| *k).collect()
    }
}

#[derive(Clone, Debug)]
pub struct NetRandom {
    seeds: [i32; 56],
    next: usize,
    next_p: usize,
}

impl NetRandom {
    pub fn new(seed: i32) -> Self {
        const BIG: i32 = i32::MAX;
        const SEED: i32 = 161_803_398;
        let mut seeds = [0i32; 56];
        let subtraction = if seed == i32::MIN { BIG } else { seed.abs() };
        let mut mj = SEED.wrapping_sub(subtraction);
        seeds[55] = mj;
        let mut mk = 1i32;
        let mut ii = 0usize;
        for _ in 1..55 {
            ii += 21;
            if ii >= 55 {
                ii -= 55;
            }
            seeds[ii] = mk;
            mk = mj.wrapping_sub(mk);
            if mk < 0 {
                mk = mk.wrapping_add(BIG);
            }
            mj = seeds[ii];
        }
        for _ in 1..5 {
            for i in 1..56 {
                let mut n = i + 30;
                if n >= 55 {
                    n -= 55;
                }
                seeds[i] = seeds[i].wrapping_sub(seeds[1 + n]);
                if seeds[i] < 0 {
                    seeds[i] = seeds[i].wrapping_add(BIG);
                }
            }
        }
        Self {
            seeds,
            next: 0,
            next_p: 21,
        }
    }

    fn sample(&mut self) -> f64 {
        const BIG: i32 = i32::MAX;
        let mut next = self.next + 1;
        if next >= 56 {
            next = 1;
        }
        let mut next_p = self.next_p + 1;
        if next_p >= 56 {
            next_p = 1;
        }
        let mut value = self.seeds[next].wrapping_sub(self.seeds[next_p]);
        if value == BIG {
            value -= 1;
        }
        if value < 0 {
            value = value.wrapping_add(BIG);
        }
        self.seeds[next] = value;
        self.next = next;
        self.next_p = next_p;
        (value as f64) * (1.0 / (BIG as f64))
    }

    pub fn next_double(&mut self) -> f64 {
        self.sample()
    }

    pub fn next(&mut self, max_value: i32) -> i32 {
        (self.sample() * (max_value as f64)) as i32
    }
}

fn is_number_white(c: u16) -> bool {
    c == b' ' as u16 || (0x09..=0x0D).contains(&c)
}

pub fn is_digit(c: u16) -> bool {
    (b'0' as u16..=b'9' as u16).contains(&c)
}

fn trim_number_white(mut s: &[u16]) -> &[u16] {
    while let Some(&first) = s.first() {
        if is_number_white(first) {
            s = &s[1..];
        } else {
            break;
        }
    }
    while let Some(&last) = s.last() {
        if is_number_white(last) || last == 0 {
            s = &s[..s.len() - 1];
        } else {
            break;
        }
    }
    s
}

fn equals_ignore_case_ascii(s: &[u16], ascii: &[u8]) -> bool {
    if s.len() != ascii.len() {
        return false;
    }
    for (&c, &a) in s.iter().zip(ascii.iter()) {
        let lower = if (b'A' as u16..=b'Z' as u16).contains(&c) {
            c - b'A' as u16 + b'a' as u16
        } else {
            c
        };
        if lower != a as u16 {
            return false;
        }
    }
    true
}

fn is_ignorable(c: u16) -> bool {
    c <= 0x08
        || (0x0E..=0x1F).contains(&c)
        || (0x7F..=0x9F).contains(&c)
        || c == 0xAD
        || c == 0x034F
        || c == 0x061C
        || c == 0x180E
        || (0x200B..=0x200F).contains(&c)
        || (0x202A..=0x202E).contains(&c)
        || (0x2060..=0x206F).contains(&c)
        || (0xFE00..=0xFE0F).contains(&c)
        || c == 0xFEFF
}

fn is_combining(c: u16) -> bool {
    (0x0300..=0x036F).contains(&c)
        || (0x1AB0..=0x1AFF).contains(&c)
        || (0x1DC0..=0x1DFF).contains(&c)
        || (0x20D0..=0x20FF).contains(&c)
        || (0xFE20..=0xFE2F).contains(&c)
        || c == 0x3099
        || c == 0x309A
}

pub fn parse_int(s: &[u16]) -> Option<i32> {
    let mut s = trim_number_white(s);
    let mut negative = false;
    if let Some(&first) = s.first()
        && (first == b'-' as u16 || first == b'+' as u16)
    {
        negative = first == b'-' as u16;
        s = &s[1..];
    }
    if s.is_empty() {
        return None;
    }
    let mut value = 0i64;
    for &c in s {
        if !is_digit(c) {
            return None;
        }
        value = value * 10 + (c - b'0' as u16) as i64;
        if value > (i32::MAX as i64) + 1 {
            return None;
        }
    }
    if negative {
        value = -value;
    }
    i32::try_from(value).ok()
}

pub fn parse_float(s: &[u16], any: bool) -> Option<f32> {
    let mut s = trim_number_white(s);
    let whole = s;
    let mut negative = false;
    let mut parenthesised = false;
    if any && s.len() >= 2 && s.first() == Some(&(b'(' as u16)) && s.last() == Some(&(b')' as u16))
    {
        parenthesised = true;
        negative = true;
        s = &s[1..s.len() - 1];
    }
    if let Some(&first) = s.first()
        && (first == b'-' as u16 || first == b'+' as u16)
    {
        if parenthesised {
            return None;
        }
        negative = first == b'-' as u16;
        s = &s[1..];
    } else if any
        && !parenthesised
        && let Some(&last) = s.last()
        && (last == b'-' as u16 || last == b'+' as u16)
    {
        negative = last == b'-' as u16;
        s = &s[..s.len() - 1];
    }

    let mut text = String::new();
    let mut digits = false;
    let mut point = false;
    let mut i = 0usize;
    while i < s.len() {
        let c = s[i];
        if is_digit(c) {
            digits = true;
            text.push(c as u8 as char);
        } else if c == b'.' as u16 && !point {
            point = true;
            text.push('.');
        } else if any && c == b',' as u16 && digits && !point {
            i += 1;
            continue;
        } else {
            break;
        }
        i += 1;
    }
    if !digits {
        if equals_ignore_case_ascii(whole, b"infinity")
            || equals_ignore_case_ascii(whole, b"+infinity")
        {
            return Some(f32::INFINITY);
        }
        if equals_ignore_case_ascii(whole, b"-infinity") {
            return Some(f32::NEG_INFINITY);
        }
        if equals_ignore_case_ascii(whole, b"nan")
            || equals_ignore_case_ascii(whole, b"-nan")
            || equals_ignore_case_ascii(whole, b"+nan")
        {
            return Some(f32::NAN);
        }
        return None;
    }
    if i < s.len() && (s[i] == b'e' as u16 || s[i] == b'E' as u16) {
        let mut j = i + 1;
        let mut exponent = String::from("e");
        if j < s.len() && (s[j] == b'-' as u16 || s[j] == b'+' as u16) {
            exponent.push(s[j] as u8 as char);
            j += 1;
        }
        let start = j;
        while j < s.len() && is_digit(s[j]) {
            exponent.push(s[j] as u8 as char);
            j += 1;
        }
        if j == start {
            return None;
        }
        text.push_str(&exponent);
        i = j;
    }
    if i != s.len() {
        return None;
    }

    let value: f32 = text.parse().ok()?;
    Some(if negative { -value } else { value })
}

pub fn parse_hex(s: &[u16], white: bool) -> Option<u32> {
    let s = if white { trim_number_white(s) } else { s };
    if s.is_empty() {
        return None;
    }
    let mut value = 0u64;
    for &c in s {
        let digit = if is_digit(c) {
            (c - b'0' as u16) as u64
        } else if (b'a' as u16..=b'f' as u16).contains(&c) {
            (c - b'a' as u16 + 10) as u64
        } else if (b'A' as u16..=b'F' as u16).contains(&c) {
            (c - b'A' as u16 + 10) as u64
        } else {
            return None;
        };
        value = (value << 4) | digit;
        if value > 0xFFFF_FFFF {
            return None;
        }
    }
    Some(value as u32)
}

pub fn is_white_space(c: u16) -> bool {
    (0x09..=0x0D).contains(&c)
        || c == 0x20
        || c == 0x85
        || c == 0xA0
        || c == 0x1680
        || (0x2000..=0x200A).contains(&c)
        || c == 0x2028
        || c == 0x2029
        || c == 0x202F
        || c == 0x205F
        || c == 0x3000
}

pub fn trim(mut s: &[u16]) -> &[u16] {
    while let Some(&first) = s.first() {
        if is_white_space(first) {
            s = &s[1..];
        } else {
            break;
        }
    }
    while let Some(&last) = s.last() {
        if is_white_space(last) {
            s = &s[..s.len() - 1];
        } else {
            break;
        }
    }
    s
}

pub fn find_subslice(haystack: &[u16], needle: &[u16], from: usize) -> Option<usize> {
    if needle.is_empty() {
        return (from <= haystack.len()).then_some(from);
    }
    if from >= haystack.len() || needle.len() > haystack.len() - from {
        return None;
    }
    haystack[from..]
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|pos| from + pos)
}

pub fn replace_all(s: &[u16], from: &[u16], to: &[u16]) -> U16 {
    let mut out = Vec::with_capacity(s.len());
    let mut start = 0usize;
    while let Some(at) = find_subslice(s, from, start) {
        out.extend_from_slice(&s[start..at]);
        out.extend_from_slice(to);
        start = at + from.len();
    }
    out.extend_from_slice(&s[start..]);
    out
}

pub fn split_max(s: &[u16], separator: &[u16], max_items: Option<usize>) -> Vec<U16> {
    let mut out = Vec::new();
    let mut start = 0usize;
    while start <= s.len() {
        let mut end = s.len();
        if start < s.len() && max_items.is_none_or(|m| out.len() + 1 < m) {
            end = find_subslice(s, separator, start).unwrap_or(s.len());
        }
        out.push(s[start..end].to_vec());
        start = end + separator.len();
    }
    out
}

pub fn split(s: &[u16], separator: u16) -> Vec<U16> {
    let mut out = Vec::new();
    let mut start = 0usize;
    for (i, &c) in s.iter().enumerate() {
        if c == separator {
            out.push(s[start..i].to_vec());
            start = i + 1;
        }
    }
    out.push(s[start..].to_vec());
    out
}

pub fn starts_with_linguistic(s: &[u16], prefix: &[u16]) -> bool {
    let mut i = 0usize;
    for &p in prefix {
        while i < s.len() && is_ignorable(s[i]) {
            i += 1;
        }
        if i == s.len() || s[i] != p {
            return false;
        }
        i += 1;
    }
    while i < s.len() && is_ignorable(s[i]) {
        i += 1;
    }
    i == s.len() || !is_combining(s[i])
}

pub fn ends_with_linguistic(s: &[u16], suffix: &[u16]) -> bool {
    let mut i = s.len();
    for &p in suffix.iter().rev() {
        while i > 0 && is_ignorable(s[i - 1]) {
            i -= 1;
        }
        if i == 0 || s[i - 1] != p {
            return false;
        }
        i -= 1;
    }
    true
}

pub fn to_lower_invariant(s: &[u16]) -> U16 {
    s.iter()
        .map(|&c| {
            if (b'A' as u16..=b'Z' as u16).contains(&c) {
                c - b'A' as u16 + b'a' as u16
            } else {
                c
            }
        })
        .collect()
}

pub fn ascii_u16(s: &str) -> U16 {
    s.bytes().map(u16::from).collect()
}

pub fn decimal_string(v: i64) -> U16 {
    ascii_u16(&v.to_string())
}

pub fn eq_ascii(s: &[u16], ascii: &str) -> bool {
    s.len() == ascii.len() && s.iter().zip(ascii.bytes()).all(|(&c, b)| c == u16::from(b))
}

pub fn append_utf8_to_u16(out: &mut U16, bytes: &[u8]) {
    let mut i = 0usize;
    while i < bytes.len() {
        let b0 = bytes[i];
        if b0 < 0x80 {
            out.push(u16::from(b0));
            i += 1;
            continue;
        }
        let (need, lo, hi, mut c) = match b0 {
            0xC2..=0xDF => (1usize, 0x80u8, 0xBFu8, u32::from(b0 & 0x1F)),
            0xE0..=0xEF => (
                2,
                if b0 == 0xE0 { 0xA0 } else { 0x80 },
                if b0 == 0xED { 0x9F } else { 0xBF },
                u32::from(b0 & 0x0F),
            ),
            0xF0..=0xF4 => (
                3,
                if b0 == 0xF0 { 0x90 } else { 0x80 },
                if b0 == 0xF4 { 0x8F } else { 0xBF },
                u32::from(b0 & 0x07),
            ),
            _ => (0, 0x80, 0xBF, 0),
        };
        let mut k = 1usize;
        while k <= need && i + k < bytes.len() {
            let b = bytes[i + k];
            let (min_b, max_b) = if k == 1 { (lo, hi) } else { (0x80, 0xBF) };
            if b < min_b || b > max_b {
                break;
            }
            c = (c << 6) | u32::from(b & 0x3F);
            k += 1;
        }
        if need == 0 || k <= need {
            out.push(0xFFFD);
            i += if need == 0 { 1 } else { k };
            continue;
        }
        if c < 0x10000 {
            out.push(c as u16);
        } else {
            let adj = c - 0x10000;
            out.push((0xD800 + (adj >> 10)) as u16);
            out.push((0xDC00 + (adj & 0x3FF)) as u16);
        }
        i += need + 1;
    }
}

pub fn utf8_to_u16(bytes: &[u8]) -> U16 {
    let mut out = Vec::with_capacity(bytes.len());
    append_utf8_to_u16(&mut out, bytes);
    out
}

pub fn u16_to_utf8(units: &[u16]) -> Vec<u8> {
    let mut out = Vec::with_capacity(units.len());
    let mut buf = [0u8; 4];
    for decoded in char::decode_utf16(units.iter().copied()) {
        let ch = decoded.unwrap_or('\u{FFFD}');
        out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
    }
    out
}

fn append_utf16_bytes(out: &mut U16, bytes: &[u8], big_endian: bool) {
    let mut units = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.as_chunks::<2>().0 {
        let unit = if big_endian {
            u16::from_be_bytes(*pair)
        } else {
            u16::from_le_bytes(*pair)
        };
        units.push(unit);
    }
    let mut i = 0usize;
    while i < units.len() {
        let c = units[i];
        if (0xD800..=0xDBFF).contains(&c)
            && i + 1 < units.len()
            && (0xDC00..=0xDFFF).contains(&units[i + 1])
        {
            out.push(c);
            out.push(units[i + 1]);
            i += 2;
        } else {
            out.push(if (0xD800..=0xDFFF).contains(&c) {
                0xFFFD
            } else {
                c
            });
            i += 1;
        }
    }
    if !bytes.len().is_multiple_of(2) {
        out.push(0xFFFD);
    }
}

fn append_utf32_bytes(out: &mut U16, bytes: &[u8], big_endian: bool) {
    for quad in bytes.as_chunks::<4>().0 {
        let c = if big_endian {
            u32::from_be_bytes(*quad)
        } else {
            u32::from_le_bytes(*quad)
        };
        if c > 0x10_FFFF || (0xD800..=0xDFFF).contains(&c) {
            out.push(0xFFFD);
        } else if c < 0x10000 {
            out.push(c as u16);
        } else {
            let adj = c - 0x10000;
            out.push((0xD800 + (adj >> 10)) as u16);
            out.push((0xDC00 + (adj & 0x3FF)) as u16);
        }
    }
    if !bytes.len().is_multiple_of(4) {
        out.push(0xFFFD);
    }
}

pub fn decode_text_bytes(bytes: &[u8]) -> U16 {
    let mut out = Vec::new();
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        append_utf16_bytes(&mut out, rest, true);
    } else if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE, 0x00, 0x00]) {
        append_utf32_bytes(&mut out, rest, false);
    } else if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        append_utf16_bytes(&mut out, rest, false);
    } else if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        append_utf8_to_u16(&mut out, rest);
    } else if let Some(rest) = bytes.strip_prefix(&[0x00, 0x00, 0xFE, 0xFF]) {
        append_utf32_bytes(&mut out, rest, true);
    } else {
        append_utf8_to_u16(&mut out, bytes);
    }
    out
}

pub fn replace_multi_spaces(s: &[u16]) -> U16 {
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0usize;
    while i < s.len() {
        if s[i] == b' ' as u16 {
            let start = i;
            while i < s.len() && s[i] == b' ' as u16 {
                i += 1;
            }
            let len = i - start;
            if len >= 2 {
                out.resize(out.len() + len, 0x00A0);
            } else {
                out.push(b' ' as u16);
            }
        } else {
            out.push(s[i]);
            i += 1;
        }
    }
    out
}

pub type TimestampParts<'a> = (&'a [u16], &'a [u16], &'a [u16], &'a [u16]);

pub fn match_timestamp(s: &[u16]) -> Option<TimestampParts<'_>> {
    let mut i = 0usize;
    while i < s.len() && is_digit(s[i]) {
        i += 1;
    }
    if i == 0 || i + 9 != s.len() {
        return None;
    }
    if s[i] != b':' as u16 || s[i + 3] != b':' as u16 || s[i + 6] != b'.' as u16 {
        return None;
    }
    let m = &s[i + 1..i + 3];
    let sec = &s[i + 4..i + 6];
    let cs = &s[i + 7..i + 9];
    if m.iter().all(|&c| is_digit(c))
        && sec.iter().all(|&c| is_digit(c))
        && cs.iter().all(|&c| is_digit(c))
    {
        Some((&s[..i], m, sec, cs))
    } else {
        None
    }
}

fn is_word_or_space(c: u16) -> bool {
    if c == b' ' as u16 || c == b'_' as u16 {
        return true;
    }
    if c < 0x80 {
        return (c as u8).is_ascii_alphanumeric();
    }
    char::from_u32(u32::from(c)).is_some_and(char::is_alphanumeric)
}

pub fn match_header_item(s: &[u16]) -> Option<(&[u16], &[u16])> {
    let colon = s.iter().position(|&c| c == b':' as u16)?;
    if colon == 0 || !s[..colon].iter().all(|&c| is_word_or_space(c)) {
        return None;
    }
    let after = &s[colon + 1..];
    if after.is_empty() || after.contains(&(b'\n' as u16)) {
        return None;
    }
    let mut i = 0usize;
    while i < after.len() && is_white_space(after[i]) {
        i += 1;
    }
    if i == after.len() {
        Some((&s[..colon], &after[after.len() - 1..]))
    } else {
        Some((&s[..colon], &after[i..]))
    }
}

pub fn strip_trailing_line_breaks(mut s: &[u16]) -> &[u16] {
    while s.len() >= 2 && s[s.len() - 2] == b'\\' as u16 && s[s.len() - 1] == b'N' as u16 {
        s = &s[..s.len() - 2];
    }
    s
}

pub fn find_tag_groups(s: &[u16]) -> Vec<(usize, usize, &[u16])> {
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < s.len() {
        if s[i] == b'{' as u16 {
            let mut j = i + 1;
            let mut found = None;
            while j < s.len() && s[j] != b'\n' as u16 {
                if s[j] == b'}' as u16 {
                    found = Some(j);
                    break;
                }
                j += 1;
            }
            if let Some(close) = found {
                out.push((i, close + 1 - i, &s[i + 1..close]));
                i = close + 1;
                continue;
            }
        }
        i += 1;
    }
    out
}

pub fn has_karaoke_tag(s: &[u16]) -> bool {
    let mut i = 0usize;
    while i + 2 < s.len() {
        if s[i] == b'\\' as u16 && s[i + 1] == b'k' as u16 {
            let mut j = i + 2;
            while j < s.len() && is_white_space(s[j]) {
                j += 1;
            }
            if j < s.len() && is_digit(s[j]) {
                return true;
            }
        }
        i += 1;
    }
    false
}

fn is_lower_ascii(c: u16) -> bool {
    (b'a' as u16..=b'z' as u16).contains(&c)
}

pub fn find_override_tags(s: &[u16]) -> Vec<(&[u16], &[u16])> {
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < s.len() {
        if s[i] != b'\\' as u16 {
            i += 1;
            continue;
        }
        let tag_start = i + 1;
        let tag_end = if tag_start + 1 < s.len()
            && s[tag_start] == b'f' as u16
            && s[tag_start + 1] == b'n' as u16
        {
            tag_start + 2
        } else if tag_start < s.len() && s[tag_start] == b'r' as u16 {
            tag_start + 1
        } else {
            let mut j = tag_start;
            if j < s.len() && is_digit(s[j]) {
                j += 1;
            }
            let letters_start = j;
            while j < s.len() && is_lower_ascii(s[j]) {
                j += 1;
            }
            if j == letters_start {
                i += 1;
                continue;
            }
            j
        };
        let mut arg_start = tag_end;
        while arg_start < s.len() && is_white_space(s[arg_start]) {
            arg_start += 1;
        }
        let arg_end = if arg_start < s.len() && s[arg_start] == b'(' as u16 {
            let mut j = arg_start + 1;
            while j < s.len() && s[j] != b'(' as u16 && s[j] != b')' as u16 {
                j += 1;
            }
            if j == s.len() {
                j
            } else if s[j] == b')' as u16 {
                j + 1
            } else {
                arg_start
            }
        } else {
            let mut j = arg_start;
            while j < s.len() && s[j] != b'\\' as u16 && s[j] != b'(' as u16 && s[j] != b')' as u16
            {
                j += 1;
            }
            j
        };
        out.push((&s[tag_start..tag_end], &s[arg_start..arg_end]));
        i = arg_end;
    }
    out
}

pub fn find_transform_modifiers(s: &[u16]) -> Vec<(&[u16], &[u16])> {
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < s.len() {
        if s[i] != b'\\' as u16 {
            i += 1;
            continue;
        }
        let tag_start = i + 1;
        let mut j = tag_start;
        if j < s.len() && is_digit(s[j]) {
            j += 1;
        }
        let letters_start = j;
        while j < s.len() && is_lower_ascii(s[j]) {
            j += 1;
        }
        if j == letters_start {
            i += 1;
            continue;
        }
        let tag_end = j;
        while j < s.len() && s[j] != b'\\' as u16 {
            j += 1;
        }
        out.push((&s[tag_start..tag_end], &s[tag_end..j]));
        i = j;
    }
    out
}

pub fn find_ruby_matches(s: &[u16]) -> Vec<(usize, usize, &[u16], &[u16])> {
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < s.len() {
        if s[i] != b'[' as u16 {
            i += 1;
            continue;
        }
        let mut slash = None;
        let mut j = i + 1;
        while j < s.len() && s[j] != b'\n' as u16 {
            if s[j] == b'/' as u16 && j > i + 1 {
                slash = Some(j);
                break;
            }
            j += 1;
        }
        let Some(slash_pos) = slash else {
            i += 1;
            continue;
        };
        let mut close = None;
        let mut k = slash_pos + 1;
        while k < s.len() && s[k] != b'\n' as u16 {
            if s[k] == b']' as u16 && k > slash_pos + 1 {
                close = Some(k);
                break;
            }
            k += 1;
        }
        if let Some(close_pos) = close {
            out.push((
                i,
                close_pos + 1 - i,
                &s[i + 1..slash_pos],
                &s[slash_pos + 1..close_pos],
            ));
            i = close_pos + 1;
        } else {
            i += 1;
        }
    }
    out
}
