#![allow(dead_code)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use hikari_ass::load_ass;
use hikari_fonts::{
    CollectedFont, FontCollection, FontError, FontReport, FontRequest, FontServiceEnvironment,
    FontServicePort, NameMatch, ReimportCheck, ResolvedFace, SelectionStage, SystemFace,
};
use hikari_subtitle::{Document, Record, SectionKind, SharedLine};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

pub struct TempDir {
    path: PathBuf,
}

impl TempDir {
    pub fn new(prefix: &str) -> Self {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "hikari-fonts-{prefix}-{}-{seq}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

pub fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("src/")
        .parent()
        .expect("repo root")
        .to_path_buf()
}

pub fn build_ass_script(styles: &[&str], events: &[&str]) -> String {
    let mut s = String::from(
        "[Script Info]\nScriptType: v4.00+\n\n[V4+ Styles]\n\
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, \
Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, \
Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n",
    );
    for style in styles {
        let parts: Vec<&str> = style.split(',').collect();
        s.push_str(&format!(
            "Style: {},{},40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,{},{},0,0,100,100,0,0,1,0,0,7,10,10,10,1\n",
            parts[0], parts[1], parts[2], parts[3]
        ));
    }
    s.push_str(
        "\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    );
    for raw in events {
        let (kind, rest) = match raw.strip_prefix('#') {
            Some(r) => ("Comment", r),
            None => ("Dialogue", *raw),
        };
        let (style, text) = rest.split_once(',').unwrap_or(("", rest));
        s.push_str(&format!(
            "{kind}: 0,0:00:00.00,0:00:01.00,{style},,0,0,0,,{text}\n"
        ));
    }
    s
}

pub fn load_ass_doc(text: &str) -> Document<SharedLine> {
    Document::new(load_ass(text.as_bytes()).document)
}

#[derive(Clone, Debug)]
pub struct FakeFace {
    pub family: String,
    pub weight: i32,
    pub italic: bool,
    pub path: String,
    pub glyphs: Vec<char>,
    pub postscript: String,
    pub stream: bool,
    pub reads_file: bool,
}

impl FakeFace {
    pub fn simple(family: &str, weight: i32, italic: bool, path: &str) -> Self {
        Self {
            family: family.to_owned(),
            weight,
            italic,
            path: path.to_owned(),
            glyphs: Vec::new(),
            postscript: String::new(),
            stream: false,
            reads_file: false,
        }
    }

    pub fn postscript_name(&self) -> String {
        if self.postscript.is_empty() {
            format!("{}-PS", self.family)
        } else {
            self.postscript.clone()
        }
    }
}

#[derive(Default)]
pub struct FakeFonts {
    pub faces: Vec<FakeFace>,
    pub given: Vec<FakeFace>,
    pub fallback: Option<FakeFace>,
    pub document: FontCollection,
    pub reimport_identical: bool,
    pub document_unreadable: bool,
    pub collects: AtomicU64,
    pub reimported: Mutex<Vec<Vec<String>>>,
}

impl FakeFonts {
    pub fn new() -> Self {
        Self {
            reimport_identical: true,
            ..Self::default()
        }
    }

    pub fn font_bytes(path: &str) -> Arc<[u8]> {
        Arc::from(format!("font:{path}").into_bytes())
    }

    fn add_face(
        c: &mut FontCollection,
        f: &FakeFace,
        stage: SelectionStage,
        code: u32,
        request: &str,
        name_match: NameMatch,
    ) {
        let sha = format!("sha-{}", f.path);
        let resolved_path = if f.stream {
            String::new()
        } else {
            f.path.clone()
        };
        let ps = f.postscript_name();
        c.selections.push(ResolvedFace {
            stage,
            requested_family: request.to_owned(),
            code,
            path: resolved_path.clone(),
            sha256: sha.clone(),
            name_match,
            postscript_name: ps.clone(),
            ..ResolvedFace::default()
        });
        if !c.fonts.iter().any(|x| x.sha256 == sha) {
            let bytes = if f.reads_file {
                fs::read(&f.path).map(Arc::from).ok()
            } else {
                Some(Self::font_bytes(&f.path))
            };
            let name = if f.stream {
                ps
            } else {
                f.path
                    .rsplit_once('/')
                    .map_or(f.path.as_str(), |(_, tail)| tail)
                    .to_owned()
            };
            let role = if stage == SelectionStage::Fallback {
                "fallback".to_owned()
            } else {
                format!("requested {request}")
            };
            c.fonts.push(CollectedFont {
                sha256: sha,
                bytes,
                name,
                path: resolved_path,
                attachment: String::new(),
                roles: vec![role],
                faces: vec![0],
            });
        }
    }
}

impl FontServicePort for FakeFonts {
    fn resolve(
        &self,
        _environment: &FontServiceEnvironment,
        _requests: &[FontRequest],
    ) -> Result<FontReport, FontError> {
        Err(FontError::RendererUnavailable)
    }

    fn system_faces(&self) -> Vec<SystemFace> {
        let mut out = Vec::new();
        for f in &self.faces {
            out.push(SystemFace {
                families: vec![f.family.clone()],
                listed_family: String::new(),
                style: String::new(),
                postscript_name: f.postscript_name(),
                path: f.path.clone(),
                external_file: String::new(),
                index: 0,
                weight: f.weight,
                width: 100,
                italic: f.italic,
            });
        }
        if let Some(fb) = &self.fallback {
            out.push(SystemFace {
                families: vec![fb.family.clone()],
                path: fb.path.clone(),
                weight: 400,
                ..SystemFace::default()
            });
        }
        out
    }

    fn collect(
        &self,
        script: &[u8],
        env: &FontServiceEnvironment,
        cancel: Option<&AtomicBool>,
    ) -> Result<FontCollection, FontError> {
        self.collects.fetch_add(1, Ordering::Relaxed);
        if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            return Err(FontError::Cancelled);
        }
        if !env.system_fonts {
            return Err(FontError::InvalidInput);
        }
        let doc = Document::new(load_ass(script).document);
        let mut styles: Vec<(String, String, bool, bool)> = Vec::new();
        for section in &doc.parts().sections {
            if !matches!(section.kind, SectionKind::Styles | SectionKind::SsaStyles) {
                continue;
            }
            for record in section.records.iter() {
                if let Record::Style(st) = record {
                    let name = st
                        .fields
                        .first()
                        .map(|b| String::from_utf8_lossy(b).trim().to_owned())
                        .unwrap_or_default();
                    let font = st
                        .fields
                        .get(1)
                        .map(|b| String::from_utf8_lossy(b).trim().to_owned())
                        .unwrap_or_default();
                    let bold = st
                        .fields
                        .get(7)
                        .is_some_and(|b| String::from_utf8_lossy(b).trim() != "0");
                    let italic = st
                        .fields
                        .get(8)
                        .is_some_and(|b| String::from_utf8_lossy(b).trim() != "0");
                    styles.push((name, font, bold, italic));
                }
            }
        }
        if styles.len() != 1 || styles[0].0 != "P" {
            if self.document_unreadable {
                return Err(FontError::InvalidInput);
            }
            let mut c = self.document.clone();
            c.frame_hashes = vec!["frame".to_owned()];
            return Ok(c);
        }
        let family = &styles[0].1;
        let weight = if styles[0].2 { 700 } else { 400 };
        let italic = styles[0].3;
        let lower_family = family.to_lowercase();
        let mut best: Option<&FakeFace> = None;
        for f in self.faces.iter().chain(&self.given) {
            if f.family.to_lowercase() != lower_family {
                continue;
            }
            let exact = f.weight == weight && f.italic == italic;
            let best_exact = best.is_some_and(|b| b.weight == weight && b.italic == italic);
            if best.is_none() || exact || (!best_exact && f.weight == 400 && !f.italic) {
                best = Some(f);
            }
        }
        let mut c = FontCollection {
            provider: "fake".to_owned(),
            frame_hashes: vec!["probe".to_owned()],
            ..FontCollection::default()
        };
        let Some(best) = best else {
            c.missing_families.push(family.clone());
            return Ok(c);
        };
        Self::add_face(
            &mut c,
            best,
            SelectionStage::Requested,
            0,
            family,
            NameMatch::Family,
        );
        if let Some(line) = doc.lines().next() {
            let text = String::from_utf8_lossy(&line.text);
            for ch in text.chars() {
                if best.glyphs.is_empty() || best.glyphs.contains(&ch) {
                    continue;
                }
                if let Some(fb) = &self.fallback
                    && fb.glyphs.contains(&ch)
                {
                    Self::add_face(
                        &mut c,
                        fb,
                        SelectionStage::Fallback,
                        ch as u32,
                        family,
                        NameMatch::None,
                    );
                    c.fallback_glyphs.push(ch as u32);
                } else {
                    c.missing_glyphs.push(ch as u32);
                }
            }
        }
        Ok(c)
    }

    fn verify_reimport(
        &self,
        _script: &[u8],
        collection: &FontCollection,
        _default_family: &str,
    ) -> Result<ReimportCheck, FontError> {
        let names: Vec<String> = collection.fonts.iter().map(|f| f.name.clone()).collect();
        self.reimported.lock().expect("lock").push(names);
        Ok(ReimportCheck {
            identical: self.reimport_identical,
            differing_frames: if self.reimport_identical {
                Vec::new()
            } else {
                vec![0]
            },
        })
    }
}

// Synthetic TrueType/TTC fixture generator (CC0-1.0, ported from qt-final tests/support/fonts/font_fixture.cpp).
#[derive(Clone, Debug)]
pub struct FontSpec {
    pub family: String,
    pub postscript: String,
    pub typographic: String,
    pub width: i32,
    pub chars: Vec<u32>,
    pub weight: u16,
    pub subfamily: String,
}

impl FontSpec {
    pub fn simple(family: &str, postscript: &str, width: i32) -> Self {
        Self {
            family: family.to_owned(),
            postscript: postscript.to_owned(),
            typographic: String::new(),
            width,
            chars: Vec::new(),
            weight: 400,
            subfamily: "Regular".to_owned(),
        }
    }
}

#[derive(Default)]
struct Writer {
    out: Vec<u8>,
}

impl Writer {
    fn u8(&mut self, v: u8) -> &mut Self {
        self.out.push(v);
        self
    }
    fn u16(&mut self, v: u16) -> &mut Self {
        self.out.extend_from_slice(&v.to_be_bytes());
        self
    }
    fn i16(&mut self, v: i16) -> &mut Self {
        self.out.extend_from_slice(&v.to_be_bytes());
        self
    }
    fn u32(&mut self, v: u32) -> &mut Self {
        self.out.extend_from_slice(&v.to_be_bytes());
        self
    }
    fn i64(&mut self, v: i64) -> &mut Self {
        self.out.extend_from_slice(&v.to_be_bytes());
        self
    }
    fn bytes(&mut self, b: &[u8]) -> &mut Self {
        self.out.extend_from_slice(b);
        self
    }
    fn pad4(&mut self) -> &mut Self {
        while !self.out.len().is_multiple_of(4) {
            self.out.push(0);
        }
        self
    }
}

fn checksum(data: &[u8]) -> u32 {
    let mut sum = 0u32;
    let (chunks, rem) = data.as_chunks::<4>();
    for &chunk in chunks {
        sum = sum.wrapping_add(u32::from_be_bytes(chunk));
    }
    if !rem.is_empty() {
        let mut last = [0u8; 4];
        last[..rem.len()].copy_from_slice(rem);
        sum = sum.wrapping_add(u32::from_be_bytes(last));
    }
    sum
}

fn put32(buf: &mut [u8], at: usize, v: u32) {
    buf[at..at + 4].copy_from_slice(&v.to_be_bytes());
}

fn get32(buf: &[u8], at: usize) -> u32 {
    u32::from_be_bytes([buf[at], buf[at + 1], buf[at + 2], buf[at + 3]])
}

fn utf16be(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() * 2);
    for unit in text.encode_utf16() {
        out.extend_from_slice(&unit.to_be_bytes());
    }
    out
}

