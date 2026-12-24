use std::path::PathBuf;
use std::sync::Arc;

use gpui::RenderImage;
use hikari_hunspell::hunspell_spelling_loader;
use hikari_panel_home::SampleSpellingMarks;
use hikari_seams::{SubtitleRenderConfig, SubtitleRenderer, SubtitleSurface};
use hikari_spelling::{
    SpellChecker, SpellMarkKind, SpellStatus, editor_marks, legacy_spelling_text,
};
use hikari_subtitle::SubtitleFormat;
use hikari_video::overlay::{RenderSnapshot, composite_overlay_plain};
use hikari_vsfiltermod::VsFilterModRendererFactory;
use image::{Frame, RgbaImage};
use smallvec::smallvec;

const SKY: [(f32, [u8; 3]); 3] = [
    (0.0, [0x41, 0x56, 0x6B]),
    (0.55, [0x7A, 0x8C, 0x78]),
    (1.0, [0xC7, 0xA2, 0x7A]),
];

/// The renderers Getting started offers: libass, then VSFilterMod when its library loads.
pub struct SampleRenderers {
    vsfiltermod: Option<VsFilterModRendererFactory>,
}

impl SampleRenderers {
    pub fn discover() -> Self {
        Self {
            vsfiltermod: VsFilterModRendererFactory::discover().and_then(Result::ok),
        }
    }

    pub fn names(&self) -> Vec<String> {
        let mut names = vec![hikari_video::selection::LIBASS_PROVIDER.to_owned()];
        if self.vsfiltermod.is_some() {
            names.push(hikari_vsfiltermod::PROVIDER.to_owned());
        }
        names
    }

    /// Qt's `Application::sampleFrame`: `text` drawn by each renderer over a sky gradient.
    pub fn frames(&self, text: &str, width: u32, height: u32) -> Vec<Option<Arc<RenderImage>>> {
        let script = script(text, width, height);
        let mut frames = vec![libass_frame(&script, width, height)];
        if let Some(factory) = &self.vsfiltermod {
            frames.push(vsfiltermod_frame(factory, &script, width, height));
        }
        frames
    }
}

fn sky(t: f32) -> [u8; 3] {
    let upper = SKY
        .iter()
        .position(|(stop, _)| *stop >= t)
        .unwrap_or(SKY.len() - 1)
        .max(1);
    let (a, ca) = SKY[upper - 1];
    let (b, cb) = SKY[upper];
    let f = ((t - a) / (b - a)).clamp(0.0, 1.0);
    std::array::from_fn(|i| (ca[i] as f32 + (cb[i] as f32 - ca[i] as f32) * f).round() as u8)
}

pub(crate) fn sky_bgra(width: u32, height: u32) -> Vec<u8> {
    let (w, h) = (width as usize, height as usize);
    let mut bgra = vec![0u8; w * h * 4];
    let length = (w * w + h * h) as f32;
    for y in 0..h {
        for x in 0..w {
            let [r, g, b] = sky((x * w + y * h) as f32 / length);
            let i = (y * w + x) * 4;
            bgra[i..i + 4].copy_from_slice(&[b, g, r, 255]);
        }
    }
    bgra
}

fn script(text: &str, width: u32, height: u32) -> String {
    format!(
        "[Script Info]\r\nPlayResX: {width}\r\nPlayResY: {height}\r\nScaledBorderAndShadow: Yes\r\nScriptType: v4.00+\r\n\
         WrapStyle: 0\r\n[V4+ Styles]\r\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, \
         OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, \
         BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\r\n\
         Style: Default,Arial,{size},&H00FFFFFF,&H000000FF,&H00000000,&H80000000,-1,0,0,0,100,100,0,0,1,2,1,2,\
         10,10,{margin},1\r\n\r\n[Events]\r\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, \
         Effect, Text\r\nDialogue: 0,0:00:00.00,1:00:00.00,Default,,0000,0000,0000,,{text}\r\n",
        size = height / 6,
        margin = height / 9,
    )
}

fn into_image(bgra: Vec<u8>, width: u32, height: u32) -> Option<Arc<RenderImage>> {
    let image = RgbaImage::from_raw(width, height, bgra)?;
    Some(Arc::new(RenderImage::new(smallvec![Frame::new(image)])))
}

fn libass_frame(script: &str, width: u32, height: u32) -> Option<Arc<RenderImage>> {
    let (w, h) = (width as usize, height as usize);
    let mut bgra = sky_bgra(width, height);
    if let Some(mut renderer) = hikari_libass::try_new_renderer() {
        let snapshot = RenderSnapshot {
            script: script.as_bytes().to_vec(),
            fonts: Vec::new(),
            default_family: String::new(),
            system_fonts: true,
        };
        if renderer.prepare(snapshot).is_ok()
            && let Ok(frame) = renderer.render(1_000_000, width as i32, height as i32)
        {
            composite_overlay_plain(&frame, &mut bgra, w, h, w * 4);
        }
    }
    into_image(bgra, width, height)
}

fn vsfiltermod_frame(
    factory: &VsFilterModRendererFactory,
    script: &str,
    width: u32,
    height: u32,
) -> Option<Arc<RenderImage>> {
    let mut bgra = sky_bgra(width, height);
    let mut rgba = vec![0u8; bgra.len()];
    let mut renderer = factory.renderer();
    let config = SubtitleRenderConfig {
        frame_width: width,
        frame_height: height,
        system_fonts: true,
        ..SubtitleRenderConfig::default()
    };
    let rendered = renderer.configure(&config).is_ok()
        && renderer.set_script(script.as_bytes()).is_ok()
        && renderer
            .render_into(
                1_000,
                None,
                &mut SubtitleSurface {
                    width,
                    height,
                    stride_bytes: width as usize * 4,
                    rgba8_premul: &mut rgba,
                },
            )
            .is_ok();
    if rendered {
        for (dst, src) in bgra
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(rgba.as_chunks::<4>().0)
        {
            let keep = 255 - src[3] as u32;
            for (d, s) in [(0, 2), (1, 1), (2, 0)] {
                dst[d] = (src[s] as u32 + (dst[d] as u32 * keep + 127) / 255).min(255) as u8;
            }
        }
    }
    into_image(bgra, width, height)
}

/// Qt's `sampleSpellingMarks`: a checker of its own, reloaded when the chosen dictionary changes.
pub fn sample_spelling(folders: Vec<PathBuf>) -> SampleSpellingMarks {
    let text = legacy_spelling_text(true);
    let mut loaded: Option<(String, Option<SpellChecker>)> = None;
    Box::new(move |line, symbol| {
        if loaded.as_ref().is_none_or(|(name, _)| name != symbol) {
            let mut checker = SpellChecker::new(folders.clone(), Some(hunspell_spelling_loader()));
            let ready = checker.initialize(symbol) == SpellStatus::Ready;
            loaded = Some((symbol.to_owned(), ready.then_some(checker)));
        }
        let Some((_, Some(checker))) = loaded.as_mut() else {
            return Vec::new();
        };
        editor_marks(line, SubtitleFormat::Ass, checker, &text, true)
            .marks
            .into_iter()
            .filter(|mark| matches!(mark.kind, SpellMarkKind::Misspell(_)))
            .map(|mark| mark.range)
            .collect()
    })
}
