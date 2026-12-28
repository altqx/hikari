use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use hikari_ass::load_ass;
use hikari_fonts::subset::{face_count, may_be_subset};
use hikari_fonts::{
    CollectedFont, CollectorAction, CollectorDocument, FontAttachment, FontCollection,
    FontCollector, FontDiffItem, FontError, FontServiceEnvironment, FontServicePort, NoteKind,
    UsedFaceStatus, sha256_hex,
};
use hikari_matroska::mux::picks::free_name;
use hikari_matroska::mux::{
    MatroskaPart, MkvToolNixTools, MuxAttachmentPlan, MuxError, MuxMismatch, MuxPlan, MuxSource,
    MuxTrackPlan, SourceAttachment, TrackType, extract_to_files, font_mime_type, read_source,
};
use hikari_subtitle::{Document, SharedLine, embedding_restricted};

use super::{not_writable, unreadable};

const ASS_CODEC: &str = "SubStationAlpha";
const MATROSKA: &str = "Matroska";

/// An ASS track of the plan and its text, without fonts of its own.
pub(super) struct Text {
    pub(super) file: PathBuf,
    pub(super) id: u64,
    pub(super) script: Vec<u8>,
}

impl Text {
    pub(super) fn is_of(&self, track: &MuxTrackPlan) -> bool {
        track.source_track_id == self.id && track.source_file == self.file
    }
}

pub(super) struct Font {
    pub(super) name: String,
    pub(super) sha256: String,
    pub(super) bytes: Arc<[u8]>,
}

impl Font {
    pub(super) fn new(name: String, bytes: Arc<[u8]>) -> Self {
        Self {
            sha256: sha256_hex(&bytes),
            name,
            bytes,
        }
    }

    fn as_attachment(&self) -> FontAttachment {
        FontAttachment {
            name: self.name.clone(),
            bytes: Arc::clone(&self.bytes),
        }
    }
}

/// What the font check looks at. Reading it takes as long as reading the whole video, so it is
/// read once and checked again for each choice of tracks.
pub(super) struct FontInputs {
    texts: Vec<Text>,
    /// The fonts in the video, with their places in the plan's source attachments.
    pub(super) in_video: Vec<(usize, Font)>,
    in_script: Vec<Font>,
    in_folders: Vec<FontAttachment>,
    pub(super) folder: PathBuf,
}