fn floor_log2(n: usize) -> usize {
    let mut p = 0;
    while (2usize << p) <= n {
        p += 1;
    }
    p
}

pub fn build_ttf(spec: &FontSpec) -> Vec<u8> {
    let mut chars = spec.chars.clone();
    if chars.is_empty() {
        chars.extend(32u32..127u32);
    }
    chars.sort_unstable();
    chars.dedup();
    let width = spec.width;

    let mut glyph = Writer::default();
    glyph
        .i16(1)
        .i16(0)
        .i16(0)
        .i16(width as i16)
        .i16(700)
        .u16(3)
        .u16(0)
        .u8(1)
        .u8(1)
        .u8(1)
        .u8(1)
        .i16(0)
        .i16(width as i16)
        .i16(0)
        .i16((-width) as i16)
        .i16(0)
        .i16(0)
        .i16(700)
        .i16(0)
        .pad4();

    let mut head = Writer::default();
    head.u32(0x10000)
        .u32(0x10000)
        .u32(0)
        .u32(0x5f0f3cf5)
        .u16(0)
        .u16(1000)
        .i64(0)
        .i64(0)
        .i16(0)
        .i16(0)
        .i16(width as i16)
        .i16(700)
        .u16(if spec.weight >= 700 { 1 } else { 0 })
        .u16(8)
        .i16(2)
        .i16(1)
        .i16(0);

    let mut hhea = Writer::default();
    hhea.u32(0x10000)
        .i16(800)
        .i16(-200)
        .i16(0)
        .u16((width + 80) as u16)
        .i16(0)
        .i16(0)
        .i16(width as i16)
        .i16(1)
        .i16(0)
        .i16(0)
        .i16(0)
        .i16(0)
        .i16(0)
        .i16(0)
        .i16(0)
        .u16(3);

    let mut maxp = Writer::default();
    maxp.u32(0x10000).u16(3).u16(4).u16(1).u16(0).u16(0).u16(2);
    for _ in 0..8 {
        maxp.u16(0);
    }

    let mut names: BTreeMap<u16, String> = BTreeMap::from([
        (1, spec.family.clone()),
        (2, spec.subfamily.clone()),
        (3, format!("{}-fixture-v1", spec.postscript)),
        (4, format!("{} {}", spec.family, spec.subfamily)),
        (5, "Version 1.000".to_owned()),
        (6, spec.postscript.clone()),
        (13, "Original geometric fixture, CC0-1.0".to_owned()),
        (
            14,
            "https://creativecommons.org/publicdomain/zero/1.0/".to_owned(),
        ),
    ]);
    if !spec.typographic.is_empty() {
        names.insert(16, spec.typographic.clone());
        names.insert(17, spec.subfamily.clone());
    }
    let mut records = Writer::default();
    let mut strings = Vec::new();
    for (&id, text) in &names {
        let encoded = utf16be(text);
        records
            .u16(3)
            .u16(1)
            .u16(0x409)
            .u16(id)
            .u16(encoded.len() as u16)
            .u16(strings.len() as u16);
        strings.extend_from_slice(&encoded);
    }
    let mut name = Writer::default();
    name.u16(0)
        .u16(names.len() as u16)
        .u16((6 + 12 * names.len()) as u16)
        .bytes(&records.out)
        .bytes(&strings);

    let mut codes = chars.clone();
    codes.push(0xffff);
    let n = codes.len();
    let power = 1usize << floor_log2(n);
    let mut cmap4 = Writer::default();
    cmap4
        .u16(4)
        .u16((16 + 8 * n) as u16)
        .u16(0)
        .u16((2 * n) as u16)
        .u16((2 * power) as u16)
        .u16(floor_log2(power) as u16)
        .u16((2 * n - 2 * power) as u16);
    for &c in &codes {
        cmap4.u16(c as u16);
    }
    cmap4.u16(0);
    for &c in &codes {
        cmap4.u16(c as u16);
    }
    for &c in &codes {
        let delta = if c == 0xffff {
            1u16
        } else {
            let target = if c == 32 { 2i32 } else { 1i32 };
            (target - c as i32) as u16
        };
        cmap4.u16(delta);
    }
    for _ in 0..n {
        cmap4.u16(0);
    }
    let mut cmap = Writer::default();
    cmap.u16(0).u16(1).u16(3).u16(1).u32(12).bytes(&cmap4.out);

    let mut os2 = Writer::default();
    os2.u16(0)
        .i16(width as i16)
        .u16(spec.weight)
        .u16(5)
        .u16(0)
        .i16(650)
        .i16(600)
        .i16(0)
        .i16(75)
        .i16(650)
        .i16(600)
        .i16(0)
        .i16(350)
        .i16(50)
        .i16(250)
        .i16(0);
    for _ in 0..10 {
        os2.u8(0);
    }
    os2.u32(0)
        .u32(0)
        .u32(0)
        .u32(0)
        .u8(b'H')
        .u8(b'K')
        .u8(b'P')
        .u8(b'R')
        .u16(if spec.weight >= 700 { 0x20 } else { 0x40 })
        .u16(chars[0].min(0xffff) as u16)
        .u16(chars[chars.len() - 1].min(0xffff) as u16)
        .i16(800)
        .i16(-200)
        .i16(0)
        .u16(800)
        .u16(200);

    let mut post = Writer::default();
    post.u32(0x30000)
        .u32(0)
        .i16(-75)
        .i16(50)
        .u32(0)
        .u32(0)
        .u32(0)
        .u32(0)
        .u32(0);

    let mut hmtx = Writer::default();
    hmtx.u16((width + 80) as u16)
        .i16(0)
        .u16((width + 80) as u16)
        .i16(0)
        .u16((width / 2) as u16)
        .i16(0);

    let mut loca = Writer::default();
    loca.u32(0)
        .u32(0)
        .u32(glyph.out.len() as u32)
        .u32(glyph.out.len() as u32);

    let tables: BTreeMap<&str, Vec<u8>> = BTreeMap::from([
        ("OS/2", os2.out),
        ("cmap", cmap.out),
        ("glyf", glyph.out),
        ("head", head.out),
        ("hhea", hhea.out),
        ("hmtx", hmtx.out),
        ("loca", loca.out),
        ("maxp", maxp.out),
        ("name", name.out),
        ("post", post.out),
    ]);

    let count = tables.len();
    let p = 1usize << floor_log2(count);
    let mut file = Writer::default();
    file.u32(0x10000)
        .u16(count as u16)
        .u16((p * 16) as u16)
        .u16(floor_log2(p) as u16)
        .u16((count * 16 - p * 16) as u16);

    let mut payload = Vec::new();
    let mut head_offset = 0usize;
    let mut directory = Writer::default();
    for (tag, data) in &tables {
        let offset = 12 + 16 * count + payload.len();
        if *tag == "head" {
            head_offset = offset;
        }
        directory.bytes(tag.as_bytes());
        directory
            .u32(checksum(data))
            .u32(offset as u32)
            .u32(data.len() as u32);
        payload.extend_from_slice(data);
        while !payload.len().is_multiple_of(4) {
            payload.push(0);
        }
    }
    let mut result = file.out;
    result.extend_from_slice(&directory.out);
    result.extend_from_slice(&payload);
    let adj = 0xb1b0afbau32.wrapping_sub(checksum(&result));
    put32(&mut result, head_offset + 8, adj);
    result
}

