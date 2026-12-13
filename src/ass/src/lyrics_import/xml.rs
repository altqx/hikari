use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use crate::text::trim_right;

use super::{LyricsProblem, LyricsProblemKind, MAX_TTML_DEPTH, TTML_BYTES_PER_NODE, lyrics_budget};

pub(crate) const XML_NAMESPACE: &str = "http://www.w3.org/XML/1998/namespace";
pub(crate) const XMLNS_NAMESPACE: &str = "http://www.w3.org/2000/xmlns/";
pub(crate) const TTML_URI: &str = "http://www.w3.org/ns/ttml";
pub(crate) const TTML_METADATA_URI: &str = "http://www.w3.org/ns/ttml#metadata";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Namespace {
    None,
    Xml,
    Xmlns,
    Ttml,
    TtmlMetadata,
    Other,
}

#[derive(Debug, Clone)]
pub(crate) struct XmlNode {
    pub id: usize,
    pub name: String,
    pub attributes: Vec<(String, String)>,
    pub attribute_lines: Vec<usize>,
    pub attribute_namespaces: Vec<Namespace>,
    pub children: Vec<XmlNode>,
    pub text: String,
    pub line: usize,
    pub ns: Namespace,
}

impl XmlNode {
    fn new_element(id: usize, name: String, line: usize) -> Self {
        Self {
            id,
            name,
            attributes: Vec::new(),
            attribute_lines: Vec::new(),
            attribute_namespaces: Vec::new(),
            children: Vec::new(),
            text: String::new(),
            line,
            ns: Namespace::None,
        }
    }

    fn new_text(id: usize, text: String, line: usize) -> Self {
        Self {
            id,
            name: String::new(),
            attributes: Vec::new(),
            attribute_lines: Vec::new(),
            attribute_namespaces: Vec::new(),
            children: Vec::new(),
            text,
            line,
            ns: Namespace::None,
        }
    }

    pub fn is_text(&self) -> bool {
        self.name.is_empty()
    }
}

pub(crate) fn local_name(name: &str) -> &str {
    match name.rfind(':') {
        Some(pos) => &name[pos + 1..],
        None => name,
    }
}

pub(crate) fn attribute_at(node: &XmlNode, local: &str, ns: Namespace) -> Option<usize> {
    node.attributes
        .iter()
        .enumerate()
        .find_map(|(i, (key, _))| {
            (node.attribute_namespaces[i] == ns && local_name(key) == local).then_some(i)
        })
}

pub(crate) fn attribute<'a>(node: &'a XmlNode, local: &str, ns: Namespace) -> Option<&'a str> {
    attribute_at(node, local, ns).map(|i| node.attributes[i].1.as_str())
}

pub(crate) fn attribute_line(node: &XmlNode, local: &str, ns: Namespace) -> usize {
    attribute_at(node, local, ns).map_or(node.line, |i| node.attribute_lines[i])
}

pub(crate) fn is_xml_space(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\r' | b'\n')
}

pub(crate) fn code_point_name(cp: u32) -> Vec<u8> {
    format!("U+{cp:04X}").into_bytes()
}

fn known_namespace(uri: &str) -> Namespace {
    if uri.is_empty() {
        Namespace::None
    } else if uri == TTML_URI {
        Namespace::Ttml
    } else if uri == TTML_METADATA_URI {
        Namespace::TtmlMetadata
    } else if uri == XML_NAMESPACE {
        Namespace::Xml
    } else if uri == XMLNS_NAMESPACE {
        Namespace::Xmlns
    } else {
        Namespace::Other
    }
}

#[derive(Clone, Copy)]
struct Place {
    ns: Namespace,
    uri: u32,
}

const UNDECLARED_URI: u32 = u32::MAX;

#[derive(Default)]
struct NamespaceScope {
    declared: HashMap<String, Vec<u32>>,
    uris: HashMap<String, u32>,
    kinds: Vec<Namespace>,
}

impl NamespaceScope {
    fn declares(key: &str) -> Option<&str> {
        if key == "xmlns" {
            Some("")
        } else {
            key.strip_prefix("xmlns:")
        }
    }

    fn enter(&mut self, node: &XmlNode) -> bool {
        for (key, value) in &node.attributes {
            if let Some(prefix) = Self::declares(key) {
                let reserved = value == XML_NAMESPACE || value == XMLNS_NAMESPACE;
                let invalid = if prefix == "xml" {
                    value != XML_NAMESPACE
                } else {
                    prefix == "xmlns" || reserved || (!prefix.is_empty() && value.is_empty())
                };
                if invalid {
                    return false;
                }
            }
        }
        for (key, value) in &node.attributes {
            if let Some(prefix) = Self::declares(key) {
                let uri_id = if let Some(&existing) = self.uris.get(value) {
                    existing
                } else {
                    let id = self.kinds.len() as u32;
                    self.uris.insert(value.clone(), id);
                    self.kinds.push(known_namespace(value));
                    id
                };
                self.declared
                    .entry(prefix.to_string())
                    .or_default()
                    .push(uri_id);
            }
        }
        true
    }

    fn leave(&mut self, node: &XmlNode) {
        for (key, _) in &node.attributes {
            if let Some(prefix) = Self::declares(key)
                && let Some(stack) = self.declared.get_mut(prefix)
            {
                stack.pop();
            }
        }
    }

    fn of(&self, name: &str, element: bool) -> Place {
        let colon = name.find(':');
        if colon.is_none() && !element {
            return Place {
                ns: Namespace::None,
                uri: 0,
            };
        }
        let prefix = match colon {
            Some(c) => &name[..c],
            None => "",
        };
        if prefix == "xml" {
            return Place {
                ns: Namespace::Xml,
                uri: 0,
            };
        }
        if prefix == "xmlns" {
            return Place {
                ns: Namespace::Xmlns,
                uri: 0,
            };
        }
        if let Some(stack) = self.declared.get(prefix)
            && let Some(&uri) = stack.last()
        {
            return Place {
                ns: self.kinds[uri as usize],
                uri,
            };
        }
        if prefix.is_empty() {
            return Place {
                ns: Namespace::None,
                uri: 0,
            };
        }
        if prefix == "ttm" {
            Place {
                ns: Namespace::TtmlMetadata,
                uri: 0,
            }
        } else {
            Place {
                ns: Namespace::Other,
                uri: UNDECLARED_URI,
            }
        }
    }
}

