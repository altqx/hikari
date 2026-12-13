use std::collections::BTreeSet;

use hikari_plugin_protocol::manifest::Manifest;

use crate::package::{PackageFile, PackageProblem, PackageProblemKind};

const KIB: usize = 1024;
const MIB: usize = 1024 * KIB;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Pixels {
    width: u32,
    height: u32,
}

fn big_endian(data: &[u8], at: usize, count: usize) -> u32 {
    let mut out = 0u32;
    for i in 0..count {
        out = (out << 8) | u32::from(data[at + i]);
    }
    out
}

fn format_pixels(p: Pixels) -> String {
    format!("{}x{} px", p.width, p.height)
}

fn png_pixels(data: &[u8]) -> Option<Pixels> {
    const SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1A\n";
    if !data.starts_with(SIGNATURE)
        || data.len() < 24
        || big_endian(data, 8, 4) != 13
        || &data[12..16] != b"IHDR"
    {
        return None;
    }
    Some(Pixels {
        width: big_endian(data, 16, 4),
        height: big_endian(data, 20, 4),
    })
}

fn jpeg_signature(data: &[u8]) -> bool {
    data.len() >= 3 && data[0] == 0xFF && data[1] == 0xD8 && data[2] == 0xFF
}

fn is_start_of_frame(marker: u8) -> bool {
    (0xC0..=0xCF).contains(&marker) && marker != 0xC4 && marker != 0xC8 && marker != 0xCC
}

fn jpeg_pixels(data: &[u8]) -> Option<Pixels> {
    let mut at = 2usize;
    while at + 2 <= data.len() {
        if data[at] != 0xFF {
            return None;
        }
        let marker = data[at + 1];
        if marker == 0xFF {
            at += 1;
            continue;
        }
        at += 2;
        if marker == 0x01 || (0xD0..=0xD8).contains(&marker) {
            continue;
        }
        if marker == 0xD9 || marker == 0xDA || at + 2 > data.len() {
            return None;
        }
        let length = big_endian(data, at, 2) as usize;
        if length < 2 {
            return None;
        }
        if is_start_of_frame(marker) {
            if length < 7 || at + 7 > data.len() {
                return None;
            }
            return Some(Pixels {
                width: big_endian(data, at + 5, 2),
                height: big_endian(data, at + 3, 2),
            });
        }
        at = at.checked_add(length)?;
    }
    None
}

fn local_name(name: &str) -> &str {
    match name.rfind(':') {
        Some(colon) => &name[colon + 1..],
        None => name,
    }
}

fn is_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\r' | b'\n')
}