pub fn build_ttc(fonts: &[Vec<u8>]) -> Vec<u8> {
    let mut header = Writer::default();
    header.u32(0x74746366).u32(0x10000).u32(fonts.len() as u32);
    let mut result = header.out;
    result.resize(result.len() + 4 * fonts.len(), 0);
    for (i, font) in fonts.iter().enumerate() {
        let start = result.len();
        put32(&mut result, 12 + i * 4, start as u32);
        let mut face = font.clone();
        let n = ((face[4] as usize) << 8) | (face[5] as usize);
        for j in 0..n {
            let at = 12 + j * 16 + 8;
            let orig = get32(&face, at);
            put32(&mut face, at, orig.wrapping_add(start as u32));
        }
        result.extend_from_slice(&face);
        while !result.len().is_multiple_of(4) {
            result.push(0);
        }
    }
    result
}

pub fn fixture_base_ttf() -> Vec<u8> {
    build_ttf(&FontSpec::simple(
        "HikariProbeBase",
        "HikariProbeBase-Regular",
        420,
    ))
}

pub fn fixture_base_bold_ttf() -> Vec<u8> {
    build_ttf(&FontSpec {
        family: "HikariProbeWeighted".to_owned(),
        postscript: "HikariProbeWeighted-Bold".to_owned(),
        typographic: String::new(),
        width: 520,
        chars: Vec::new(),
        weight: 700,
        subfamily: "Bold".to_owned(),
    })
}