impl FontInputs {
    pub(super) fn read(
        tools: &MkvToolNixTools,
        source: &MuxSource,
        plan: &MuxPlan,
        in_script: &[FontAttachment],
        folder: &Path,
        in_folders: Vec<FontAttachment>,
        cancel: &AtomicBool,
    ) -> Result<Self, MuxError> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let folder = folder.join(format!("fonts-{number}"));
        fs::create_dir_all(&folder).map_err(not_writable(&folder))?;
        let mut inputs = Self {
            texts: Vec::new(),
            in_video: Vec::new(),
            in_script: in_script.iter().map(font_from).collect(),
            in_folders,
            folder,
        };
        let video = plan.tracks.iter().find(|track| track.from_source);
        if let Some(video) = video.filter(|_| source.container_type == MATROSKA) {
            inputs.read_video(tools, source, &video.source_file, plan, cancel)?;
            for (at, file) in plan.appended.iter().enumerate() {
                inputs.read_appended(tools, at, file, plan, cancel)?;
            }
        }
        for (track, planned) in plan.tracks.iter().enumerate() {
            if planned.from_source || planned.codec != ASS_CODEC {
                continue;
            }
            let file = &planned.source_file;
            if file.extension().is_some_and(|ending| ending == "ass") {
                inputs.add_text(planned, file)?;
                continue;
            }
            let text = inputs.folder.join(format!("track-{track}.ass"));
            let part = [(planned.source_track_id, text.clone())];
            extract_to_files(tools, file, MatroskaPart::Tracks, &part, Some(cancel))?;
            inputs.add_text(planned, &text)?;
        }
        Ok(inputs)
    }

    fn read_video(
        &mut self,
        tools: &MkvToolNixTools,
        source: &MuxSource,
        video: &Path,
        plan: &MuxPlan,
        cancel: &AtomicBool,
    ) -> Result<(), MuxError> {
        for (index, font) in extract_fonts(tools, video, source, &self.folder, cancel)? {
            self.in_video.push((index, font));
        }
        let texts: Vec<(&MuxTrackPlan, PathBuf)> = plan
            .tracks
            .iter()
            .enumerate()
            .filter(|(_, track)| track.from_source)
            .filter(|(_, track)| track.track_type == TrackType::Subtitles)
            .filter(|(_, track)| track.codec == ASS_CODEC)
            .map(|(index, track)| {
                let file = self.folder.join(format!("track-{index}.ass"));
                (track, file)
            })
            .collect();
        let files: Vec<_> = texts
            .iter()
            .map(|(track, file)| (track.source_track_id, file.clone()))
            .collect();
        extract_to_files(tools, video, MatroskaPart::Tracks, &files, Some(cancel))?;
        for (track, file) in &texts {
            self.add_text(track, file)?;
        }
        Ok(())
    }

    fn read_appended(
        &mut self,
        tools: &MkvToolNixTools,
        at: usize,
        file: &Path,
        plan: &MuxPlan,
        cancel: &AtomicBool,
    ) -> Result<(), MuxError> {
        let source = read_source(tools, file, Some(cancel))?;
        if source.container_type != MATROSKA {
            return Ok(());
        }
        let has = |track: &&MuxTrackPlan| {
            let mut same = source.tracks.iter();
            same.any(|other| other.id == track.source_track_id && other.codec == ASS_CODEC)
        };
        let of_video = plan.tracks.iter().filter(|track| track.from_source);
        for track in of_video.filter(has) {
            let id = track.source_track_id;
            let text = self.folder.join(format!("appended-{at}-{id}.ass"));
            let part = [(id, text.clone())];
            extract_to_files(tools, file, MatroskaPart::Tracks, &part, Some(cancel))?;
            self.add_text(track, &text)?;
        }
        Ok(())
    }

    fn add_text(&mut self, track: &MuxTrackPlan, file: &Path) -> Result<(), MuxError> {
        let script = fs::read(file).map_err(unreadable(file))?;
        self.texts.push(Text {
            file: track.source_file.clone(),
            id: track.source_track_id,
            script,
        });
        Ok(())
    }

    /// Everything the renderer may take a font from besides this computer's own.
    fn offered(&self) -> Vec<FontAttachment> {
        let in_video = self.in_video.iter().map(|(_, font)| font);
        in_video
            .chain(&self.in_script)
            .map(Font::as_attachment)
            .chain(self.in_folders.iter().cloned())
            .collect()
    }

    pub(super) fn kept<'a>(&'a self, plan: &'a MuxPlan) -> impl Iterator<Item = &'a Text> {
        let is_kept = |text: &&Text| {
            let mut kept = plan.tracks.iter().filter(|track| track.keep);
            kept.any(|track| text.is_of(track))
        };
        self.texts.iter().filter(is_kept)
    }
}

fn font_from(font: &FontAttachment) -> Font {
    Font::new(font.name.clone(), Arc::clone(&font.bytes))
}

fn is_font(attachment: &SourceAttachment) -> bool {
    const ENDINGS: [&str; 4] = ["ttf", "otf", "ttc", "otc"];
    let kind = attachment.content_type.to_ascii_lowercase();
    let ending = Path::new(&attachment.file_name).extension();
    ["font", "truetype", "opentype"]
        .iter()
        .any(|word| kind.contains(word))
        || ending.is_some_and(|e| ENDINGS.iter().any(|known| e.eq_ignore_ascii_case(known)))
}