fn xml_char(cp: u32) -> bool {
    cp == 0x9
        || cp == 0xA
        || cp == 0xD
        || (0x20..=0xD7FF).contains(&cp)
        || (0xE000..=0xFFFD).contains(&cp)
        || (0x10000..=0x10_FFFF).contains(&cp)
}

fn code_point_at(s: &str, i: usize) -> (u32, usize) {
    match s.get(i..).and_then(|tail| tail.chars().next()) {
        Some(ch) => (ch as u32, ch.len_utf8()),
        None => (0, 0),
    }
}

fn name_start_char(cp: u32) -> bool {
    cp == ':' as u32
        || cp == '_' as u32
        || (b'A' as u32..=b'Z' as u32).contains(&cp)
        || (b'a' as u32..=b'z' as u32).contains(&cp)
        || (0xC0..=0xD6).contains(&cp)
        || (0xD8..=0xF6).contains(&cp)
        || (0xF8..=0x2FF).contains(&cp)
        || (0x370..=0x37D).contains(&cp)
        || (0x37F..=0x1FFF).contains(&cp)
        || (0x200C..=0x200D).contains(&cp)
        || (0x2070..=0x218F).contains(&cp)
        || (0x2C00..=0x2FEF).contains(&cp)
        || (0x3001..=0xD7FF).contains(&cp)
        || (0xF900..=0xFDCF).contains(&cp)
        || (0xFDF0..=0xFFFD).contains(&cp)
        || (0x10000..=0xEFFFF).contains(&cp)
}

fn name_char(cp: u32) -> bool {
    name_start_char(cp)
        || cp == '-' as u32
        || cp == '.' as u32
        || (b'0' as u32..=b'9' as u32).contains(&cp)
        || cp == 0xB7
        || (0x300..=0x36F).contains(&cp)
        || (0x203F..=0x2040).contains(&cp)
}

fn xml_name(text: &str) -> bool {
    let mut chars = text.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !name_start_char(first as u32) {
        return false;
    }
    chars.all(|c| name_char(c as u32))
}

fn qualified_name(name: &str) -> bool {
    match name.find(':') {
        None => xml_name(name),
        Some(colon) => {
            let local = &name[colon + 1..];
            xml_name(&name[..colon]) && xml_name(local) && !local.contains(':')
        }
    }
}

fn character_reference(reference: &str) -> Option<u32> {
    let rest = reference.strip_prefix('#')?;
    let (hex, digits) = match rest.strip_prefix('x') {
        Some(d) => (true, d),
        None => (false, rest),
    };
    if digits.is_empty() {
        return None;
    }
    let mut cp: u32 = 0;
    for b in digits.bytes() {
        let v = match b {
            b'0'..=b'9' => i32::from(b - b'0'),
            b'a'..=b'f' if hex => i32::from(b - b'a') + 10,
            b'A'..=b'F' if hex => i32::from(b - b'A') + 10,
            _ => return None,
        };
        cp = cp
            .saturating_mul(if hex { 16 } else { 10 })
            .saturating_add(v as u32)
            .min(0x11_0000);
    }
    xml_char(cp).then_some(cp)
}

fn references_written(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'&' {
            i += 1;
            continue;
        }
        let Some(semi_rel) = bytes[i..].iter().position(|&b| b == b';') else {
            return false;
        };
        let semi = i + semi_rel;
        let reference = &text[i + 1..semi];
        let valid = if reference.starts_with('#') {
            character_reference(reference).is_some()
        } else {
            xml_name(reference)
        };
        if !valid {
            return false;
        }
        i = semi + 1;
    }
    true
}

fn tokens(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != ' ' || (!out.is_empty() && chars.peek().is_some_and(|&next| next != ' ')) {
            out.push(ch);
        }
    }
    out
}