pub fn fixture_weighted_ttf() -> Vec<u8> {
    build_ttf(&FontSpec::simple(
        "HikariProbeWeighted",
        "HikariProbeWeighted-Regular",
        400,
    ))
}

pub fn fixture_legacy_ttf() -> Vec<u8> {
    build_ttf(&FontSpec {
        family: "HikariProbeLegacy".to_owned(),
        postscript: "HikariProbeLegacyPS".to_owned(),
        typographic: "HikariProbeModern".to_owned(),
        width: 450,
        chars: Vec::new(),
        weight: 400,
        subfamily: "Regular".to_owned(),
    })
}

pub fn fixture_fallback_ttf() -> Vec<u8> {
    build_ttf(&FontSpec {
        family: "HikariProbeFallback".to_owned(),
        postscript: "HikariProbeFallback-Regular".to_owned(),
        typographic: String::new(),
        width: 500,
        chars: vec![32, 0x301, 0x627, 0x639, 0x4e2d],
        weight: 400,
        subfamily: "Regular".to_owned(),
    })
}

pub fn fixture_refresh_ttf() -> Vec<u8> {
    build_ttf(&FontSpec::simple(
        "HikariProbeRefresh",
        "HikariProbeRefresh-Regular",
        460,
    ))
}

pub fn fixture_collection_ttc() -> Vec<u8> {
    build_ttc(&[
        build_ttf(&FontSpec::simple(
            "HikariProbeCollectionA",
            "HikariProbeCollectionA-Regular",
            350,
        )),
        build_ttf(&FontSpec::simple(
            "HikariProbeCollectionB",
            "HikariProbeCollectionB-Regular",
            650,
        )),
    ])
}