/// The fonts that `file` has attached.
pub(super) fn fonts_in(
    tools: &MkvToolNixTools,
    file: &Path,
    source: &MuxSource,
    folder: &Path,
) -> Result<Vec<FontAttachment>, MuxError> {
    if source.container_type != MATROSKA {
        return Ok(Vec::new());
    }
    let fonts = extract_fonts(tools, file, source, folder, &AtomicBool::new(false))?;
    let fonts = fonts.iter().map(|(_, font)| font.as_attachment());
    Ok(fonts.collect())
}

/// The font attachments of a Matroska file, with their places in its list of attachments.
fn extract_fonts(
    tools: &MkvToolNixTools,
    matroska: &Path,
    source: &MuxSource,
    folder: &Path,
    cancel: &AtomicBool,
) -> Result<Vec<(usize, Font)>, MuxError> {
    let fonts: Vec<_> = source
        .attachments
        .iter()
        .enumerate()
        .filter(|(_, attachment)| is_font(attachment))
        .map(|(index, attachment)| {
            let file = folder.join(format!("attachment-{index}"));
            (index, attachment, file)
        })
        .collect();
    let files: Vec<_> = fonts
        .iter()
        .map(|(_, attachment, file)| (attachment.id, file.clone()))
        .collect();
    extract_to_files(
        tools,
        matroska,
        MatroskaPart::Attachments,
        &files,
        Some(cancel),
    )?;
    fonts
        .into_iter()
        .map(|(index, attachment, file)| {
            let bytes = fs::read(&file).map_err(unreadable(&file))?;
            Ok((index, Font::new(attachment.file_name.clone(), bytes.into())))
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum FontPlace {
    /// Its place in the plan's source attachments.
    InVideo(usize),
    /// A file to attach.
    New(PathBuf),
}

pub(super) struct MuxFont {
    pub(super) place: FontPlace,
    pub(super) name: String,
    pub(super) used: bool,
    /// Its licence doesn't let it be embedded.
    pub(super) restricted: bool,
    pub(super) can_be_subset: bool,
}

impl MuxFont {
    /// What the video already carries stays when it is used. A restricted font waits for the user.
    fn starts_ticked(&self) -> bool {
        self.used && !(self.restricted && matches!(self.place, FontPlace::New(_)))
    }
}

pub(super) type FontTicks = HashMap<FontPlace, bool>;

pub(super) fn is_ticked(font: &MuxFont, ticks: &FontTicks) -> bool {
    let chosen = ticks.get(&font.place).copied();
    chosen.unwrap_or_else(|| font.starts_ticked())
}

#[derive(Default)]
pub(super) struct FontCheck {
    pub(super) fonts: Vec<MuxFont>,
    pub(super) missing: Vec<String>,
    pub(super) substituted: Vec<String>,
    /// Families and the characters they don't have.
    pub(super) without_characters: Vec<(String, String)>,
    /// The kept tracks look the same with only the used fonts.
    pub(super) looks_the_same: bool,
    pub(super) diff_items: Vec<FontDiffItem>,
}

impl FontCheck {
    pub(super) fn used(&self) -> usize {
        self.fonts.iter().filter(|font| font.used).count()
    }

    pub(super) fn has_rows(&self) -> bool {
        !(self.fonts.is_empty()
            && self.missing.is_empty()
            && self.substituted.is_empty()
            && self.without_characters.is_empty())
    }

    pub(super) fn waits_for_a_tick(&self, ticks: &FontTicks) -> bool {
        let left_out = |font: &MuxFont| font.used && !is_ticked(font, ticks);
        self.fonts.iter().any(left_out)
    }

    pub(super) fn may_be_proven(&self, ticks: &FontTicks) -> bool {
        self.looks_the_same && !self.waits_for_a_tick(ticks)
    }

    pub(super) fn ticks_of(&self, chosen: &BTreeMap<String, bool>) -> FontTicks {
        let named = self.fonts.iter().filter_map(|font| {
            let keep = chosen.get(&font.name)?;
            Some((font.place.clone(), *keep))
        });
        named.collect()
    }

    pub(super) fn against_the_check(&self, ticks: &FontTicks) -> Vec<(String, Option<bool>)> {
        let fonts = self.fonts.iter().map(|font| {
            let tick = is_ticked(font, ticks);
            (
                font.name.clone(),
                (tick != font.starts_ticked()).then_some(tick),
            )
        });
        fonts.collect()
    }

    /// The ticks that made `plan`, whichever folder its fonts were written to.
    pub(super) fn ticks_in(&self, plan: &MuxPlan) -> FontTicks {
        let attached = |file: &Path| {
            let mut files = plan.attachments.iter().map(|attachment| &attachment.path);
            files.any(|attached| attached.file_name() == file.file_name())
        };
        let ticked = |font: &MuxFont| match &font.place {
            FontPlace::InVideo(index) => plan
                .source_attachments
                .get(*index)
                .is_some_and(|attachment| attachment.keep),
            FontPlace::New(file) => attached(file),
        };
        let fonts = self.fonts.iter();
        fonts
            .map(|font| (font.place.clone(), ticked(font)))
            .collect()
    }

    pub(super) fn apply(&self, ticks: &FontTicks, plan: &mut MuxPlan) {
        plan.attachments.retain(|attachment| !attachment.is_font);
        let others = plan.attachments.iter();
        let mut names: BTreeSet<String> = others.map(|other| other.name.to_lowercase()).collect();
        for font in &self.fonts {
            let ticked = is_ticked(font, ticks);
            match &font.place {
                FontPlace::InVideo(index) => {
                    if let Some(attachment) = plan.source_attachments.get_mut(*index) {
                        attachment.keep = ticked;
                    }
                    if ticked {
                        names.insert(font.name.to_lowercase());
                    }
                }
                FontPlace::New(file) if ticked => {
                    let name = free_name(&font.name, &names);
                    names.insert(name.to_lowercase());
                    plan.attachments.push(MuxAttachmentPlan {
                        path: file.clone(),
                        mime_type: font_mime_type(&name, plan.legacy_font_types).to_owned(),
                        name,
                        description: None,
                        keep: true,
                        is_font: true,
                    });
                }
                FontPlace::New(_) => {}
            }
        }
    }
}

/// Finds the fonts the kept ASS tracks use, by Collect fonts' rules.
pub(super) fn check_fonts(
    service: &dyn FontServicePort,
    inputs: &FontInputs,
    plan: &MuxPlan,
    cancel: &AtomicBool,
) -> Result<FontCheck, FontCheckError> {
    let loaded: Vec<(&Text, Document<SharedLine>)> = inputs
        .kept(plan)
        .map(|text| (text, Document::new(load_ass(&text.script).document)))
        .collect();
    let documents: Vec<_> = loaded
        .iter()
        .enumerate()
        .map(|(tab, (text, document))| CollectorDocument {
            tab: i32::try_from(tab).unwrap_or(i32::MAX),
            ass: true,
            script: text.script.clone(),
            document: Some(document),
        })
        .collect();
    if documents.is_empty() {
        return listed(inputs, &[], &BTreeSet::new(), FontCheck::default());
    }
    let review = FontCollector::new(service, None).prepare(
        &documents,
        CollectorAction::Attach,
        Some(cancel),
        inputs.offered(),
        None,
    )?;
    if review.retrieve_failed {
        return Err(FontCheckError::Renderer(FontError::RendererUnavailable));
    }

    let missing: BTreeSet<String> = review
        .faces
        .iter()
        .filter(|face| face.status == UsedFaceStatus::Missing)
        .map(|face| face.family.clone())
        .collect();
    let substituted = review
        .substituted_families
        .iter()
        .filter(|family| !missing.iter().any(|m| m.eq_ignore_ascii_case(family)))
        .cloned()
        .collect();
    let without_characters = review
        .found
        .values()
        .flat_map(|block| &block.warnings)
        .filter(|note| note.kind == NoteKind::MissingCharacters)
        .map(|note| (note.family.clone(), note.a.clone()))
        .collect();
    let looks_the_same = review.looks_the_same();
    let diff_items = review.font_diff_items();
    let used: Vec<Font> = review
        .files
        .iter()
        .filter_map(|file| {
            let bytes = file.bytes.clone().filter(|bytes| !bytes.is_empty())?;
            Some(Font::new(file.name.clone(), bytes))
        })
        .collect();
    let drawn_with: BTreeSet<&str> = review
        .renderer_files
        .iter()
        .map(|file| file.sha256.as_str())
        .collect();
    listed(
        inputs,
        &used,
        &drawn_with,
        FontCheck {
            fonts: Vec::new(),
            missing: missing.into_iter().collect(),
            substituted,
            without_characters,
            looks_the_same,
            diff_items,
        },
    )
}

/// The video's fonts first, then the used ones it lacks, then the script's other fonts.
/// `drawn_with` are fonts that no style names, but that the renderer drew characters with.
fn listed(
    inputs: &FontInputs,
    used: &[Font],
    drawn_with: &BTreeSet<&str>,
    mut check: FontCheck,
) -> Result<FontCheck, FontCheckError> {
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for (index, font) in &inputs.in_video {
        let is_used = used.iter().any(|u| u.sha256 == font.sha256)
            || drawn_with.contains(font.sha256.as_str());
        check.fonts.push(MuxFont {
            place: FontPlace::InVideo(*index),
            name: font.name.clone(),
            used: is_used && seen.insert(&font.sha256),
            restricted: embedding_restricted(&font.bytes),
            can_be_subset: false,
        });
    }
    let in_video: BTreeSet<&str> = inputs
        .in_video
        .iter()
        .map(|(_, font)| font.sha256.as_str())
        .collect();
    for (font, is_used) in used
        .iter()
        .map(|font| (font, true))
        .chain(inputs.in_script.iter().map(|font| {
            let is_used = drawn_with.contains(font.sha256.as_str());
            (font, is_used)
        }))
    {
        if !in_video.contains(font.sha256.as_str()) && seen.insert(&font.sha256) {
            check.fonts.push(MuxFont {
                place: FontPlace::New(written(font, &inputs.folder)?),
                name: font.name.clone(),
                used: is_used,
                restricted: embedding_restricted(&font.bytes),
                can_be_subset: can_be_subset(&font.bytes),
            });
        }
    }
    Ok(check)
}

fn can_be_subset(font: &[u8]) -> bool {
    (0..face_count(font)).any(|face| may_be_subset(font, face))
}

fn written(font: &Font, folder: &Path) -> Result<PathBuf, FontCheckError> {
    let file = folder.join(&font.sha256);
    if !file.exists() {
        fs::write(&file, &font.bytes).map_err(not_writable(&file))?;
    }
    Ok(file)
}

/// What to attach when the check couldn't run: all the subtitles bring, as MKVToolNix would.
pub(super) fn unchecked(fonts: &[FontAttachment], folder: &Path) -> FontCheck {
    let fonts = fonts.iter().filter_map(|font| {
        let font = font_from(font);
        let file = written(&font, folder).ok()?;
        Some(MuxFont {
            place: FontPlace::New(file),
            restricted: embedding_restricted(&font.bytes),
            can_be_subset: false,
            name: font.name,
            used: true,
        })
    });
    FontCheck {
        fonts: fonts.collect(),
        ..FontCheck::default()
    }
}

#[derive(Debug)]
pub(super) enum FontCheckError {
    Mux(MuxError),
    Renderer(FontError),
}

impl From<MuxError> for FontCheckError {
    fn from(error: MuxError) -> Self {
        Self::Mux(error)
    }
}

impl From<FontError> for FontCheckError {
    fn from(error: FontError) -> Self {
        Self::Renderer(error)
    }
}

/// Renders the kept ASS tracks again with only the fonts read back from the muxed file (Q944).
#[derive(Clone)]
pub(super) struct FontProof {
    pub(super) service: Arc<dyn FontServicePort>,
    pub(super) inputs: Arc<FontInputs>,
    pub(super) plan: MuxPlan,
    pub(super) renamed: Vec<(PathBuf, u64, Vec<u8>)>,
}

impl FontProof {
    /// `None` when the check before the mux already said that the tracks will look different.
    pub(super) fn new(
        service: &Arc<dyn FontServicePort>,
        inputs: &Arc<FontInputs>,
        check: &FontCheck,
        ticks: &FontTicks,
        plan: &MuxPlan,
    ) -> Option<Self> {
        check.may_be_proven(ticks).then(|| Self {
            service: Arc::clone(service),
            inputs: Arc::clone(inputs),
            plan: plan.clone(),
            renamed: Vec::new(),
        })
    }

    pub(super) fn check(
        &self,
        tools: &MkvToolNixTools,
        muxed: &Path,
        cancel: &AtomicBool,
    ) -> Result<Vec<MuxMismatch>, MuxError> {
        let folder = self.inputs.folder.join("read-back");
        fs::create_dir_all(&folder).map_err(not_writable(&folder))?;
        let source = read_source(tools, muxed, Some(cancel))?;
        let fonts = extract_fonts(tools, muxed, &source, &folder, cancel)?;
        let fonts: Vec<Font> = fonts.into_iter().map(|(_, font)| font).collect();
        self.differences(&fonts, cancel)
    }

    pub(super) fn differences(
        &self,
        fonts: &[Font],
        cancel: &AtomicBool,
    ) -> Result<Vec<MuxMismatch>, MuxError> {
        let environment = FontServiceEnvironment {
            external_fonts: self.inputs.offered(),
            ..FontServiceEnvironment::default()
        };
        let read_back: Vec<CollectedFont> = fonts
            .iter()
            .map(|font| CollectedFont {
                sha256: font.sha256.clone(),
                bytes: Some(Arc::clone(&font.bytes)),
                name: font.name.clone(),
                ..CollectedFont::default()
            })
            .collect();
        let mut mismatches = Vec::new();
        for text in self.inputs.kept(&self.plan) {
            let mut renamed = self.renamed.iter();
            let renamed = renamed.find(|(file, id, _)| *file == text.file && *id == text.id);
            let muxed = renamed.map_or(&text.script, |(_, _, script)| script);
            let drawn = self
                .service
                .collect(&text.script, &environment, Some(cancel))
                .and_then(|before| {
                    let with_its_own = FontCollection {
                        fonts: read_back.clone(),
                        ..before
                    };
                    self.service.verify_reimport(muxed, &with_its_own, "")
                });
            let looks_the_same = match drawn {
                Err(FontError::Cancelled) => return Err(MuxError::Cancelled),
                drawn => drawn.is_ok_and(|drawn| drawn.identical),
            };
            if !looks_the_same {
                let mut kept = self.plan.tracks.iter().filter(|track| track.keep);
                let number = kept.position(|track| text.is_of(track));
                mismatches.extend(number.map(|at| MuxMismatch::Fonts { number: at + 1 }));
            }
        }
        Ok(mismatches)
    }
}

#[cfg(test)]
mod tests {
    use hikari_font_sys::LibassFontService;
    use hikari_matroska::mux::SourceAttachmentPlan;

    use super::super::subset::with_fonts;
    use super::*;

    const SCRIPT: &[u8] = b"[Script Info]\nScriptType: v4.00+\nPlayResX: 640\nPlayResY: 360\n\n\
[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, \
BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, \
Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
Style: A,HikariAttachedTest,40,&H00FFFFFF,&H00FFFFFF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,0,2,9,9,9,1\n\n\
[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
Dialogue: 0,0:00:00.00,0:00:02.00,A,,0,0,0,,Abc\n";

    fn test_font() -> Font {
        let file = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/attachments/HikariAttachedTest.ttf");
        Font::new("Test.ttf".to_owned(), fs::read(file).unwrap().into())
    }

    fn whole_font() -> Vec<u8> {
        let file = Path::new(env!("CARGO_MANIFEST_DIR"));
        fs::read(file.join("../../assets/fonts/dejavu/DejaVuSans.ttf")).unwrap()
    }

    fn without_the_right_to_subset(mut font: Vec<u8>) -> Vec<u8> {
        const FS_TYPE: usize = 8;
        let entry = font.windows(4).position(|tag| tag == b"OS/2").unwrap();
        let start = font[entry + 8..entry + 12].try_into().unwrap();
        let at = u32::from_be_bytes(start) as usize + FS_TYPE;
        font[at..at + 2].copy_from_slice(&0x0100_u16.to_be_bytes());
        font
    }

    fn bench(name: &str, in_video: Vec<Font>, in_script: Vec<Font>) -> (FontInputs, MuxPlan) {
        let folder = std::env::temp_dir().join(format!("hikari-{name}-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let source_attachments = in_video
            .iter()
            .enumerate()
            .map(|(index, font)| SourceAttachmentPlan {
                source_file: "video.mkv".into(),
                id: index as u64 + 1,
                name: font.name.clone(),
                size: font.bytes.len() as u64,
                keep: true,
            })
            .collect();
        let plan = MuxPlan {
            tracks: vec![
                MuxTrackPlan::new("video.mkv", 0, TrackType::Video, "HEVC"),
                MuxTrackPlan::new("subtitles.ass", 0, TrackType::Subtitles, ASS_CODEC),
            ],
            source_attachments,
            ..MuxPlan::default()
        };
        let inputs = FontInputs {
            texts: vec![Text {
                file: "subtitles.ass".into(),
                id: 0,
                script: SCRIPT.to_vec(),
            }],
            in_video: in_video.into_iter().enumerate().collect(),
            in_script,
            in_folders: Vec::new(),
            folder,
        };
        (inputs, plan)
    }

    #[test]
    fn each_used_font_goes_in_once_and_the_file_is_drawn_with_its_own_fonts() {
        if !hikari_font_sys::is_vcpkg_enabled() {
            return;
        }
        let service: Arc<dyn FontServicePort> = Arc::new(LibassFontService::new());
        let old = Font::new("Old.ttf".to_owned(), Arc::from(*b"not used"));
        let ticks = FontTicks::new();
        let never = AtomicBool::new(false);

        let (inputs, mut plan) = bench("in-video", vec![test_font(), test_font(), old], Vec::new());
        let check = check_fonts(service.as_ref(), &inputs, &plan, &never).unwrap();
        assert!(check.missing.is_empty() && check.looks_the_same);
        check.apply(&ticks, &mut plan);
        let kept: Vec<bool> = plan.source_attachments.iter().map(|a| a.keep).collect();
        assert_eq!(kept, [true, false, false]);
        assert!(plan.attachments.is_empty());

        let old = inputs.in_video[2].1.sha256.clone();
        let drawn_with = BTreeSet::from([old.as_str()]);
        let with_fallback =
            listed(&inputs, &[test_font()], &drawn_with, FontCheck::default()).unwrap();
        let used: Vec<bool> = with_fallback.fonts.iter().map(|font| font.used).collect();
        assert_eq!(used, [true, false, true]);

        let inputs = Arc::new(inputs);
        let proof = FontProof::new(&service, &inputs, &check, &ticks, &plan).unwrap();
        assert_eq!(proof.differences(&[test_font()], &never).unwrap(), []);
        assert_eq!(
            proof.differences(&[], &never).unwrap(),
            [MuxMismatch::Fonts { number: 2 }]
        );

        let other = Font::new("test.TTF".to_owned(), Arc::from(*b"another font"));
        let (inputs, mut plan) = bench("in-script", vec![other], vec![test_font()]);
        let check = check_fonts(service.as_ref(), &inputs, &plan, &never).unwrap();
        let keep_the_old_one = FontTicks::from([(FontPlace::InVideo(0), true)]);
        check.apply(&keep_the_old_one, &mut plan);
        assert!(plan.source_attachments[0].keep);
        assert_eq!(plan.attachments.len(), 1);
        assert_eq!(plan.attachments[0].name, "Test (2).ttf");
        assert_eq!(
            fs::read(&plan.attachments[0].path).unwrap(),
            *test_font().bytes
        );

        let mut elsewhere = plan.clone();
        for attachment in &mut elsewhere.attachments {
            attachment.path = Path::new("/kept").join(attachment.path.file_name().unwrap());
        }
        let mut again = plan.clone();
        check.apply(&check.ticks_in(&elsewhere), &mut again);
        assert_eq!(again, plan);

        plan.tracks[1].keep = false;
        let check = check_fonts(service.as_ref(), &inputs, &plan, &never).unwrap();
        assert_eq!(check.used(), 0);
    }

    #[test]
    fn a_subset_is_renamed_in_the_muxed_script_and_draws_the_same() {
        if !hikari_font_sys::is_vcpkg_enabled() {
            return;
        }
        let service: Arc<dyn FontServicePort> = Arc::new(LibassFontService::new());
        let never = AtomicBool::new(false);
        let script = String::from_utf8(SCRIPT.to_vec()).unwrap();
        let script = script
            .replace("HikariAttachedTest", "DejaVu Sans")
            .replace("Abc", "office {\\fnDejaVu Sans}A\u{301}V \u{644}\u{627}");
        let subset = |name: &str, font: Vec<u8>, in_the_video_too: bool| {
            let font = Font::new("DejaVuSans.ttf".to_owned(), font.into());
            let (mut inputs, mut plan) = bench(name, Vec::new(), vec![font]);
            inputs.texts[0].script = script.clone().into_bytes();
            if in_the_video_too {
                let mut track = MuxTrackPlan::new("video.mkv", 1, TrackType::Subtitles, ASS_CODEC);
                track.from_source = true;
                plan.tracks.push(track);
                inputs.texts.push(Text {
                    file: "video.mkv".into(),
                    id: 1,
                    script: script.clone().into_bytes(),
                });
            }
            plan.subset_fonts = true;
            let check = check_fonts(service.as_ref(), &inputs, &plan, &never).unwrap();
            check.apply(&FontTicks::new(), &mut plan);
            assert_eq!(plan.attachments.len(), 1);
            let ticks = FontTicks::new();
            let proof = FontProof::new(&service, &Arc::new(inputs), &check, &ticks, &plan);
            let can_be_subset = check.fonts[0].can_be_subset;
            let with = with_fonts(plan.clone(), Some(proof.unwrap()), &never).unwrap();
            (plan, with, can_be_subset)
        };

        let (plan, with, can_be_subset) = subset("subset", whole_font(), false);
        assert!(can_be_subset && with.whole.is_empty());
        assert_eq!(fs::read(&plan.attachments[0].path).unwrap(), whole_font());
        let bytes = fs::read(&with.plan.attachments[0].path).unwrap();
        assert!(bytes.len() < whole_font().len() / 10);
        let family = hikari_fonts::sfnt::font_names(&bytes)[0].clone();
        let muxed = fs::read_to_string(&with.plan.tracks[1].source_file).unwrap();
        assert_eq!(muxed, script.replace("DejaVu Sans", &family));
        assert_ne!(muxed, script);
        let subset_font = Font::new("DejaVuSans.ttf".to_owned(), bytes.into());
        let proof = with.proof.unwrap();
        assert_eq!(proof.differences(&[subset_font], &never).unwrap(), []);
        assert_eq!(proof.differences(&[], &never).unwrap().len(), 1);

        let locked = without_the_right_to_subset(whole_font());
        let (plan, with, can_be_subset) = subset("not-subset", locked, false);
        assert!(!can_be_subset);
        assert_eq!(with.whole, ["DejaVuSans.ttf"]);
        assert_eq!(with.plan, plan);

        let (plan, with, _) = subset("subset-for-two", whole_font(), true);
        assert_eq!(with.whole, ["DejaVuSans.ttf"]);
        assert_eq!(with.plan, plan);
    }
}
