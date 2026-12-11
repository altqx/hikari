// Ported from YTSubConverter 1.6.5, Copyright (c) 2018 arcusmaximus, MIT licence (see THIRDPARTY).

use super::net::{ConvResult, U16, ascii_u16, eq_ascii, find_subslice, to_lower_invariant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeKind {
    Element,
    Text,
    CData,
    Whitespace,
}

#[derive(Clone, Debug)]
pub struct Node {
    pub kind: NodeKind,
    pub name: U16,
    pub value: U16,
    pub no_namespace: bool,
    pub attributes: Vec<(U16, U16)>,
    pub children: Vec<Node>,
}

impl Default for Node {
    fn default() -> Self {
        Self {
            kind: NodeKind::Element,
            name: Vec::new(),
            value: Vec::new(),
            no_namespace: true,
            attributes: Vec::new(),
            children: Vec::new(),
        }
    }
}

impl Node {
    pub fn local_name(&self) -> &[u16] {
        match self.name.iter().position(|&c| c == b':' as u16) {
            Some(colon) => &self.name[colon + 1..],
            None => &self.name,
        }
    }

    pub fn attribute(&self, qualified_name: &[u16]) -> Option<&[u16]> {
        self.attributes
            .iter()
            .find(|(n, _)| n.as_slice() == qualified_name)
            .map(|(_, v)| v.as_slice())
    }

    pub fn inner_text(&self) -> U16 {
        let mut out = Vec::new();
        append_inner_text(self, &mut out);
        out
    }

    pub fn child(&self, no_namespace_name: &[u16]) -> Option<&Node> {
        self.children
            .iter()
            .find(|c| c.kind == NodeKind::Element && c.no_namespace && c.name == no_namespace_name)
    }
}

fn append_inner_text(node: &Node, out: &mut U16) {
    for child in &node.children {
        if child.kind == NodeKind::Element {
            append_inner_text(child, out);
        } else {
            out.extend_from_slice(&child.value);
        }
    }
}

fn is_xml_space(c: u16) -> bool {
    c == b' ' as u16 || c == b'\t' as u16 || c == b'\r' as u16 || c == b'\n' as u16
}

fn is_name_start(c: u16) -> bool {
    (b'a' as u16..=b'z' as u16).contains(&c)
        || (b'A' as u16..=b'Z' as u16).contains(&c)
        || c == b'_' as u16
        || c == b':' as u16
        || (c >= 0xC0 && c != 0xD7 && c != 0xF7 && c != 0xFFFE && c != 0xFFFF)
}

fn is_name_char(c: u16) -> bool {
    is_name_start(c)
        || (b'0' as u16..=b'9' as u16).contains(&c)
        || c == b'-' as u16
        || c == b'.' as u16
        || c == 0xB7
}

fn append_code_point(out: &mut U16, c: u32) {
    if c < 0x10000 {
        out.push(c as u16);
        return;
    }
    let adj = c - 0x10000;
    out.push((0xD800 + (adj >> 10)) as u16);
    out.push((0xDC00 + (adj & 0x3FF)) as u16);
}

fn to_ascii_lossy(s: &[u16]) -> String {
    s.iter()
        .map(|&c| if c < 0x80 { c as u8 as char } else { '?' })
        .collect()
}

struct Scope {
    default_namespace: U16,
    prefixes: Vec<(U16, U16)>,
}

struct Parser<'a> {
    text: &'a [u16],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn new(text: &'a [u16]) -> Self {
        Self { text, pos: 0 }
    }

    fn fail<T>(&self, what: &str) -> ConvResult<T> {
        let mut line = 1usize;
        let mut column = 1usize;
        for &c in &self.text[..self.pos.min(self.text.len())] {
            if c == b'\n' as u16 {
                line += 1;
                column = 1;
            } else {
                column += 1;
            }
        }
        Err(format!("{what} Line {line}, position {column}."))
    }

    fn starts_with(&self, ascii: &str) -> bool {
        let rest = &self.text[self.pos..];
        rest.len() >= ascii.len()
            && rest
                .iter()
                .zip(ascii.bytes())
                .all(|(&c, b)| c == u16::from(b))
    }

    fn skip_past(&mut self, end: &[u16], unclosed: &str) -> ConvResult<()> {
        let Some(at) = find_subslice(self.text, end, self.pos) else {
            return self.fail(unclosed);
        };
        self.pos = at + end.len();
        Ok(())
    }

    fn comment(&mut self) -> ConvResult<()> {
        self.pos += 4;
        let dash = ascii_u16("--");
        let Some(at) = find_subslice(self.text, &dash, self.pos) else {
            return self.fail("Unexpected end of file while parsing Comment has occurred.");
        };
        self.pos = at;
        if at + 2 >= self.text.len() || self.text[at + 2] != b'>' as u16 {
            return self
                .fail("An XML comment cannot contain '--', and '-' cannot be the last character.");
        }
        self.pos = at + 3;
        Ok(())
    }

    fn processing_instruction(&mut self) -> ConvResult<()> {
        self.pos += 2;
        let target = self.name()?;
        if eq_ascii(&to_lower_invariant(&target), "xml") {
            return self.fail(
                "Unexpected XML declaration. The XML declaration must be the first node in the document, and no whitespace characters are allowed to appear before it.",
            );
        }
        self.skip_past(
            &ascii_u16("?>"),
            "Unexpected end of file while parsing PI has occurred.",
        )
    }

    fn name(&mut self) -> ConvResult<U16> {
        if self.pos >= self.text.len() || !is_name_start(self.text[self.pos]) {
            return self.fail("Name cannot begin with this character.");
        }
        let start = self.pos;
        while self.pos < self.text.len() && is_name_char(self.text[self.pos]) {
            self.pos += 1;
        }
        Ok(self.text[start..self.pos].to_vec())
    }

    fn skip_space(&mut self) {
        while self.pos < self.text.len() && is_xml_space(self.text[self.pos]) {
            self.pos += 1;
        }
    }

    fn reference(&mut self, out: &mut U16) -> ConvResult<()> {
        self.pos += 1;
        let Some(rel_end) = self.text[self.pos..].iter().position(|&c| c == b';' as u16) else {
            return self.fail("An error occurred while parsing EntityName.");
        };
        let end = self.pos + rel_end;
        let r = &self.text[self.pos..end];
        if r.first() == Some(&(b'#' as u16)) {
            let hex = r.len() > 1 && r[1] == b'x' as u16;
            let digits = &r[if hex { 2 } else { 1 }..];
            if digits.is_empty() {
                return self.fail("Invalid syntax for a decimal numeric entity reference.");
            }
            let mut c = 0u32;
            for &d in digits {
                let v = if (b'0' as u16..=b'9' as u16).contains(&d) {
                    Some((d - b'0' as u16) as u32)
                } else if hex && (b'a' as u16..=b'f' as u16).contains(&d) {
                    Some((d - b'a' as u16 + 10) as u32)
                } else if hex && (b'A' as u16..=b'F' as u16).contains(&d) {
                    Some((d - b'A' as u16 + 10) as u32)
                } else {
                    None
                };
                let Some(v) = v else {
                    return self.fail(if hex {
                        "Invalid syntax for a hexadecimal numeric entity reference."
                    } else {
                        "Invalid syntax for a decimal numeric entity reference."
                    });
                };
                c = c * if hex { 16 } else { 10 } + v;
                if c > 0x10_FFFF {
                    return self.fail("Invalid character in the given encoding.");
                }
            }
            if c == 0 {
                return self.fail("Invalid character in the given encoding.");
            }
            append_code_point(out, c);
        } else if eq_ascii(r, "lt") {
            out.push(b'<' as u16);
        } else if eq_ascii(r, "gt") {
            out.push(b'>' as u16);
        } else if eq_ascii(r, "amp") {
            out.push(b'&' as u16);
        } else if eq_ascii(r, "apos") {
            out.push(b'\'' as u16);
        } else if eq_ascii(r, "quot") {
            out.push(b'"' as u16);
        } else {
            return self.fail(&format!(
                "Reference to undeclared entity '{}'.",
                to_ascii_lossy(r)
            ));
        }
        self.pos = end + 1;
        Ok(())
    }

    fn attribute_value(&mut self) -> ConvResult<U16> {
        if self.pos >= self.text.len()
            || (self.text[self.pos] != b'"' as u16 && self.text[self.pos] != b'\'' as u16)
        {
            let tok = if self.pos < self.text.len() {
                to_ascii_lossy(&self.text[self.pos..self.pos + 1])
            } else {
                String::new()
            };
            return self.fail(&format!(
                "'{tok}' is an unexpected token. The expected token is '\"' or '''."
            ));
        }
        let quote = self.text[self.pos];
        self.pos += 1;
        let mut value = Vec::new();
        loop {
            if self.pos >= self.text.len() {
                return self.fail("Unexpected end of file has occurred.");
            }
            let c = self.text[self.pos];
            if c == quote {
                self.pos += 1;
                return Ok(value);
            }
            if c == b'<' as u16 {
                return self
                    .fail("'<', hexadecimal value 0x3C, is an invalid attribute character.");
            }
            if c == b'&' as u16 {
                self.reference(&mut value)?;
                continue;
            }
            value.push(c);
            self.pos += 1;
        }
    }

    fn lookup_prefix(scopes: &[Scope], prefix: &[u16]) -> bool {
        if eq_ascii(prefix, "xml") {
            return true;
        }
        for scope in scopes.iter().rev() {
            for (p, _) in &scope.prefixes {
                if p.as_slice() == prefix {
                    return true;
                }
            }
        }
        false
    }

    fn element(&mut self, scopes: &mut Vec<Scope>) -> ConvResult<Node> {
        const MAX_XML_DEPTH: usize = 256;
        if scopes.len() > MAX_XML_DEPTH {
            return self.fail("Maximum XML nesting depth exceeded.");
        }
        self.pos += 1;
        let mut node = Node {
            name: self.name()?,
            ..Node::default()
        };
        let mut scope = Scope {
            default_namespace: scopes
                .last()
                .map_or_else(Vec::new, |s| s.default_namespace.clone()),
            prefixes: Vec::new(),
        };
        let mut self_closing = false;
        loop {
            let before = self.pos;
            self.skip_space();
            if self.pos >= self.text.len() {
                return self.fail("Unexpected end of file has occurred.");
            }
            if self.starts_with("/>") {
                self.pos += 2;
                self_closing = true;
                break;
            }
            if self.text[self.pos] == b'>' as u16 {
                self.pos += 1;
                break;
            }
            if before == self.pos {
                let tok = to_ascii_lossy(&self.text[self.pos..self.pos + 1]);
                return self.fail(&format!(
                    "'{tok}' is an unexpected token. Expecting white space."
                ));
            }
            let attr_name = self.name()?;
            self.skip_space();
            if self.pos >= self.text.len() || self.text[self.pos] != b'=' as u16 {
                let tok = if self.pos < self.text.len() {
                    to_ascii_lossy(&self.text[self.pos..self.pos + 1])
                } else {
                    String::new()
                };
                return self.fail(&format!(
                    "'{tok}' is an unexpected token. The expected token is '='."
                ));
            }
            self.pos += 1;
            self.skip_space();
            let value = self.attribute_value()?;
            if node.attributes.iter().any(|(e, _)| e == &attr_name) {
                return self.fail(&format!(
                    "'{}' is a duplicate attribute name.",
                    to_ascii_lossy(&attr_name)
                ));
            }
            if eq_ascii(&attr_name, "xmlns") {
                scope.default_namespace = value.clone();
            } else if attr_name.len() >= 6 && eq_ascii(&attr_name[..6], "xmlns:") {
                scope
                    .prefixes
                    .push((attr_name[6..].to_vec(), value.clone()));
            }
            node.attributes.push((attr_name, value));
        }
        scopes.push(scope);
        fn prefix_of(qualified: &[u16]) -> &[u16] {
            match qualified.iter().position(|&c| c == b':' as u16) {
                Some(colon) => &qualified[..colon],
                None => &[],
            }
        }
        let prefix = prefix_of(&node.name);
        if !prefix.is_empty() && !Self::lookup_prefix(scopes, prefix) {
            return self.fail(&format!(
                "'{}' is an undeclared prefix.",
                to_ascii_lossy(prefix)
            ));
        }
        for (attr_name, _) in &node.attributes {
            let attr_prefix = prefix_of(attr_name);
            if !attr_prefix.is_empty()
                && !eq_ascii(attr_prefix, "xmlns")
                && !Self::lookup_prefix(scopes, attr_prefix)
            {
                return self.fail(&format!(
                    "'{}' is an undeclared prefix.",
                    to_ascii_lossy(attr_prefix)
                ));
            }
        }
        node.no_namespace =
            prefix.is_empty() && scopes.last().is_none_or(|s| s.default_namespace.is_empty());
        if !self_closing {
            self.content(&mut node, scopes)?;
        }
        scopes.pop();
        Ok(node)
    }

    fn content(&mut self, node: &mut Node, scopes: &mut Vec<Scope>) -> ConvResult<()> {
        let mut text = Vec::new();
        let mut significant = false;
        let flush = |node: &mut Node, text: &mut U16, significant: &mut bool| {
            if text.is_empty() {
                return;
            }
            node.children.push(Node {
                kind: if *significant {
                    NodeKind::Text
                } else {
                    NodeKind::Whitespace
                },
                value: std::mem::take(text),
                ..Node::default()
            });
            *significant = false;
        };
        loop {
            if self.pos >= self.text.len() {
                return self.fail(&format!(
                    "Unexpected end of file has occurred. The following elements are not closed: {}.",
                    to_ascii_lossy(&node.name)
                ));
            }
            let c = self.text[self.pos];
            if c == b'&' as u16 {
                self.reference(&mut text)?;
                significant = true;
                continue;
            }
            if c != b'<' as u16 {
                if self.starts_with("]]>") {
                    return self.fail("']]>' is not allowed in character data.");
                }
                significant = significant || !is_xml_space(c);
                text.push(c);
                self.pos += 1;
                continue;
            }
            flush(node, &mut text, &mut significant);
            if self.starts_with("</") {
                self.pos += 2;
                let at = self.pos;
                let closing = self.name()?;
                if closing != node.name {
                    self.pos = at;
                    return self.fail(&format!(
                        "The '{}' start tag does not match the end tag of '{}'.",
                        to_ascii_lossy(&node.name),
                        to_ascii_lossy(&closing)
                    ));
                }
                self.skip_space();
                if self.pos >= self.text.len() || self.text[self.pos] != b'>' as u16 {
                    return self.fail("Unexpected end of file has occurred.");
                }
                self.pos += 1;
                return Ok(());
            }
            if self.starts_with("<!--") {
                self.comment()?;
            } else if self.starts_with("<![CDATA[") {
                self.pos += 9;
                let end_marker = ascii_u16("]]>");
                let Some(end) = find_subslice(self.text, &end_marker, self.pos) else {
                    return self.fail("Unexpected end of file while parsing CDATA has occurred.");
                };
                node.children.push(Node {
                    kind: NodeKind::CData,
                    value: self.text[self.pos..end].to_vec(),
                    ..Node::default()
                });
                self.pos = end + 3;
            } else if self.starts_with("<?") {
                self.processing_instruction()?;
            } else {
                let child = self.element(scopes)?;
                node.children.push(child);
            }
        }
    }

    fn document(&mut self) -> ConvResult<Node> {
        if self.starts_with("<?xml") && self.text.len() > 5 && is_xml_space(self.text[5]) {
            self.skip_past(
                &ascii_u16("?>"),
                "Unexpected end of file while parsing XML declaration has occurred.",
            )?;
        }
        let mut root = None;
        while self.pos < self.text.len() {
            if is_xml_space(self.text[self.pos]) {
                self.pos += 1;
            } else if self.starts_with("<!--") {
                self.comment()?;
            } else if self.starts_with("<?") {
                self.processing_instruction()?;
            } else if self.starts_with("<!DOCTYPE") {
                return Err("Document type declarations aren't supported.".to_string());
            } else if self.text[self.pos] == b'<' as u16
                && self.pos + 1 < self.text.len()
                && is_name_start(self.text[self.pos + 1])
            {
                if root.is_some() {
                    return self.fail("There are multiple root elements.");
                }
                let mut scopes = vec![Scope {
                    default_namespace: Vec::new(),
                    prefixes: Vec::new(),
                }];
                root = Some(self.element(&mut scopes)?);
            } else {
                return self.fail("Data at the root level is invalid.");
            }
        }
        match root {
            Some(node) => Ok(node),
            None => self.fail("Root element is missing."),
        }
    }
}

pub fn parse(text: &[u16]) -> ConvResult<Node> {
    Parser::new(text).document()
}