fn pubid_char(b: u8) -> bool {
    matches!(b, b' ' | b'\r' | b'\n' | b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9')
        || b"-'()+,./:=?;!*#@$_%".contains(&b)
}

fn replacement_text(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = String::with_capacity(value.len());
    let mut i = 0;
    while i < bytes.len() {
        if value[i..].starts_with("&#")
            && let Some(semi_rel) = value[i..].find(';')
            && let Some(cp) = character_reference(&value[i + 1..i + semi_rel])
            && let Some(ch) = char::from_u32(cp)
        {
            out.push(ch);
            i += semi_rel + 1;
        } else if bytes[i] == b'\r' {
            out.push('\n');
            i += if value[i..].starts_with("\r\n") { 2 } else { 1 };
        } else if let Some(ch) = value[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

fn line_start_in(raw: &str, at: usize) -> usize {
    raw[..at]
        .rfind(['\r', '\n'])
        .map_or(0, |break_at| break_at + 1)
}

fn spend_budget(expansion_left: &mut usize, over_budget: &mut bool, bytes: usize) -> bool {
    let cost = bytes.max(1);
    if cost > *expansion_left {
        *over_budget = true;
        return false;
    }
    *expansion_left -= cost;
    true
}

type Entities = BTreeMap<String, Option<Arc<str>>>;

fn recursive(entities: &Entities, sign: u8) -> bool {
    const UNSEEN: u8 = 0;
    const ON_PATH: u8 = 1;
    const DONE: u8 = 2;
    let mut state: BTreeMap<&str, u8> = BTreeMap::new();
    for root in entities.keys() {
        if *state.get(root.as_str()).unwrap_or(&UNSEEN) != UNSEEN {
            continue;
        }
        state.insert(root.as_str(), ON_PATH);
        let mut path: Vec<(&str, usize)> = vec![(root.as_str(), 0)];
        while let Some(&(entity, at)) = path.last() {
            let text = entities
                .get(entity)
                .and_then(|v| v.as_deref())
                .unwrap_or("");
            let bytes = text.as_bytes();
            let i = bytes[at..].iter().position(|&b| b == sign).map(|r| at + r);
            let semi = i.and_then(|pos| {
                bytes[pos..]
                    .iter()
                    .position(|&b| b == b';')
                    .map(|r| pos + r)
            });
            let (Some(i), Some(semi)) = (i, semi) else {
                state.insert(entity, DONE);
                path.pop();
                continue;
            };
            let again = bytes[i + 1..]
                .iter()
                .position(|&b| b == sign)
                .map(|r| i + 1 + r);
            if let Some(again_pos) = again
                && again_pos < semi
            {
                if let Some(top) = path.last_mut() {
                    top.1 = again_pos;
                }
                continue;
            }
            if let Some(top) = path.last_mut() {
                top.1 = semi + 1;
            }
            let next_name = &text[i + 1..semi];
            let Some((next_key, _)) = entities.get_key_value(next_name) else {
                continue;
            };
            let seen = state.entry(next_key.as_str()).or_insert(UNSEEN);
            if *seen == ON_PATH {
                return true;
            }
            if *seen == UNSEEN {
                *seen = ON_PATH;
                path.push((next_key.as_str(), 0));
            }
        }
    }
    false
}

fn undeclared(entities: &Entities, sign: u8) -> bool {
    for text in entities.values() {
        let t = text.as_deref().unwrap_or("");
        let bytes = t.as_bytes();
        let mut i = 0;
        while let Some(rel) = bytes[i..].iter().position(|&b| b == sign) {
            let pos = i + rel;
            let Some(semi_rel) = bytes[pos..].iter().position(|&b| b == b';') else {
                break;
            };
            let semi = pos + semi_rel;
            let entity = &t[pos + 1..semi];
            if entity.as_bytes().contains(&sign) || entity.starts_with('#') {
                i = pos + 1;
                continue;
            }
            let predefined =
                sign == b'&' && matches!(entity, "lt" | "gt" | "amp" | "quot" | "apos");
            if !predefined && !entities.contains_key(entity) {
                return true;
            }
            i = semi + 1;
        }
    }
    false
}

fn entity_reference(raw: &str) -> Option<usize> {
    let bytes = raw.as_bytes();
    let mut i = 0;
    while let Some(rel) = bytes[i..].iter().position(|&b| b == b'&') {
        let pos = i + rel;
        let semi_rel = bytes[pos..].iter().position(|&b| b == b';')?;
        let semi = pos + semi_rel;
        let entity = &raw[pos + 1..semi];
        if !entity.starts_with('#') && !matches!(entity, "lt" | "gt" | "amp" | "quot" | "apos") {
            return Some(pos);
        }
        i = pos + 1;
    }
    None
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LiteralKind {
    System,
    Pubid,
    AttValue,
    EntityValue,
}

struct Input {
    text: Arc<str>,
    reference: usize,
    resume: usize,
    line: usize,
    depth: usize,
    entity: String,
}

struct AttributeDeclaration {
    tokenized: bool,
    value: Option<String>,
}

pub(crate) struct XmlReader {
    s: Arc<str>,
    pos: usize,
    line: usize,
    next_id: usize,
    nodes_left: usize,
    expansion_left: usize,
    over_budget: bool,
    other_encoding: bool,
    standalone: bool,
    declarations: bool,
    complete: bool,
    entities: Entities,
    parameters: Entities,
    attributes: BTreeMap<String, BTreeMap<String, AttributeDeclaration>>,
    inputs: Vec<Input>,
    start: usize,
    doctype: bool,
    doctype_name: Option<String>,
    scope: NamespaceScope,
}

impl XmlReader {
    pub(crate) fn new(text: &str) -> Self {
        Self {
            s: Arc::from(text),
            pos: 0,
            line: 1,
            next_id: 1,
            nodes_left: text.len() / TTML_BYTES_PER_NODE + 4096,
            expansion_left: lyrics_budget(text.len()),
            over_budget: false,
            other_encoding: false,
            standalone: false,
            declarations: true,
            complete: true,
            entities: BTreeMap::new(),
            parameters: BTreeMap::new(),
            attributes: BTreeMap::new(),
            inputs: Vec::new(),
            start: 0,
            doctype: false,
            doctype_name: None,
            scope: NamespaceScope::default(),
        }
    }

    pub(crate) fn document(mut self) -> Result<XmlNode, LyricsProblem> {
        if self.s.starts_with('\u{FEFF}') {
            self.pos = 3;
        }
        self.start = self.pos;
        self.skip_misc(true)?;
        if self.at("<") && !self.at("</") {
            self.element()
        } else {
            Err(self.broken())
        }
    }

    fn alloc_id(&mut self) -> usize {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    fn at(&self, prefix: &str) -> bool {
        self.s[self.pos..].starts_with(prefix)
    }

    fn done(&self) -> bool {
        self.pos >= self.s.len()
    }

    fn cur_byte(&self) -> u8 {
        self.s.as_bytes()[self.pos]
    }

    fn advance(&mut self, n: usize) {
        let bytes = self.s.as_bytes();
        let end = bytes.len().min(self.pos + n);
        while self.pos < end {
            if self.inputs.is_empty()
                && (bytes[self.pos] == b'\n'
                    || (bytes[self.pos] == b'\r'
                        && (self.pos + 1 == bytes.len() || bytes[self.pos + 1] != b'\n')))
            {
                self.line += 1;
            }
            self.pos += 1;
        }
    }

    fn skip_space(&mut self) {
        while !self.done() && is_xml_space(self.cur_byte()) {
            self.advance(1);
        }
    }

    fn broken(&self) -> LyricsProblem {
        let rest = &self.s[self.pos.min(self.s.len())..];
        let found = rest.find(['>', '\r', '\n']).unwrap_or(rest.len());
        let mut n = found.min(40).min(rest.len());
        if n < rest.len() && rest.as_bytes()[n] == b'>' {
            n += 1;
        }
        while n > 0 && !rest.is_char_boundary(n) {
            n -= 1;
        }
        LyricsProblem::new(
            LyricsProblemKind::NotWellFormed,
            self.line,
            trim_right(&rest.as_bytes()[..n]),
        )
    }

    fn too_large(&self) -> LyricsProblem {
        LyricsProblem::new(LyricsProblemKind::TooLarge, self.line, [])
    }

    fn take_node(&mut self) -> bool {
        if self.nodes_left == 0 {
            return false;
        }
        self.nodes_left -= 1;
        true
    }

    fn spend(&mut self, bytes: usize) -> bool {
        spend_budget(&mut self.expansion_left, &mut self.over_budget, bytes)
    }

    fn declared(&self, entity: &str) -> Option<&Arc<str>> {
        self.entities.get(entity).and_then(|v| v.as_ref())
    }

    fn skip_comment(&mut self) -> bool {
        let Some(end_rel) = self.s[self.pos + 4..].find("-->") else {
            return false;
        };
        let end = self.pos + 4 + end_rel;
        let body = &self.s[self.pos + 4..end];
        if body.contains("--") || body.ends_with('-') {
            return false;
        }
        self.advance(end + 3 - self.pos);
        true
    }

    fn skip_past(&mut self, terminator: &str) -> bool {
        let Some(end_rel) = self.s[self.pos..].find(terminator) else {
            return false;
        };
        self.advance(end_rel + terminator.len());
        true
    }

    fn skip_pi(&mut self) -> bool {
        let first = self.pos == self.start && self.inputs.is_empty();
        self.advance(2);
        let Some(target) = self.name() else {
            return false;
        };
        if target.contains(':') {
            return false;
        }
        let lower = target.to_ascii_lowercase();
        if lower == "xml" && (!first || target != "xml") {
            return false;
        }
        if lower == "xml" {
            return self.xml_declaration();
        }
        if !self.at("?>") && (self.done() || !is_xml_space(self.cur_byte())) {
            return false;
        }
        self.skip_past("?>")
    }

    fn xml_decl_field(&mut self, key: &str) -> Result<Option<String>, ()> {
        let start = (self.pos, self.line);
        if self.done() || !is_xml_space(self.cur_byte()) {
            return Ok(None);
        }
        self.skip_space();
        if !self.at(key) {
            (self.pos, self.line) = start;
            return Ok(None);
        }
        self.advance(key.len());
        self.skip_space();
        if !self.at("=") {
            return Err(());
        }
        self.advance(1);
        self.skip_space();
        let quote = if self.done() { 0 } else { self.cur_byte() };
        if quote != b'"' && quote != b'\'' {
            return Err(());
        }
        let Some(close_rel) = self.s[self.pos + 1..].find(quote as char) else {
            return Err(());
        };
        let close = self.pos + 1 + close_rel;
        let value = self.s[self.pos + 1..close].to_string();
        self.advance(close + 1 - self.pos);
        Ok(Some(value))
    }

    fn xml_declaration(&mut self) -> bool {
        let Ok(Some(version)) = self.xml_decl_field("version") else {
            return false;
        };
        let Some(minor) = version.strip_prefix("1.") else {
            return false;
        };
        if minor.is_empty() || !minor.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
        let Ok(encoding) = self.xml_decl_field("encoding") else {
            return false;
        };
        if let Some(enc) = encoding {
            if enc.is_empty()
                || !enc.as_bytes()[0].is_ascii_alphabetic()
                || !enc
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
            {
                return false;
            }
            if !enc.eq_ignore_ascii_case("utf-8") {
                self.other_encoding = true;
                return false;
            }
        }
        let Ok(standalone) = self.xml_decl_field("standalone") else {
            return false;
        };
        if let Some(sa) = standalone {
            if sa != "yes" && sa != "no" {
                return false;
            }
            self.standalone = sa == "yes";
        }
        self.skip_space();
        if !self.at("?>") {
            return false;
        }
        self.advance(2);
        true
    }

    fn skip_misc(&mut self, prolog: bool) -> Result<(), LyricsProblem> {
        loop {
            self.skip_space();
            let start = (self.pos, self.line);
            let ok = if self.at("<?") {
                self.skip_pi()
            } else if self.at("<!--") {
                self.skip_comment()
            } else if self.at("<!DOCTYPE") {
                let mut ok = prolog && !self.doctype;
                self.doctype = true;
                if ok {
                    self.advance(9);
                    ok = !self.done() && is_xml_space(self.cur_byte());
                    self.skip_space();
                    if ok {
                        self.doctype_name = self.name();
                    }
                    ok = ok && self.doctype_name.is_some();
                }
                if ok && self.space() {
                    if self.at("SYSTEM") || self.at("PUBLIC") {
                        ok = self.external_id(false);
                        self.complete = false;
                    }
                    self.skip_space();
                }
                if ok && self.at("[") {
                    self.advance(1);
                    self.skip_space();
                    while ok {
                        if self.done() && !self.inputs.is_empty() {
                            self.leave_entity();
                            self.skip_space();
                            continue;
                        }
                        if self.at("]") && self.inputs.is_empty() {
                            break;
                        }
                        if self.done() || self.at("]") {
                            ok = false;
                        } else if self.at("<!--") {
                            ok = self.skip_comment();
                        } else if self.at("<?") {
                            ok = self.skip_pi();
                        } else if self.at("%") {
                            let reference = self.pos;
                            self.advance(1);
                            let from = self.pos;
                            ok = self.name().is_some() && self.at(";");
                            if !ok {
                                self.skip_space();
                                continue;
                            }
                            self.advance(1);
                            let entity = self.s[from..self.pos - 1].to_string();
                            let found = self.parameters.get(&entity).cloned();
                            self.complete = false;
                            if self.standalone && found.is_none() {
                                ok = false;
                            } else if !self.declarations
                                || found.as_ref().and_then(|v| v.as_ref()).is_none()
                            {
                                self.declarations = self.declarations && self.standalone;
                            } else if self.inputs.iter().any(|inp| inp.entity == entity) {
                                ok = false;
                            } else if let Some(Some(replacement)) = found {
                                if self.inputs.len() >= MAX_TTML_DEPTH
                                    || !self.spend(replacement.len())
                                {
                                    self.over_budget = true;
                                    ok = false;
                                } else {
                                    let outer = Arc::clone(&self.s);
                                    self.inputs.push(Input {
                                        text: outer,
                                        reference,
                                        resume: self.pos,
                                        line: self.line,
                                        depth: 0,
                                        entity,
                                    });
                                    self.s = replacement;
                                    self.pos = 0;
                                }
                            } else {
                                ok = false;
                            }
                        } else {
                            ok = self.markup_declaration();
                        }
                        self.skip_space();
                    }
                    ok = ok
                        && !recursive(&self.entities, b'&')
                        && !recursive(&self.parameters, b'%');
                    if self.complete || self.standalone {
                        ok = ok
                            && !undeclared(&self.entities, b'&')
                            && (!self.standalone || !undeclared(&self.parameters, b'%'));
                    }
                    if ok {
                        self.advance(1);
                    }
                    self.skip_space();
                }
                ok = ok && self.at(">");
                if ok {
                    self.advance(1);
                }
                ok
            } else {
                return Ok(());
            };
            if !ok {
                self.leave_entities();
            }
            if !ok && self.other_encoding {
                return Err(LyricsProblem::new(LyricsProblemKind::NotUtf8, start.1, []));
            }
            if !ok && self.over_budget {
                return Err(self.too_large());
            }
            if !ok {
                (self.pos, self.line) = start;
                return Err(self.broken());
            }
        }
    }

    fn markup_declaration(&mut self) -> bool {
        let ok = if self.keyword("<!ELEMENT") {
            self.space() && self.qname() && self.space() && self.content_spec()
        } else if self.keyword("<!ATTLIST") {
            self.attlist_declaration()
        } else if self.keyword("<!ENTITY") {
            self.entity_declaration()
        } else if self.keyword("<!NOTATION") {
            self.space() && self.ncname() && self.space() && self.external_id(true)
        } else {
            false
        };
        self.skip_space();
        ok && self.keyword(">")
    }

    fn qname(&mut self) -> bool {
        self.name().is_some_and(|n| qualified_name(&n))
    }

    fn ncname(&mut self) -> bool {
        self.name().is_some_and(|n| !n.contains(':'))
    }

    fn keyword(&mut self, word: &str) -> bool {
        if !self.at(word) {
            return false;
        }
        self.advance(word.len());
        true
    }

    fn space(&mut self) -> bool {
        let any = !self.done() && is_xml_space(self.cur_byte());
        self.skip_space();
        any
    }

    fn quoted(&mut self, literal: LiteralKind) -> bool {
        if self.done() || (self.cur_byte() != b'"' && self.cur_byte() != b'\'') {
            return false;
        }
        let quote = self.cur_byte() as char;
        let Some(close_rel) = self.s[self.pos + 1..].find(quote) else {
            return false;
        };
        let close = self.pos + 1 + close_rel;
        let text = &self.s[self.pos + 1..close];
        let written = match literal {
            LiteralKind::Pubid => text.bytes().all(pubid_char),
            LiteralKind::AttValue => !text.contains('<') && references_written(text),
            LiteralKind::EntityValue => !text.contains('%') && references_written(text),
            LiteralKind::System => true,
        };
        if !written {
            return false;
        }
        self.advance(close + 1 - self.pos);
        true
    }

    fn nmtoken(&mut self) -> bool {
        let from = self.pos;
        while !self.done() {
            let (cp, len) = code_point_at(&self.s, self.pos);
            if !name_char(cp) {
                break;
            }
            self.advance(len);
        }
        self.pos != from
    }

    fn external_id(&mut self, notation: bool) -> bool {
        if self.keyword("SYSTEM") {
            return self.space() && self.quoted(LiteralKind::System);
        }
        if !self.keyword("PUBLIC") || !self.space() || !self.quoted(LiteralKind::Pubid) {
            return false;
        }
        let mark = (self.pos, self.line);
        if self.space() && self.quoted(LiteralKind::System) {
            return true;
        }
        (self.pos, self.line) = mark;
        notation
    }

    fn content_spec(&mut self) -> bool {
        if self.keyword("EMPTY") || self.keyword("ANY") {
            return true;
        }
        if !self.keyword("(") {
            return false;
        }
        self.skip_space();
        if !self.keyword("#PCDATA") {
            return self.content_group(1);
        }
        let mut names = false;
        self.skip_space();
        while self.keyword("|") {
            self.skip_space();
            if !self.qname() {
                return false;
            }
            names = true;
            self.skip_space();
        }
        if !self.keyword(")") {
            return false;
        }
        self.keyword("*") || !names
    }

    fn content_group(&mut self, depth: usize) -> bool {
        if depth > MAX_TTML_DEPTH {
            return false;
        }
        let mut separator: u8 = 0;
        loop {
            if self.keyword("(") {
                self.skip_space();
                if !self.content_group(depth + 1) {
                    return false;
                }
            } else if !self.qname() {
                return false;
            } else {
                self.occurrence();
            }
            self.skip_space();
            if self.keyword(")") {
                break;
            }
            let c = if self.done() { 0 } else { self.cur_byte() };
            if (c != b'|' && c != b',') || (separator != 0 && c != separator) {
                return false;
            }
            separator = c;
            self.advance(1);
            self.skip_space();
        }
        self.occurrence();
        true
    }

    fn occurrence(&mut self) {
        if !self.done() && matches!(self.cur_byte(), b'?' | b'*' | b'+') {
            self.advance(1);
        }
    }

    fn attlist_declaration(&mut self) -> bool {
        if !self.space() {
            return false;
        }
        let Some(element) = self.name() else {
            return false;
        };
        if !qualified_name(&element) {
            return false;
        }
        loop {
            let spaced = self.space();
            if self.at(">") {
                return true;
            }
            let attribute = if spaced { self.name() } else { None };
            let Some(attribute) = attribute else {
                return false;
            };
            if !qualified_name(&attribute) || !self.space() {
                return false;
            }
            let tokenized = !self.at("CDATA");
            if !self.attribute_type() || !self.space() {
                return false;
            }
            let mut value = None;
            if !self.keyword("#REQUIRED") && !self.keyword("#IMPLIED") {
                if self.keyword("#FIXED") && !self.space() {
                    return false;
                }
                let literal = self.pos;
                if !self.quoted(LiteralKind::AttValue) {
                    return false;
                }
                if self.declarations {
                    let raw = self.s[literal + 1..self.pos - 1].to_string();
                    let Ok(decoded) = self.decode(&raw, true, 0) else {
                        return false;
                    };
                    value = Some(if tokenized { tokens(&decoded) } else { decoded });
                }
            }
            if self.declarations {
                self.attributes
                    .entry(element.clone())
                    .or_default()
                    .entry(attribute)
                    .or_insert(AttributeDeclaration { tokenized, value });
            }
        }
    }

    fn attribute_type(&mut self) -> bool {
        for ty in [
            "CDATA", "IDREFS", "IDREF", "ID", "ENTITIES", "ENTITY", "NMTOKENS", "NMTOKEN",
        ] {
            if self.keyword(ty) {
                return true;
            }
        }
        let notation = self.keyword("NOTATION");
        if notation && !self.space() {
            return false;
        }
        if !self.keyword("(") {
            return false;
        }
        loop {
            self.skip_space();
            if if notation {
                !self.ncname()
            } else {
                !self.nmtoken()
            } {
                return false;
            }
            self.skip_space();
            if self.keyword(")") {
                return true;
            }
            if !self.keyword("|") {
                return false;
            }
        }
    }

    fn entity_declaration(&mut self) -> bool {
        if !self.space() {
            return false;
        }
        let parameter = self.keyword("%");
        if parameter && !self.space() {
            return false;
        }
        let Some(entity) = self.name() else {
            return false;
        };
        if entity.contains(':') || !self.space() {
            return false;
        }
        let predefined = if parameter {
            None
        } else {
            match entity.as_str() {
                "lt" => Some('<' as u32),
                "amp" => Some('&' as u32),
                "gt" => Some('>' as u32),
                "apos" => Some('\'' as u32),
                "quot" => Some('"' as u32),
                _ => None,
            }
        };
        let declare = |text: Option<String>, this: &mut Self| -> bool {
            if let Some(cp) = predefined {
                let r = text.as_deref().unwrap_or("");
                let reference = r
                    .strip_prefix("&#")
                    .and_then(|s| s.strip_suffix(';'))
                    .is_some_and(|inner| character_reference(&format!("#{inner}")) == Some(cp));
                return reference
                    || (cp != '<' as u32
                        && cp != '&' as u32
                        && r.len() == 1
                        && u32::from(r.as_bytes()[0]) == cp);
            }
            if !this.declarations {
                return true;
            }
            let val = text.map(Arc::<str>::from);
            if parameter {
                this.parameters.entry(entity.clone()).or_insert(val);
            } else {
                this.entities.entry(entity.clone()).or_insert(val);
            }
            true
        };
        let literal = self.pos;
        if self.quoted(LiteralKind::EntityValue) {
            let value = replacement_text(&self.s[literal + 1..self.pos - 1]);
            return declare(Some(value), self);
        }
        if !self.external_id(false) || !declare(None, self) {
            return false;
        }
        let mark = (self.pos, self.line);
        if !parameter && self.space() && self.keyword("NDATA") {
            return self.space() && self.ncname();
        }
        (self.pos, self.line) = mark;
        true
    }

    fn name(&mut self) -> Option<String> {
        let from = self.pos;
        while !self.done() {
            let (cp, len) = code_point_at(&self.s, self.pos);
            let ok = if self.pos == from {
                name_start_char(cp)
            } else {
                name_char(cp)
            };
            if !ok {
                break;
            }
            self.advance(len);
        }
        (self.pos != from).then(|| self.s[from..self.pos].to_string())
    }

    fn decode(&mut self, raw: &str, attribute: bool, depth: usize) -> Result<String, usize> {
        let bytes = raw.as_bytes();
        let mut out = String::with_capacity(raw.len());
        let mut i = 0;
        while i < bytes.len() {
            if attribute && matches!(bytes[i], b'\t' | b'\n' | b'\r') {
                if depth == 0 && raw[i..].starts_with("\r\n") {
                    i += 1;
                }
                out.push(' ');
                i += 1;
                continue;
            }
            if bytes[i] != b'&' {
                let Some(ch) = raw[i..].chars().next() else {
                    break;
                };
                out.push(ch);
                i += ch.len_utf8();
                continue;
            }
            let Some(semi_rel) = bytes[i..].iter().position(|&b| b == b';') else {
                return Err(i);
            };
            let semi = i + semi_rel;
            let entity = &raw[i + 1..semi];
            match entity {
                "lt" => out.push('<'),
                "gt" => out.push('>'),
                "amp" => out.push('&'),
                "quot" => out.push('"'),
                "apos" => out.push('\''),
                _ => {
                    if let Some(ch) = character_reference(entity).and_then(char::from_u32) {
                        out.push(ch);
                    } else if attribute
                        && let Some(text) = self.declared(entity).cloned()
                        && !text.contains('<')
                        && depth < MAX_TTML_DEPTH
                        && self.spend(text.len())
                    {
                        let inner = self.decode(&text, true, depth + 1).map_err(|_| i)?;
                        out.push_str(&inner);
                    } else {
                        return Err(i);
                    }
                }
            }
            i = semi + 1;
        }
        Ok(out)
    }

    fn leave_entity(&mut self) {
        if let Some(outer) = self.inputs.pop() {
            self.s = outer.text;
            self.pos = outer.resume;
            self.line = outer.line;
        }
    }

    fn leave_entities(&mut self) {
        if self.inputs.is_empty() {
            return;
        }
        let outer = self.inputs.remove(0);
        self.inputs.clear();
        self.s = outer.text;
        self.pos = outer.reference;
        self.line = outer.line;
    }

    fn element(&mut self) -> Result<XmlNode, LyricsProblem> {
        let mut root = self.element_tree();
        if let Err(ref mut err) = root
            && !self.inputs.is_empty()
        {
            self.leave_entities();
            if err.kind != LyricsProblemKind::TooLarge {
                err.excerpt = self.broken().excerpt;
            }
        }
        root
    }

    fn element_tree(&mut self) -> Result<XmlNode, LyricsProblem> {
        let mut open: Vec<XmlNode> = Vec::new();
        loop {
            if self.done()
                && self
                    .inputs
                    .last()
                    .is_some_and(|inp| open.len() == inp.depth)
            {
                self.leave_entity();
                continue;
            }
            if self.done() {
                return Err(self.broken());
            }
            let line = self.line;
            if self.at("</") {
                let start = (self.pos, self.line);
                self.advance(2);
                let closing = self.name();
                self.skip_space();
                let invalid = closing.as_deref() != open.last().map(|n| n.name.as_str())
                    || !self.at(">")
                    || self
                        .inputs
                        .last()
                        .is_some_and(|inp| open.len() <= inp.depth);
                if invalid {
                    (self.pos, self.line) = start;
                    return Err(self.broken());
                }
                self.advance(1);
                let Some(node) = open.pop() else {
                    (self.pos, self.line) = start;
                    return Err(self.broken());
                };
                self.scope.leave(&node);
                if let Some(parent) = open.last_mut() {
                    parent.children.push(node);
                } else {
                    self.skip_misc(false)?;
                    if !self.done() {
                        return Err(self.broken());
                    }
                    return Ok(node);
                }
            } else if self.at("<!--") || self.at("<?") {
                let start = (self.pos, self.line);
                let ok = if self.at("<?") {
                    self.skip_pi()
                } else {
                    self.skip_comment()
                };
                if !ok {
                    (self.pos, self.line) = start;
                    return Err(self.broken());
                }
            } else if self.at("<![CDATA[") {
                let start = (self.pos, self.line);
                self.advance(9);
                let end = self.s[self.pos..].find("]]>").map(|r| self.pos + r);
                let Some(end) = end else {
                    (self.pos, self.line) = start;
                    return Err(self.broken());
                };
                if open.is_empty() {
                    (self.pos, self.line) = start;
                    return Err(self.broken());
                }
                if !self.take_node() {
                    return Err(self.too_large());
                }
                let text = self.s[self.pos..end].to_string();
                let id = self.alloc_id();
                if let Some(parent) = open.last_mut() {
                    parent.children.push(XmlNode::new_text(id, text, line));
                } else {
                    (self.pos, self.line) = start;
                    return Err(self.broken());
                }
                self.advance(end + 3 - self.pos);
            } else if self.at("<") {
                let start = (self.pos, self.line);
                if open.len() >= MAX_TTML_DEPTH {
                    let mut problem = self.broken();
                    problem.kind = LyricsProblemKind::TooDeep;
                    return Err(problem);
                }
                if !self.take_node() {
                    return Err(self.too_large());
                }
                self.advance(1);
                let Some(tag) = self.name() else {
                    (self.pos, self.line) = start;
                    return Err(self.broken());
                };
                if !qualified_name(&tag) {
                    (self.pos, self.line) = start;
                    return Err(self.broken());
                }
                if open.is_empty()
                    && self
                        .doctype_name
                        .as_deref()
                        .is_some_and(|expected| tag != expected)
                {
                    (self.pos, self.line) = start;
                    return Err(self.broken());
                }
                let id = self.alloc_id();
                let mut node = XmlNode::new_element(id, tag, line);
                let mut empty = false;
                loop {
                    self.skip_space();
                    if self.at("/>") {
                        self.advance(2);
                        empty = true;
                        break;
                    }
                    if self.at(">") {
                        self.advance(1);
                        break;
                    }
                    let attr_start = (self.pos, self.line);
                    let key = self.name();
                    self.skip_space();
                    let Some(key) = key else {
                        (self.pos, self.line) = attr_start;
                        return Err(self.broken());
                    };
                    if !qualified_name(&key) || !self.at("=") {
                        (self.pos, self.line) = attr_start;
                        return Err(self.broken());
                    }
                    self.advance(1);
                    self.skip_space();
                    let quote = if self.done() { 0 } else { self.cur_byte() };
                    let end = if quote == b'"' || quote == b'\'' {
                        self.s[self.pos + 1..]
                            .find(quote as char)
                            .map(|r| self.pos + 1 + r)
                    } else {
                        None
                    };
                    let Some(end) = end else {
                        (self.pos, self.line) = attr_start;
                        return Err(self.broken());
                    };
                    let raw = self.s[self.pos + 1..end].to_string();
                    if raw.contains('<') {
                        (self.pos, self.line) = attr_start;
                        return Err(self.broken());
                    }
                    let value = match self.decode(&raw, true, 0) {
                        Ok(v) => v,
                        Err(err_at) => {
                            if self.over_budget {
                                return Err(self.too_large());
                            }
                            let from = line_start_in(&raw, err_at);
                            if from > 0 {
                                self.advance(1 + from);
                            } else {
                                (self.pos, self.line) = attr_start;
                            }
                            return Err(self.broken());
                        }
                    };
                    node.attributes.push((key, value));
                    node.attribute_lines.push(self.line);
                    self.advance(end + 1 - self.pos);
                    if !self.done()
                        && !is_xml_space(self.cur_byte())
                        && !self.at(">")
                        && !self.at("/>")
                    {
                        return Err(self.broken());
                    }
                }

                let mut keys: Vec<&str> = node.attributes.iter().map(|(k, _)| k.as_str()).collect();
                keys.sort_unstable();
                if keys.windows(2).any(|w| w[0] == w[1]) {
                    (self.pos, self.line) = start;
                    return Err(self.broken());
                }

                let existing_keys: Vec<String> = if self.attributes.contains_key(&node.name) {
                    keys.into_iter().map(String::from).collect()
                } else {
                    Vec::new()
                };

                if let Some(declared_attrs) = self.attributes.get(&node.name) {
                    if !spend_budget(
                        &mut self.expansion_left,
                        &mut self.over_budget,
                        declared_attrs.len(),
                    ) {
                        return Err(self.too_large());
                    }
                    for (key, value) in &mut node.attributes {
                        if let Some(decl) = declared_attrs.get(key)
                            && decl.tokenized
                        {
                            *value = tokens(value);
                        }
                    }
                    let entry_overhead = std::mem::size_of::<(String, String)>()
                        + std::mem::size_of::<usize>()
                        + std::mem::size_of::<Namespace>();
                    for (attr_name, decl) in declared_attrs {
                        if let Some(ref default_val) = decl.value
                            && existing_keys.binary_search(attr_name).is_err()
                        {
                            let cost = attr_name.len() + default_val.len() + entry_overhead;
                            if !spend_budget(&mut self.expansion_left, &mut self.over_budget, cost)
                            {
                                return Err(self.too_large());
                            }
                            node.attributes
                                .push((attr_name.clone(), default_val.clone()));
                            node.attribute_lines.push(line);
                        }
                    }
                }

                if node.name.starts_with("xmlns:") || !self.scope.enter(&node) {
                    (self.pos, self.line) = start;
                    return Err(self.broken());
                }

                let mut expanded: Vec<(Namespace, u32, &str)> =
                    Vec::with_capacity(node.attributes.len());
                for (key, _) in &node.attributes {
                    let place = self.scope.of(key, false);
                    if place.uri == UNDECLARED_URI {
                        self.scope.leave(&node);
                        (self.pos, self.line) = start;
                        return Err(self.broken());
                    }
                    node.attribute_namespaces.push(place.ns);
                    expanded.push((
                        place.ns,
                        if place.ns == Namespace::Other {
                            place.uri
                        } else {
                            0
                        },
                        local_name(key),
                    ));
                }
                let place = self.scope.of(&node.name, true);
                if place.uri == UNDECLARED_URI {
                    self.scope.leave(&node);
                    (self.pos, self.line) = start;
                    return Err(self.broken());
                }
                node.ns = place.ns;
                expanded.sort_unstable();
                if expanded.windows(2).any(|w| w[0] == w[1]) {
                    self.scope.leave(&node);
                    (self.pos, self.line) = start;
                    return Err(self.broken());
                }

                if empty {
                    self.scope.leave(&node);
                }
                if !empty {
                    open.push(node);
                } else if let Some(parent) = open.last_mut() {
                    parent.children.push(node);
                } else {
                    self.skip_misc(false)?;
                    if !self.done() {
                        return Err(self.broken());
                    }
                    return Ok(node);
                }
            } else {
                let start = (self.pos, self.line);
                let end = self.s[self.pos..]
                    .find('<')
                    .map_or(self.s.len(), |r| self.pos + r);
                let mut raw = self.s[self.pos..end].to_string();
                if let Some(reference) = entity_reference(&raw) {
                    let Some(semi_rel) = raw[reference..].find(';') else {
                        self.advance(line_start_in(&raw, reference));
                        return Err(self.broken());
                    };
                    let semi = reference + semi_rel;
                    let entity = raw[reference + 1..semi].to_string();
                    let text = self.declared(&entity).cloned();
                    let Some(replacement) = text else {
                        self.advance(line_start_in(&raw, reference));
                        return Err(self.broken());
                    };
                    if open.is_empty() || self.inputs.iter().any(|inp| inp.entity == entity) {
                        self.advance(line_start_in(&raw, reference));
                        return Err(self.broken());
                    }
                    if reference == 0 {
                        if self.inputs.len() >= MAX_TTML_DEPTH || !self.spend(replacement.len()) {
                            return Err(self.too_large());
                        }
                        let outer = Arc::clone(&self.s);
                        self.inputs.push(Input {
                            text: outer,
                            reference: self.pos,
                            resume: self.pos + semi + 1,
                            line: self.line,
                            depth: open.len(),
                            entity,
                        });
                        self.s = replacement;
                        self.pos = 0;
                        continue;
                    }
                    raw.truncate(reference);
                }
                if let Some(cdata_end) = raw.find("]]>") {
                    self.advance(cdata_end);
                    return Err(self.broken());
                }
                let text = match self.decode(&raw, false, 0) {
                    Ok(t) => t,
                    Err(err_at) => {
                        self.advance(line_start_in(&raw, err_at));
                        return Err(self.broken());
                    }
                };
                if open.is_empty() {
                    (self.pos, self.line) = start;
                    return Err(self.broken());
                }
                if !self.take_node() {
                    return Err(self.too_large());
                }
                let id = self.alloc_id();
                if let Some(parent) = open.last_mut() {
                    parent.children.push(XmlNode::new_text(id, text, line));
                } else {
                    (self.pos, self.line) = start;
                    return Err(self.broken());
                }
                self.advance(raw.len());
            }
        }
    }
}
