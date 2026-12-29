use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use hikari_api::flac_cut::FlacCut;
use hikari_fonts::FontServicePort;
use hikari_fonts::subset::{
    FaceRenames, covers_as_much, face_count, face_renames, fonts_named, may_be_subset,
    renamed_script,
};
use hikari_matroska::ffmpeg::{TempDir, find_ffmpeg};
use hikari_matroska::mux::picks::free_name;
use hikari_matroska::mux::runner::{GuiMessage, MuxRunOutcome, run_mkvmerge};
use hikari_matroska::mux::split::{FlacSplitMode, plan_flac_split_mode};
use hikari_matroska::mux::{
    MayReplace, MkvToolNixTools, MuxAttachmentPlan, MuxError, MuxPlan, font_mime_type,
    is_same_file, read_source,
};

use super::fonts::{Font, FontProof, Text};
use super::{not_writable, unreadable};

pub(super) struct WithFonts {
    pub plan: MuxPlan,
    pub proof: Option<FontProof>,
    pub whole: Vec<String>,
}

struct Whole<'a> {
    attachment: &'a MuxAttachmentPlan,
    bytes: Vec<u8>,
    faces: Vec<(u32, FaceRenames)>,
    names: BTreeSet<String>,
}

impl Whole<'_> {
    fn read<'a>(
        attachment: &'a MuxAttachmentPlan,
        named: &BTreeSet<String>,
    ) -> Result<Whole<'a>, MuxError> {
        let bytes = fs::read(&attachment.path).map_err(unreadable(&attachment.path))?;
        let faces = 0..face_count(&bytes);
        let mut faces: Vec<(u32, FaceRenames)> = faces
            .filter_map(|index| Some((index, face_renames(&bytes, index, "")?)))
            .collect();
        let names = names_of(&faces);
        let is_named = |renames: &FaceRenames| renames.renames.keys().any(|n| named.contains(n));
        faces.retain(|(_, renames)| is_named(renames));
        Ok(Whole {
            attachment,
            bytes,
            faces,
            names,
        })
    }

    fn fits(&self) -> bool {
        let mut faces = self.faces.iter();
        !self.faces.is_empty() && faces.all(|(index, _)| may_be_subset(&self.bytes, *index))
    }

    fn subset(
        &self,
        service: &dyn FontServicePort,
        text: &str,
        salt: &str,
        renames: &mut BTreeMap<String, String>,
    ) -> Option<Vec<Font>> {
        let mut fonts = Vec::with_capacity(self.faces.len());
        for (index, _) in &self.faces {
            let new = face_renames(&self.bytes, *index, salt)?;
            let subset = service.subset_face(&self.bytes, *index, text, &new.names)?;
            if !covers_as_much(&self.bytes, *index, &subset, text) {
                return None;
            }
            for (old, new) in new.renames {
                renames.entry(old).or_insert(new);
            }
            let ending = if subset.starts_with(b"OTTO") {
                "otf"
            } else {
                "ttf"
            };
            let (stem, _) = self.attachment.name.rsplit_once('.').unwrap_or_default();
            let stem = if stem.is_empty() {
                &self.attachment.name
            } else {
                stem
            };
            let name = match self.faces.len() {
                1 => format!("{stem}.{ending}"),
                _ => format!("{stem} ({index}).{ending}"),
            };
            fonts.push(Font::new(name, subset.into()));
        }
        Some(fonts)
    }
}

fn names_of(faces: &[(u32, FaceRenames)]) -> BTreeSet<String> {
    let names = faces.iter().flat_map(|(_, face)| face.renames.keys());
    names.cloned().collect()
}

