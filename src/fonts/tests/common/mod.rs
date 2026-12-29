#![allow(dead_code)]

mod font_fixture;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use font_fixture::{FontSpec, build_ttc, build_ttf};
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
}

impl FakeFace {
    pub fn simple(family: &str, weight: i32, italic: bool, path: &str) -> Self {
        Self {
            family: family.to_owned(),
            weight,
            italic,
            path: path.to_owned(),
        }
    }

    pub fn postscript_name(&self) -> String {
        format!("{}-PS", self.family)
    }
}

#[derive(Default)]
pub struct FakeFonts {
    pub faces: Vec<FakeFace>,
    pub given: Vec<FakeFace>,
}

impl FakeFonts {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn font_bytes(path: &str) -> Arc<[u8]> {
        Arc::from(format!("font:{path}").into_bytes())
    }

    fn add_requested_face(c: &mut FontCollection, f: &FakeFace, request: &str) {
        let sha = format!("sha-{}", f.path);
        c.selections.push(ResolvedFace {
            stage: SelectionStage::Requested,
            requested_family: request.to_owned(),
            path: f.path.clone(),
            sha256: sha.clone(),
            name_match: NameMatch::Family,
            postscript_name: f.postscript_name(),
            ..ResolvedFace::default()
        });
        let name = f
            .path
            .rsplit_once('/')
            .map_or(f.path.as_str(), |(_, tail)| tail);
        c.fonts.push(CollectedFont {
            sha256: sha,
            bytes: Some(Self::font_bytes(&f.path)),
            name: name.to_owned(),
            path: f.path.clone(),
            attachment: String::new(),
            roles: vec![format!("requested {request}")],
            faces: vec![0],
        });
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
        out
    }

    fn collect(
        &self,
        script: &[u8],
        env: &FontServiceEnvironment,
        cancel: Option<&AtomicBool>,
    ) -> Result<FontCollection, FontError> {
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
            return Ok(FontCollection {
                frame_hashes: vec!["frame".to_owned()],
                ..FontCollection::default()
            });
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
        Self::add_requested_face(&mut c, best, family);
        Ok(c)
    }

    fn verify_reimport(
        &self,
        _script: &[u8],
        _collection: &FontCollection,
        _default_family: &str,
    ) -> Result<ReimportCheck, FontError> {
        Ok(ReimportCheck {
            identical: true,
            differing_frames: Vec::new(),
        })
    }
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
        weight: 700,
        subfamily: "Bold".to_owned(),
        ..FontSpec::simple("HikariProbeWeighted", "HikariProbeWeighted-Bold", 520)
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
