use crate::faces::{CachedTextMeasurePort, SfntGlyphOutlinePort};
use crate::service::{
    FontAttachment, FontRequest, FontServiceEnvironment, FontServicePort, ResolvedFace,
    fallback_faces, read_font_file,
};
use crate::session::sha256_hex;
use crate::sfnt::font_names;
use crate::text_outline::FaceBytes;
use hikari_seams::{
    GlyphOutlinePort, GlyphStyle, TextExtents, TextMeasurePort, TextMeasureStyle, TextOutline,
};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

type Face = Option<FaceBytes>;

/// The fonts that a file is drawn with before the installed ones.
pub struct OwnFonts {
    service: Arc<dyn FontServicePort>,
    environment: FontServiceEnvironment,
    names: HashSet<String>,
    faces: Mutex<HashMap<(String, bool, bool), Face>>,
    installed: Mutex<HashMap<String, Arc<[u8]>>>,
}

impl OwnFonts {
    /// `fonts` are in the order in which the picture is given them.
    pub fn new(service: Arc<dyn FontServicePort>, fonts: Vec<FontAttachment>) -> Arc<Self> {
        let names = fonts.iter().flat_map(|font| font_names(&font.bytes));
        Arc::new(Self {
            names: names.map(|name| name.to_lowercase()).collect(),
            service,
            environment: FontServiceEnvironment {
                attachments: fonts,
                ..FontServiceEnvironment::default()
            },
            faces: Mutex::default(),
            installed: Mutex::default(),
        })
    }

    pub fn environment(&self) -> &FontServiceEnvironment {
        &self.environment
    }

    /// Measures with these fonts where the picture draws them, and with `installed` elsewhere.
    pub fn measure_before(
        self: &Arc<Self>,
        installed: Arc<dyn TextMeasurePort>,
    ) -> Arc<dyn TextMeasurePort> {
        if self.names.is_empty() {
            return installed;
        }
        let own = Arc::clone(self);
        Arc::new(OwnMeasure {
            fonts: Arc::clone(self),
            own: CachedTextMeasurePort::isolated_with_faces(move |style| {
                own.face(&style.font_family, style.bold, style.italic)
            }),
            installed,
        })
    }

    /// As [`Self::measure_before`], for the outlines of glyphs.
    pub fn outlines_before(
        self: &Arc<Self>,
        installed: Arc<dyn GlyphOutlinePort>,
    ) -> Arc<dyn GlyphOutlinePort> {
        if self.names.is_empty() {
            return installed;
        }
        let own = Arc::clone(self);
        let others = Arc::clone(self);
        Arc::new(OwnOutlines {
            fonts: Arc::clone(self),
            own: SfntGlyphOutlinePort::new(move |style| {
                own.face(&style.family, style.bold, style.italic)
            })
            .with_fallback(move |style, characters| {
                fallback_faces(
                    others.service.as_ref(),
                    &others.environment,
                    (&style.family, style.bold, style.italic),
                    characters,
                    |face| others.attached(face).or_else(|| others.installed(face)),
                )
            }),
            installed,
        })
    }

    /// The face of these fonts that the renderer draws `family` with. `None` when it draws an installed one.
    fn face(&self, family: &str, bold: bool, italic: bool) -> Face {
        let name = family.trim_start_matches('@').to_lowercase();
        if !self.names.contains(&name) {
            return None;
        }
        let key = (name, bold, italic);
        let known = |faces: &HashMap<_, Face>| faces.get(&key).cloned();
        let faces = || self.faces.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(face) = known(&faces()) {
            return face;
        }
        let face = self.drawn_face(family, bold, italic);
        faces().insert(key, face.clone());
        face
    }

    fn drawn_face(&self, family: &str, bold: bool, italic: bool) -> Face {
        let request = FontRequest {
            family: family.to_owned(),
            bold,
            italic,
            text: "a".to_owned(),
        };
        let report = self.service.resolve(&self.environment, &[request]).ok()?;
        let drawn = report.requests.first()?.faces.iter();
        let mut drawn = drawn.filter_map(|&at| report.faces.get(at));
        self.attached(drawn.find(|face| face.code == 0)?)
    }

    fn attached(&self, face: &ResolvedFace) -> Face {
        let mut fonts = self.environment.attachments.iter();
        let font = fonts
            .find(|font| font.name == face.attachment && sha256_hex(&font.bytes) == face.sha256)?;
        Some((
            Arc::clone(&font.bytes),
            u32::try_from(face.face_index).ok()?,
        ))
    }

    fn installed(&self, face: &ResolvedFace) -> Face {
        let index = u32::try_from(face.face_index).ok()?;
        let files = || {
            self.installed
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
        };
        let known = files().get(&face.path).cloned();
        let bytes = match known {
            Some(bytes) => bytes,
            None => {
                let bytes: Arc<[u8]> = read_font_file(Path::new(&face.path))?.into();
                files().insert(face.path.clone(), Arc::clone(&bytes));
                bytes
            }
        };
        Some((bytes, index))
    }
}

struct OwnMeasure {
    fonts: Arc<OwnFonts>,
    own: CachedTextMeasurePort,
    installed: Arc<dyn TextMeasurePort>,
}

impl OwnMeasure {
    fn port(&self, style: &TextMeasureStyle) -> &dyn TextMeasurePort {
        let own = (self.fonts).face(&style.font_family, style.bold, style.italic);
        match own {
            Some(_) => &self.own,
            None => self.installed.as_ref(),
        }
    }
}

impl TextMeasurePort for OwnMeasure {
    fn measure(&self, style: &TextMeasureStyle, text: &str) -> Option<TextExtents> {
        self.port(style).measure(style, text)
    }

    fn covers(&self, style: &TextMeasureStyle, text: &str) -> bool {
        self.port(style).covers(style, text)
    }

    fn measure_many(
        &self,
        style: &TextMeasureStyle,
        texts: &[&str],
        out: &mut Vec<Option<TextExtents>>,
    ) {
        self.port(style).measure_many(style, texts, out);
    }
}

struct OwnOutlines {
    fonts: Arc<OwnFonts>,
    own: SfntGlyphOutlinePort,
    installed: Arc<dyn GlyphOutlinePort>,
}

impl GlyphOutlinePort for OwnOutlines {
    fn outline(&self, style: &GlyphStyle, utf8: &str) -> Option<TextOutline> {
        match self.fonts.face(&style.family, style.bold, style.italic) {
            Some(_) => self.own.outline(style, utf8),
            None => self.installed.outline(style, utf8),
        }
    }
}