fn whole_together<'a>(
    whole: &mut Vec<Whole<'a>>,
    subset: &mut Vec<Whole<'a>>,
    kept: &BTreeSet<String>,
) {
    loop {
        let names = whole.iter().flat_map(|font| &font.names);
        let names: BTreeSet<String> = names.chain(kept).cloned().collect();
        let (stays, goes): (Vec<_>, Vec<_>) = subset
            .drain(..)
            .partition(|font: &Whole<'a>| font.names.is_disjoint(&names));
        *subset = stays;
        if goes.is_empty() {
            return;
        }
        whole.extend(goes);
    }
}

impl FontProof {
    pub(super) fn with_subsets(
        self,
        plan: MuxPlan,
        cancel: &AtomicBool,
    ) -> Result<WithFonts, MuxError> {
        let kept: Vec<&Text> = self.inputs.kept(&self.plan).collect();
        let script_of = |text: &Text| std::str::from_utf8(&text.script).ok().map(str::to_owned);
        let is_own = |text: &Text| {
            let mut tracks = plan.tracks.iter().filter(|track| text.is_of(track));
            let is_script = text.file.extension().is_some_and(|ending| ending == "ass");
            is_script && tracks.all(|track| !track.from_source) && script_of(text).is_some()
        };
        let (own, others): (Vec<&Text>, Vec<&Text>) =
            kept.into_iter().partition(|text| is_own(text));
        let own: Vec<(&Text, String)> = own
            .into_iter()
            .filter_map(|text| Some((text, script_of(text)?)))
            .collect();
        let text: String = own.iter().map(|(_, script)| script.as_str()).collect();
        let named = fonts_named(&text);

        let mut keep_names: BTreeSet<String> = others
            .iter()
            .flat_map(|text| fonts_named(&String::from_utf8_lossy(&text.script)))
            .collect();
        for (index, font) in &self.inputs.in_video {
            let attachment = plan.source_attachments.get(*index);
            if attachment.is_some_and(|attachment| attachment.keep) {
                let faces = 0..face_count(&font.bytes);
                let faces = faces.filter_map(|index| face_renames(&font.bytes, index, ""));
                keep_names.extend(faces.flat_map(|face| face.renames.into_keys()));
            }
        }
        let fonts = plan
            .attachments
            .iter()
            .filter(|font| font.is_font && font.keep);
        let fonts: Vec<Whole<'_>> = fonts
            .map(|font| Whole::read(font, &named))
            .collect::<Result<_, _>>()?;
        let (mut subset, mut whole): (Vec<_>, Vec<_>) = fonts.into_iter().partition(Whole::fits);

        let salt = hikari_fonts::sha256_hex(text.as_bytes());
        let mut renames = BTreeMap::new();
        let mut made: Vec<(PathBuf, Vec<Font>)> = Vec::new();
        loop {
            whole_together(&mut whole, &mut subset, &keep_names);
            renames.clear();
            made.clear();
            let failed = subset.iter().position(|font| {
                let fonts = font.subset(self.service.as_ref(), &text, &salt, &mut renames);
                let is_made = fonts.is_some();
                made.extend(fonts.map(|fonts| (font.attachment.path.clone(), fonts)));
                !is_made
            });
            match failed {
                Some(failed) => whole.push(subset.remove(failed)),
                None => break,
            }
        }

        let whole_names = |fonts: &[Whole<'_>]| -> Vec<String> {
            fonts
                .iter()
                .map(|font| font.attachment.name.clone())
                .collect()
        };
        let whole_ones = whole_names(&whole);
        let all: Vec<String> = whole_names(&subset)
            .into_iter()
            .chain(whole_ones.clone())
            .collect();
        let scripts: Vec<(PathBuf, u64, String)> = own
            .iter()
            .map(|(text, script)| {
                let rename = |name: &str| renames.get(&name.to_ascii_lowercase()).cloned();
                (text.file.clone(), text.id, renamed_script(script, rename))
            })
            .collect();
        drop((own, whole, subset));
        let whole_mux = |proof: Self, plan: MuxPlan, whole: Vec<String>| WithFonts {
            plan,
            proof: Some(proof),
            whole,
        };
        if made.is_empty() {
            return Ok(whole_mux(self, plan, whole_ones));
        }

        let folder = self.inputs.folder.join("subset");
        fs::create_dir_all(&folder).map_err(not_writable(&folder))?;
        let subset_plan = with_files(plan.clone(), &made, &scripts, &folder)?;
        let mut fonts: Vec<Font> = Vec::new();
        for attached in subset_plan.attachments.iter().filter(|font| font.is_font) {
            let bytes = fs::read(&attached.path).map_err(unreadable(&attached.path))?;
            fonts.push(Font::new(attached.name.clone(), bytes.into()));
        }
        for (index, font) in &self.inputs.in_video {
            let attachment = plan.source_attachments.get(*index);
            if attachment.is_some_and(|attachment| attachment.keep) {
                fonts.push(Font::new(font.name.clone(), font.bytes.clone()));
            }
        }
        let renamed = scripts
            .into_iter()
            .map(|(file, id, script)| (file, id, script.into_bytes()))
            .collect();
        let proof = Self { renamed, ..self };
        if proof.differences(&fonts, cancel)?.is_empty() {
            return Ok(whole_mux(proof, subset_plan, whole_ones));
        }
        let proof = Self {
            renamed: Vec::new(),
            ..proof
        };
        Ok(whole_mux(proof, plan, all))
    }
}

fn with_files(
    mut plan: MuxPlan,
    made: &[(PathBuf, Vec<Font>)],
    scripts: &[(PathBuf, u64, String)],
    folder: &Path,
) -> Result<MuxPlan, MuxError> {
    let subsets_of = |attachment: &MuxAttachmentPlan| {
        let mut subsets = made.iter().filter(|_| attachment.is_font);
        subsets.find(|(whole, _)| *whole == attachment.path)
    };
    let others = plan.attachments.iter();
    let others = others.filter(|other| subsets_of(other).is_none());
    let in_sources = plan.source_attachments.iter().filter(|own| own.keep);
    let names = others.map(|other| &other.name);
    let names = names.chain(in_sources.map(|own| &own.name));
    let mut taken: BTreeSet<String> = names.map(|name| name.to_lowercase()).collect();
    let mut attachments = Vec::with_capacity(plan.attachments.len());
    for attachment in std::mem::take(&mut plan.attachments) {
        let Some((_, subsets)) = subsets_of(&attachment) else {
            attachments.push(attachment);
            continue;
        };
        for font in subsets {
            let path = folder.join(&font.sha256);
            fs::write(&path, &font.bytes).map_err(not_writable(&path))?;
            let name = free_name(&font.name, &taken);
            taken.insert(name.to_lowercase());
            attachments.push(MuxAttachmentPlan {
                path,
                name,
                mime_type: font_mime_type(&font.name, plan.legacy_font_types).to_owned(),
                ..attachment.clone()
            });
        }
    }
    plan.attachments = attachments;
    for (number, (file, id, script)) in scripts.iter().enumerate() {
        let path = folder.join(format!("track-{number}.ass"));
        fs::write(&path, script).map_err(not_writable(&path))?;
        let tracks = plan.tracks.iter_mut();
        for track in tracks.filter(|t| t.source_file == *file && t.source_track_id == *id) {
            track.source_file.clone_from(&path);
        }
    }
    Ok(plan)
}

pub(super) fn with_fonts(
    plan: MuxPlan,
    proof: Option<FontProof>,
    cancel: &AtomicBool,
) -> Result<WithFonts, MuxError> {
    if !plan.subset_fonts {
        return Ok(WithFonts {
            plan,
            proof,
            whole: Vec::new(),
        });
    }
    if let Some(proof) = proof {
        return proof.with_subsets(plan, cancel);
    }
    let whole = plan
        .attachments
        .iter()
        .filter(|font| font.is_font && font.keep);
    Ok(WithFonts {
        whole: whole.map(|font| font.name.clone()).collect(),
        plan,
        proof: None,
    })
}

fn stage_flac_cut(
    tools: &MkvToolNixTools,
    plan: &mut MuxPlan,
    start_ms: i64,
    end_ms: i64,
    cancel: &AtomicBool,
    report: &mut impl FnMut(&GuiMessage),
) -> Result<(TempDir, Vec<String>), MuxError> {
    let video_path = plan.video_file().ok_or(MuxError::NoVideo)?;
    if is_same_file(video_path, &plan.output_path) {
        return Err(MuxError::OutputReplacesInput);
    }
    let source = read_source(tools, video_path, Some(cancel))?;
    let ffmpeg = find_ffmpeg(None, None).map_err(|why| MuxError::ToolNotStarted {
        tool: "ffmpeg".to_owned(),
        reason: format!(
            "Cutting a Matroska file with FLAC audio requires ffmpeg (mkvmerge --split does not support FLAC): {why}"
        ),
    })?;
    let stage =
        TempDir::create("hikarisub-flac-cut").map_err(not_writable(&std::env::temp_dir()))?;
    let cut = FlacCut {
        tools,
        ffmpeg: &ffmpeg,
        source: &source,
        start_ms,
        end_ms,
        start_name: "start",
        cancel: Some(cancel),
    };
    let warnings = cut.stage(plan, &stage.path, |pct| report(&GuiMessage::Progress(pct)))?;
    Ok((stage, warnings))
}

pub(super) fn run(
    tools: &MkvToolNixTools,
    plan: MuxPlan,
    proof: Option<FontProof>,
    may_replace: &MayReplace,
    cancel: &AtomicBool,
    mut report: impl FnMut(&GuiMessage),
) -> Result<MuxRunOutcome, MuxError> {
    let WithFonts {
        mut plan,
        proof,
        whole,
    } = with_fonts(plan, proof, cancel)?;
    let mut flac_warnings = Vec::new();
    let mut _flac_stage = None;
    let mut used_ffmpeg_cut = false;
    match plan_flac_split_mode(&plan) {
        Some(FlacSplitMode::FfmpegSinglePart { start_ms, end_ms }) => {
            let (stage, warnings) =
                stage_flac_cut(tools, &mut plan, start_ms, end_ms, cancel, &mut report)?;
            _flac_stage = Some(stage);
            flac_warnings = warnings;
            used_ffmpeg_cut = true;
        }
        Some(FlacSplitMode::Unsupported { split }) => {
            return Err(MuxError::ToolFailed {
                tool: "mkvmerge".to_owned(),
                said: format!(
                    "mkvmerge --split \"{split}\" does not support FLAC audio tracks; use a single-part split like \"parts:00:00:00-00:01:30\" to cut via ffmpeg stream copy."
                ),
            });
        }
        None => {}
    }
    let prove = |muxed: &Path| match &proof {
        Some(proof) => proof.check(tools, muxed, cancel),
        None => Ok(Vec::new()),
    };
    let mut outcome = run_mkvmerge(
        tools,
        &plan,
        may_replace,
        Some(cancel),
        |msg| {
            if used_ffmpeg_cut && let GuiMessage::Progress(pct) = msg {
                let mapped = GuiMessage::Progress(50u8.saturating_add(pct / 2).min(100));
                report(&mapped);
            } else {
                report(msg);
            }
        },
        prove,
    )?;
    outcome.whole_fonts = whole;
    outcome.warnings.extend(flac_warnings);
    Ok(outcome)
}