fn decode_char_references(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i..].starts_with(b"&#")
            && let Some(rel_end) = text[i..].find(';')
        {
            let end = i + rel_end;
            let hex = i + 2 < end && matches!(bytes[i + 2], b'x' | b'X');
            let digits = &text[i + if hex { 3 } else { 2 }..end];
            if !digits.is_empty()
                && let Ok(code) = u32::from_str_radix(digits, if hex { 16 } else { 10 })
                && let Some(ch) = char::from_u32(code)
            {
                out.push(ch);
                i = end + 1;
                continue;
            }
        }
        let ch = text[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn view_box_values(box_text: &str) -> Option<[f64; 4]> {
    let mut values = [0.0f64; 4];
    let mut count = 0usize;
    for part in box_text.split([' ', '\t', '\r', '\n', ',']) {
        if part.is_empty() {
            continue;
        }
        if count == 4 {
            return None;
        }
        let v: f64 = part.parse().ok()?;
        if !v.is_finite() {
            return None;
        }
        values[count] = v;
        count += 1;
    }
    (count == 4).then_some(values)
}

fn is_square_view_box(box_text: &str) -> bool {
    view_box_values(box_text).is_some_and(|v| v[2] > 0.0 && v[2] == v[3])
}

fn is_interface_icon_view_box(box_text: &str) -> bool {
    view_box_values(box_text) == Some([0.0, 0.0, 16.0, 16.0])
}

fn is_colour_property(name: &str) -> bool {
    matches!(
        name,
        "fill" | "stroke" | "color" | "stop-color" | "flood-color" | "lighting-color"
    )
}

fn foreign_colour(property: &str, value: &str) -> Option<String> {
    let trimmed = value.trim_matches(|c: char| matches!(c, ' ' | '\t' | '\r' | '\n'));
    let lower = trimmed.to_ascii_lowercase();
    if matches!(lower.as_str(), "none" | "currentcolor" | "inherit") {
        return None;
    }
    Some(format!(
        "draws {property} in {trimmed}; an interface icon draws in currentColor only"
    ))
}

fn foreign_style_colour(style: &str) -> Option<String> {
    for decl in style.split(';') {
        let Some((prop, val)) = decl.split_once(':') else {
            continue;
        };
        let prop_lower = prop
            .trim_matches(|c: char| matches!(c, ' ' | '\t' | '\r' | '\n'))
            .to_ascii_lowercase();
        if is_colour_property(&prop_lower)
            && let Some(problem) = foreign_colour(&prop_lower, val)
        {
            return Some(problem);
        }
    }
    None
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SvgUse {
    Media,
    InterfaceIcon,
}

struct SvgReader<'a> {
    text: &'a str,
    svg_use: SvgUse,
    at: usize,
    root_seen: bool,
}

impl<'a> SvgReader<'a> {
    const MALFORMED: &'static str = "isn't well-formed XML";

    fn new(text: &'a str, svg_use: SvgUse) -> Self {
        Self {
            text,
            svg_use,
            at: 0,
            root_seen: false,
        }
    }

    fn problem(&mut self) -> Option<String> {
        while let Some(rel) = self.text[self.at..].find('<') {
            self.at += rel;
            let rest = &self.text[self.at..];
            let found = if rest.starts_with("<!--") {
                self.skip_past("-->")
            } else if rest.starts_with("<![CDATA[") {
                self.skip_past("]]>")
            } else if rest.starts_with("<?") {
                self.skip_past("?>")
            } else if rest.starts_with("<!") {
                self.doctype()
            } else if rest.starts_with("</") {
                self.skip_past(">")
            } else {
                self.element()
            };
            if found.is_some() {
                return found;
            }
        }
        if !self.root_seen {
            return Some("has no <svg> root element".to_owned());
        }
        Self::outside_url(&decode_char_references(self.text))
    }

    fn skip_past(&mut self, close: &str) -> Option<String> {
        let Some(rel) = self.text[self.at + 1..].find(close) else {
            return Some(Self::MALFORMED.to_owned());
        };
        self.at += 1 + rel + close.len();
        None
    }

    fn doctype(&mut self) -> Option<String> {
        let Some(rel) = self.text[self.at..].find('>') else {
            return Some(Self::MALFORMED.to_owned());
        };
        if self.text[self.at..self.at + rel].contains('[') {
            return Some("declares entities or attributes in its DOCTYPE".to_owned());
        }
        self.at += rel + 1;
        None
    }

    fn read_name(&mut self) -> &'a str {
        let bytes = self.text.as_bytes();
        let start = self.at;
        while self.at < bytes.len()
            && !is_space(bytes[self.at])
            && !matches!(bytes[self.at], b'=' | b'>' | b'/' | b'<' | b'"' | b'\'')
        {
            self.at += 1;
        }
        &self.text[start..self.at]
    }

    fn skip_space(&mut self) {
        let bytes = self.text.as_bytes();
        while self.at < bytes.len() && is_space(bytes[self.at]) {
            self.at += 1;
        }
    }

    fn element(&mut self) -> Option<String> {
        self.at += 1;
        let tag = self.read_name();
        if tag.is_empty() {
            return Some(Self::MALFORMED.to_owned());
        }
        let local = local_name(tag).to_ascii_lowercase();
        let root = !self.root_seen;
        if root && local != "svg" {
            return Some("has a root element other than <svg>".to_owned());
        }
        self.root_seen = true;
        if local == "script" {
            return Some("holds a <script> element".to_owned());
        }
        if local == "foreignobject" {
            return Some("holds a <foreignObject> element".to_owned());
        }
        if self.svg_use == SvgUse::InterfaceIcon && local == "style" {
            return Some("holds a <style> element".to_owned());
        }

        let mut view_box: Option<String> = None;
        let bytes = self.text.as_bytes();
        loop {
            self.skip_space();
            if self.at >= bytes.len() {
                return Some(Self::MALFORMED.to_owned());
            }
            if bytes[self.at] == b'>' {
                self.at += 1;
                break;
            }
            if bytes[self.at..].starts_with(b"/>") {
                self.at += 2;
                break;
            }
            let attr = self.read_name();
            self.skip_space();
            if attr.is_empty() || self.at >= bytes.len() || bytes[self.at] != b'=' {
                return Some(Self::MALFORMED.to_owned());
            }
            self.at += 1;
            self.skip_space();
            if self.at >= bytes.len() {
                return Some(Self::MALFORMED.to_owned());
            }
            let quote = bytes[self.at];
            if quote != b'"' && quote != b'\'' {
                return Some(Self::MALFORMED.to_owned());
            }
            let Some(rel_end) = self.text[self.at + 1..].find(quote as char) else {
                return Some(Self::MALFORMED.to_owned());
            };
            let raw_val = &self.text[self.at + 1..self.at + 1 + rel_end];
            let value = decode_char_references(raw_val);
            self.at += 2 + rel_end;

            let attr_local = local_name(attr).to_ascii_lowercase();
            if attr_local.starts_with("on") {
                return Some(format!("has an {attr} attribute"));
            }
            if attr_local == "href" && !value.starts_with('#') {
                return Some(format!("has an {attr} that points outside the file"));
            }
            if root && attr == "viewBox" {
                view_box = Some(value.clone());
            }
            if self.svg_use == SvgUse::InterfaceIcon {
                if is_colour_property(&attr_local)
                    && let Some(problem) = foreign_colour(&attr_local, &value)
                {
                    return Some(problem);
                }
                if attr_local == "style"
                    && let Some(problem) = foreign_style_colour(&value)
                {
                    return Some(problem);
                }
            }
        }
        if root && self.svg_use == SvgUse::InterfaceIcon {
            if !view_box.as_deref().is_some_and(is_interface_icon_view_box) {
                return Some("has no viewBox of 0 0 16 16 on its <svg>".to_owned());
            }
        } else if root && !view_box.as_deref().is_some_and(is_square_view_box) {
            return Some("has no square viewBox on its <svg>".to_owned());
        }
        None
    }

    fn outside_url(text: &str) -> Option<String> {
        let folded = text.to_ascii_lowercase();
        let bytes = folded.as_bytes();
        let mut search_from = 0usize;
        while let Some(rel) = folded[search_from..].find("url(") {
            let mut i = search_from + rel + 4;
            while i < bytes.len() && (is_space(bytes[i]) || bytes[i] == b'"' || bytes[i] == b'\'') {
                i += 1;
            }
            if i >= bytes.len() || bytes[i] != b'#' {
                return Some("has a url( that points outside the file".to_owned());
            }
            search_from = search_from + rel + 4;
        }
        None
    }
}

