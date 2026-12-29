use std::cmp::Ordering;
use std::sync::Arc;

/// Character-by-character case lowering callback matching platform/legacy font-name comparison.
pub type FontNameLower = Arc<dyn Fn(char) -> char + Send + Sync>;

pub fn default_lower() -> FontNameLower {
    Arc::new(|c: char| c.to_lowercase().next().unwrap_or(c))
}

/// Platform key ordering used by legacy `std::map<std::wstring, ...>` when writing catalogs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CatalogOrder {
    Utf16,
    Utf32,
}

impl Default for CatalogOrder {
    fn default() -> Self {
        if cfg!(windows) {
            Self::Utf16
        } else {
            Self::Utf32
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Catalog {
    pub name: String,
    pub fonts: Vec<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LoadAction {
    #[default]
    Merge,
    Replace,
    Rename,
    Skip,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LoadChoice {
    pub action: LoadAction,
    pub new_name: String,
}

/// User decision when renaming a catalog onto an already-existing catalog name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenameClash {
    Cancel,
    Replace,
    Merge,
}

pub fn compare_no_case(a: &str, b: &str, lower: &dyn Fn(char) -> char) -> Ordering {
    let mut ai = a.chars();
    let mut bi = b.chars();
    loop {
        match (ai.next(), bi.next()) {
            (Some(ac), Some(bc)) => {
                let x = lower(ac);
                let y = lower(bc);
                if x != y {
                    return x.cmp(&y);
                }
            }
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
        }
    }
}

pub fn same_no_case(a: &str, b: &str, lower: &dyn Fn(char) -> char) -> bool {
    compare_no_case(a, b, lower) == Ordering::Equal
}

pub fn font_catalogs_autosave_file(n: i32) -> String {
    format!("FontCatalogsAutosave{n}.txt")
}

fn is_legacy_space(c: char) -> bool {
    c == ' ' || ('\t'..='\r').contains(&c)
}

fn trim_right(s: &str) -> &str {
    s.trim_end_matches(is_legacy_space)
}

fn trim_left(s: &str) -> &str {
    s.trim_start_matches(is_legacy_space)
}

fn less_by_order(a: &str, b: &str, order: CatalogOrder) -> bool {
    match order {
        CatalogOrder::Utf16 => a.encode_utf16().lt(b.encode_utf16()),
        CatalogOrder::Utf32 => a.chars().lt(b.chars()),
    }
}

/// Mutable collection of named font catalogs using the legacy `FontCatalogs.txt` grammar.
#[derive(Clone)]
pub struct FontCatalogs {
    lower: FontNameLower,
    order: CatalogOrder,
    catalogs: Vec<Catalog>,
    names: Vec<String>,
}

impl FontCatalogs {
    pub fn new(lower: FontNameLower, order: CatalogOrder) -> Self {
        Self {
            lower,
            order,
            catalogs: Vec::new(),
            names: Vec::new(),
        }
    }

    pub fn with_default_order(lower: FontNameLower) -> Self {
        Self::new(lower, CatalogOrder::default())
    }

    pub fn catalogs(&self) -> &[Catalog] {
        &self.catalogs
    }

    pub fn names(&self) -> &[String] {
        &self.names
    }

    pub fn find(&self, name: &str) -> Option<&Catalog> {
        self.catalogs.iter().find(|c| c.name == name)
    }

    pub fn find_no_case(&self, name: &str) -> Option<&Catalog> {
        if let Some(exact) = self.find(name) {
            return Some(exact);
        }
        self.catalogs
            .iter()
            .find(|c| same_no_case(&c.name, name, self.lower.as_ref()))
    }

    fn find_mut(&mut self, name: &str) -> Option<&mut Catalog> {
        self.catalogs.iter_mut().find(|c| c.name == name)
    }

    fn insert(&mut self, name: &str) -> &mut Catalog {
        let pos = self
            .catalogs
            .iter()
            .position(|c| !less_by_order(&c.name, name, self.order))
            .unwrap_or(self.catalogs.len());
        self.catalogs.insert(
            pos,
            Catalog {
                name: name.to_owned(),
                fonts: Vec::new(),
            },
        );
        &mut self.catalogs[pos]
    }

    /// Parses the legacy `Name={\n\tFont\n}` catalog grammar.
    pub fn parse(text: &str) -> Vec<Catalog> {
        let mut out: Vec<Catalog> = Vec::new();
        let mut in_block = false;
        let mut current = 0usize;
        let mut start = 0usize;
        let bytes = text.as_bytes();
        while start <= bytes.len() {
            let end = text[start..]
                .find('\n')
                .map_or(bytes.len(), |rel| start + rel);
            let mut token = &text[start..end];
            start = end + 1;
            if token.is_empty() {
                continue;
            }
            token = trim_right(token);
            if token.ends_with('{') && !token.starts_with('\t') {
                in_block = true;
                let name = token.rfind('=').map_or("", |eq| &token[..eq]);
                if let Some(idx) = out.iter().position(|c| c.name == name) {
                    current = idx;
                } else {
                    current = out.len();
                    out.push(Catalog {
                        name: name.to_owned(),
                        fonts: Vec::new(),
                    });
                }
                continue;
            }
            if !in_block {
                continue;
            }
            if token == "}" {
                in_block = false;
                continue;
            }
            token = trim_left(token);
            if !token.is_empty() && !out[current].fonts.iter().any(|f| f == token) {
                out[current].fonts.push(token.to_owned());
            }
        }
        out
    }

    pub fn load(&mut self, catalogs: &[Catalog]) {
        for catalog in catalogs {
            self.add_catalog(&catalog.name);
            if let Some(target) = self.find_mut(&catalog.name) {
                for font in &catalog.fonts {
                    if !target.fonts.iter().any(|f| f == font) {
                        target.fonts.push(font.clone());
                    }
                }
            }
        }
    }

    pub fn apply(&mut self, file: &[Catalog], choices: &[LoadChoice]) {
        let mut replaced: Vec<String> = Vec::new();
        for (i, catalog) in file.iter().enumerate() {
            let choice = choices.get(i).cloned().unwrap_or_default();
            if choice.action == LoadAction::Skip {
                continue;
            }
            let mut name = if choice.action == LoadAction::Rename {
                choice.new_name
            } else {
                catalog.name.clone()
            };
            if let Some(existing) = self.find_no_case(&name) {
                name = existing.name.clone();
            }
            self.add_catalog(&name);
            if let Some(target) = self.find_mut(&name) {
                if choice.action == LoadAction::Replace && !replaced.iter().any(|r| r == &name) {
                    target.fonts.clear();
                    replaced.push(name.clone());
                }
                for font in &catalog.fonts {
                    if !target.fonts.iter().any(|f| f == font) {
                        target.fonts.push(font.clone());
                    }
                }
            }
        }
    }

    /// Serializes all catalogs in map order with a UTF-8 BOM and CRLF line endings.
    pub fn serialize(&self) -> String {
        let mut out = String::new();
        for catalog in &self.catalogs {
            if out.is_empty() {
                out.push('\u{FEFF}');
            }
            out.push_str(&catalog.name);
            out.push_str("={\r\n");
            for font in &catalog.fonts {
                out.push('\t');
                out.push_str(font);
                out.push_str("\r\n");
            }
            out.push_str("}\r\n");
        }
        out
    }

    pub fn sorted_fonts(&mut self, catalog: &str) -> Option<&[String]> {
        let lower = Arc::clone(&self.lower);
        let c = self.find_mut(catalog)?;
        c.fonts
            .sort_by(|a, b| compare_no_case(a, b, lower.as_ref()));
        Some(&c.fonts)
    }

    pub fn contains(&self, catalog: &str, font: &str) -> bool {
        self.find(catalog)
            .is_some_and(|c| c.fonts.iter().any(|f| f == font))
    }

    pub fn add_catalog(&mut self, name: &str) -> bool {
        if self.find(name).is_some() {
            return false;
        }
        self.insert(name);
        if !self.names.iter().any(|n| n == name) {
            self.names.push(name.to_owned());
        }
        true
    }

    pub fn rename(
        &mut self,
        old_name: &str,
        new_name: &str,
        ask: Option<&mut dyn FnMut() -> RenameClash>,
    ) -> bool {
        let mut table: Option<Vec<String>> = None;
        let mut merge = false;
        if let Some(existing) = self.find(new_name) {
            let answer = ask.map_or(RenameClash::Cancel, |f| f());
            if answer == RenameClash::Cancel {
                return false;
            }
            merge = answer == RenameClash::Merge;
            if merge {
                table = Some(existing.fonts.clone());
            }
        }
        if let Some(old_idx) = self.catalogs.iter().position(|c| c.name == old_name) {
            let old_fonts = std::mem::take(&mut self.catalogs[old_idx].fonts);
            if let Some(ref mut merged) = table {
                for font in old_fonts {
                    if !merged.iter().any(|f| f == &font) {
                        merged.push(font);
                    }
                }
            } else {
                table = Some(old_fonts);
            }
            self.catalogs.remove(old_idx);
        } else if !merge {
            table = None;
        }
        let target = if let Some(idx) = self.catalogs.iter().position(|c| c.name == new_name) {
            &mut self.catalogs[idx]
        } else {
            self.insert(new_name)
        };
        target.fonts = table.unwrap_or_default();

        let old_pos = self.names.iter().position(|n| n == old_name);
        if self.names.iter().any(|n| n == new_name) {
            if let Some(idx) = old_pos
                && old_name != new_name
            {
                self.names.remove(idx);
            }
        } else if let Some(idx) = old_pos {
            self.names[idx] = new_name.to_owned();
        } else {
            self.names.push(new_name.to_owned());
        }
        true
    }

    pub fn remove(&mut self, name: &str) {
        if let Some(idx) = self.catalogs.iter().position(|c| c.name == name) {
            self.catalogs.remove(idx);
            if let Some(npos) = self.names.iter().position(|n| n == name) {
                self.names.remove(npos);
            }
        }
    }

    pub fn add_font(&mut self, catalog: &str, font: &str) {
        if let Some(c) = self.find_mut(catalog)
            && !c.fonts.iter().any(|f| f == font)
        {
            c.fonts.push(font.to_owned());
        }
    }

    pub fn remove_font(&mut self, catalog: &str, font: &str) {
        if let Some(c) = self.find_mut(catalog)
            && let Some(pos) = c.fonts.iter().position(|f| f == font)
        {
            c.fonts.remove(pos);
        }
    }
}

pub(crate) fn decode_trimmed_utf8(bytes: &[u8]) -> String {
    let s = String::from_utf8_lossy(bytes);
    s.trim().to_owned()
}

fn decode_utf16(bytes: &[u8], big_endian: bool) -> String {
    let units = bytes.as_chunks::<2>().0.iter().map(|&pair| {
        if big_endian {
            u16::from_be_bytes(pair)
        } else {
            u16::from_le_bytes(pair)
        }
    });
    char::decode_utf16(units)
        .map(|r| r.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect()
}

fn decode_utf32(bytes: &[u8], big_endian: bool) -> String {
    let mut out = String::new();
    for &chunk in bytes.as_chunks::<4>().0 {
        let code = if big_endian {
            u32::from_be_bytes(chunk)
        } else {
            u32::from_le_bytes(chunk)
        };
        if let Some(ch) = char::from_u32(code) {
            out.push(ch);
        }
    }
    out
}

/// Decodes raw catalog bytes using legacy `wxConvAuto` BOM/UTF-8/Latin-1 rules.
pub fn decode_catalog_bytes(bytes: &[u8]) -> Option<String> {
    let text = if let Some(rest) = bytes.strip_prefix(&[0x00, 0x00, 0xFE, 0xFF]) {
        decode_utf32(rest, true)
    } else if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE, 0x00, 0x00]) {
        decode_utf32(rest, false)
    } else if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        decode_utf16(rest, true)
    } else if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        decode_utf16(rest, false)
    } else {
        let mut folded = Vec::with_capacity(bytes.len());
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'\r' && i + 1 < bytes.len() && bytes[i + 1] == b'\n' {
                i += 1;
                continue;
            }
            folded.push(bytes[i]);
            i += 1;
        }
        if let Some(rest) = folded.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
            String::from_utf8_lossy(rest).into_owned()
        } else if let Ok(valid) = String::from_utf8(folded.clone()) {
            valid
        } else {
            folded.into_iter().map(|b| b as char).collect()
        }
    };
    if text.is_empty() { None } else { Some(text) }
}