fn is_screenshot_pixels(p: Pixels) -> bool {
    let drift = i64::from(p.width) * 9 - i64::from(p.height) * 16;
    (1280..=1920).contains(&p.width)
        && (720..=1080).contains(&p.height)
        && (-16..=16).contains(&drift)
}

pub fn icon_problem(icon: &PackageFile) -> Option<String> {
    if icon.path.ends_with(".svg") {
        if icon.data.len() > 64 * KIB {
            return Some("is larger than 64 KiB".to_owned());
        }
        let Ok(text) = std::str::from_utf8(&icon.data) else {
            return Some("isn't UTF-8".to_owned());
        };
        return SvgReader::new(text, SvgUse::Media).problem();
    }
    if icon.data.len() > 256 * KIB {
        return Some("is larger than 256 KiB".to_owned());
    }
    let Some(size) = png_pixels(&icon.data) else {
        return Some("isn't a PNG".to_owned());
    };
    if size.width != 256 || size.height != 256 {
        return Some(format!("is {}, not 256x256 px", format_pixels(size)));
    }
    None
}

pub fn interface_icon_problem(icon: &PackageFile) -> Option<String> {
    if icon.data.len() > 64 * KIB {
        return Some("is larger than 64 KiB".to_owned());
    }
    let Ok(text) = std::str::from_utf8(&icon.data) else {
        return Some("isn't UTF-8".to_owned());
    };
    SvgReader::new(text, SvgUse::InterfaceIcon).problem()
}

pub fn screenshot_problem(shot: &PackageFile) -> Option<String> {
    if shot.data.len() > 2 * MIB {
        return Some("is larger than 2 MiB".to_owned());
    }
    let size = if shot.path.ends_with(".png") {
        png_pixels(&shot.data).ok_or_else(|| "isn't a PNG".to_owned())
    } else if !jpeg_signature(&shot.data) {
        Err("isn't a JPEG".to_owned())
    } else {
        jpeg_pixels(&shot.data).ok_or_else(|| "has no JPEG frame header".to_owned())
    };
    let size = match size {
        Ok(s) => s,
        Err(msg) => return Some(msg),
    };
    if !is_screenshot_pixels(size) {
        return Some(format!(
            "is {}; a screenshot is 16:9, from 1280x720 to 1920x1080 px",
            format_pixels(size)
        ));
    }
    None
}

pub fn media_problem(manifest: &Manifest, files: &[PackageFile]) -> Option<PackageProblem> {
    const MISSING: &str = "names no file in the package (the case must match)";
    let find = |path: &str| files.iter().find(|f| f.path == path);
    let refuse =
        |path: &str, detail: String| PackageProblem::new(PackageProblemKind::Media, path, detail);

    let mut media_bytes = 0usize;
    if !manifest.icon.is_empty() {
        let Some(icon) = find(&manifest.icon) else {
            return Some(refuse(&manifest.icon, MISSING.to_owned()));
        };
        if let Some(detail) = icon_problem(icon) {
            return Some(refuse(&manifest.icon, detail));
        }
        media_bytes += icon.data.len();
    }

    let mut shown = BTreeSet::new();
    for shot in &manifest.screenshots {
        if !shown.insert(shot.path.as_str()) {
            return Some(refuse(&shot.path, "repeats another screenshot".to_owned()));
        }
        let Some(image) = find(&shot.path) else {
            return Some(refuse(&shot.path, MISSING.to_owned()));
        };
        if let Some(detail) = screenshot_problem(image) {
            return Some(refuse(&shot.path, detail));
        }
        media_bytes += image.data.len();
        if media_bytes > 8 * MIB {
            return Some(refuse(
                &shot.path,
                "takes the icon and screenshots past 8 MiB together".to_owned(),
            ));
        }
    }

    if let Some(readme) = find("README.md") {
        if readme.data.len() > 128 * KIB {
            return Some(refuse(&readme.path, "is larger than 128 KiB".to_owned()));
        }
        if std::str::from_utf8(&readme.data).is_err() {
            return Some(refuse(&readme.path, "isn't UTF-8".to_owned()));
        }
    }

    None
}
