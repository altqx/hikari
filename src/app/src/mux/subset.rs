use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use hikari_ass::{SaveOptions, encode_ass, load_ass};
use hikari_document::SubtitleDocument;
use hikari_fonts::FontServicePort;
use hikari_fonts::subset::{
    FaceRenames, covers_as_much, face_count, face_renames, fonts_named, may_be_subset,
    renamed_script,
};
use hikari_matroska::ffmpeg::{
    CutSegmentParams, FfmpegError, FfmpegTools, cut_segment_ffmpeg, find_ffmpeg,
    format_ms_timestamp, probe_media,
};
use hikari_matroska::mux::chapters::{parse_chapters_xml, write_chapters_xml};
use hikari_matroska::mux::picks::free_name;
use hikari_matroska::mux::queue::MuxJobState;
use hikari_matroska::mux::runner::{GuiMessage, MuxRunOutcome, run_mkvmerge};
use hikari_matroska::mux::split::{
    FlacSplitMode, build_ffmpeg_stream_maps, is_unsplittable_split_codec, plan_flac_split_mode,
};
use hikari_matroska::mux::{
    ChapterSourceChoice, MatroskaPart, MayReplace, MkvToolNixTools, MuxAttachmentPlan, MuxError,
    MuxPlan, MuxTrackPlan, SourceAttachmentPlan, SourceTrack, TrackType, deterministic_seed,
    extract_to_files, font_mime_type, is_same_file, read_chapters, read_source,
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

struct FlacCutStage {
    path: PathBuf,
}

impl FlacCutStage {
    fn create() -> Result<Self, MuxError> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        for _ in 0..1000 {
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let path =
                std::env::temp_dir().join(format!("hikarisub-flac-cut-{}-{n}", std::process::id()));
            let mut builder = fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            match builder.create(&path) {
                Ok(()) => return Ok(Self { path }),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(not_writable(&path)(e)),
            }
        }
        Err(MuxError::NotWritable {
            file: std::env::temp_dir(),
            reason: "could not allocate FLAC cut staging directory".to_owned(),
        })
    }
}

impl Drop for FlacCutStage {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn safe_stage_extension(name: &str, fallback: &str) -> String {
    Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .filter(|e| !e.is_empty() && e.chars().all(|c| c.is_ascii_alphanumeric()))
        .unwrap_or(fallback)
        .to_owned()
}

fn trim_ass_for_cut(ass_bytes: &[u8], end_ms: i64) -> Vec<u8> {
    let loaded = load_ass(ass_bytes);
    let mut doc = SubtitleDocument::new(loaded.document);
    doc.remove_lines_if(|line| line.start.value.microseconds() / 1000 >= end_ms);
    encode_ass(doc.parts(), SaveOptions::default())
}

fn shift_delay(delay_ms: Option<i64>, offset_ms: i64) -> Option<i64> {
    if offset_ms == 0 {
        delay_ms
    } else {
        Some(delay_ms.unwrap_or(0).saturating_sub(offset_ms))
    }
}

fn not_cut(err: FfmpegError) -> MuxError {
    match err {
        FfmpegError::Cancelled => MuxError::Cancelled,
        other => MuxError::ToolFailed {
            tool: "ffmpeg".to_owned(),
            said: other.to_string(),
        },
    }
}

fn cut_added_track(
    tools: &MkvToolNixTools,
    ff: &FfmpegTools,
    plan: &MuxPlan,
    track: MuxTrackPlan,
    staged: &Path,
    end_ms: i64,
    cancel: &AtomicBool,
) -> Result<(MuxTrackPlan, Vec<String>), MuxError> {
    let needs_ffmpeg = is_unsplittable_split_codec(&track.codec);
    let end = format_ms_timestamp(end_ms).map_err(not_cut)?;
    let left_out = plan
        .source_attachments
        .iter()
        .filter(|attachment| attachment.source_file == track.source_file)
        .map(|attachment| SourceAttachmentPlan {
            keep: false,
            ..attachment.clone()
        });
    let name = staged.file_name().unwrap_or_default().to_string_lossy();
    let seed = plan.deterministic_seed;
    let seed = seed.map(|seed| deterministic_seed(&seed.to_string(), &name));
    let alone = MuxPlan {
        output_path: staged.to_path_buf(),
        deterministic_seed: seed,
        source_attachments: left_out.collect(),
        tracks: vec![MuxTrackPlan {
            tags_file: None,
            ..track.clone()
        }],
        chapters_choice: ChapterSourceChoice::None,
        split: (!needs_ffmpeg).then(|| format!("parts:00:00:00.000-{end}")),
        ..MuxPlan::default()
    };
    let outcome = run_mkvmerge(
        tools,
        &alone,
        &MayReplace::default(),
        Some(cancel),
        |_| {},
        |_| Ok(Vec::new()),
    )?;
    let failed = |said: &[String]| MuxError::ToolFailed {
        tool: "mkvmerge".to_owned(),
        said: said.join("\n"),
    };
    if outcome.state() == MuxJobState::Failed {
        return Err(failed(match outcome.errors.is_empty() {
            true => &outcome.log_lines,
            false => &outcome.errors,
        }));
    }
    let mut cut_path = staged.to_path_buf();
    if needs_ffmpeg {
        cut_path = staged.with_extension("cut.mkv");
        cut_segment_ffmpeg(
            ff,
            &CutSegmentParams {
                input: staged.to_path_buf(),
                output: cut_path.clone(),
                start_ms: 0,
                end_ms,
                stream_maps: vec!["0:a:0".to_owned()],
            },
            Some(cancel),
            |_| {},
        )
        .map_err(not_cut)?;
    }
    let cut_source = read_source(tools, &cut_path, Some(cancel))?;
    let cut_track = cut_source
        .tracks
        .first()
        .ok_or_else(|| failed(&outcome.log_lines))?;
    let track = MuxTrackPlan {
        source_file: cut_path,
        source_track_id: cut_track.id,
        codec: cut_track.codec.clone(),
        source_bytes: cut_track.bytes,
        delay_ms: None,
        stretch_by: None,
        default_duration: None,
        timestamps_file: None,
        charset: None,
        additional_options: Vec::new(),
        ..track
    };
    Ok((track, outcome.warnings))
}

fn stage_flac_cut(
    tools: &MkvToolNixTools,
    plan: &mut MuxPlan,
    start_ms: i64,
    end_ms: i64,
    cancel: &AtomicBool,
    report: &mut impl FnMut(&GuiMessage),
) -> Result<(FlacCutStage, Vec<String>), MuxError> {
    let video_path = plan.video_file().ok_or(MuxError::NoVideo)?.to_path_buf();
    if is_same_file(&video_path, &plan.output_path) {
        return Err(MuxError::OutputReplacesInput);
    }
    let source = read_source(tools, &video_path, Some(cancel))?;
    let ff = find_ffmpeg(None, None).map_err(|why| MuxError::ToolNotStarted {
        tool: "ffmpeg".to_owned(),
        reason: format!(
            "Cutting a Matroska file with FLAC audio requires ffmpeg (mkvmerge --split does not support FLAC): {why}"
        ),
    })?;
    let stream_maps = build_ffmpeg_stream_maps(&source, plan)?;
    let stage = FlacCutStage::create()?;
    let cut_path = stage.path.join("cut_source.mkv");
    cut_segment_ffmpeg(
        &ff,
        &CutSegmentParams {
            input: video_path.clone(),
            output: cut_path.clone(),
            start_ms,
            end_ms,
            stream_maps,
        },
        Some(cancel),
        |pct| report(&GuiMessage::Progress(pct / 2)),
    )
    .map_err(not_cut)?;

    let cut_source = read_source(tools, &cut_path, Some(cancel))?;
    let kept_source_ids: BTreeSet<u64> = plan
        .tracks
        .iter()
        .filter(|t| t.from_source && t.keep)
        .map(|t| t.source_track_id)
        .collect();
    let mapped_source_tracks: Vec<&SourceTrack> = source
        .tracks
        .iter()
        .filter(|t| kept_source_ids.contains(&t.id))
        .collect();
    if !cut_source.has_video() || cut_source.tracks.len() != mapped_source_tracks.len() {
        return Err(MuxError::ToolFailed {
            tool: "ffmpeg".to_owned(),
            said: format!(
                "cut segment produced {} track(s), expected {}",
                cut_source.tracks.len(),
                mapped_source_tracks.len()
            ),
        });
    }
    let mut cut_by_source_id: BTreeMap<u64, &SourceTrack> = BTreeMap::new();
    for (orig_track, cut_track) in mapped_source_tracks.into_iter().zip(&cut_source.tracks) {
        if cut_track.track_type != orig_track.track_type {
            return Err(MuxError::ToolFailed {
                tool: "ffmpeg".to_owned(),
                said: format!(
                    "cut segment track {} had type {:?}, expected {:?}",
                    cut_track.id, cut_track.track_type, orig_track.track_type
                ),
            });
        }
        cut_by_source_id.insert(orig_track.id, cut_track);
    }

    let min_ts_ns = cut_source
        .tracks
        .iter()
        .filter_map(|t| t.minimum_timestamp_ns)
        .min();
    let offset_ms = match min_ts_ns {
        Some(ns) => ((ns + 500_000) / 1_000_000) as i64,
        None => probe_media(&ff, &cut_path, Some(cancel))
            .ok()
            .and_then(|p| p.start_time_ms)
            .unwrap_or(0)
            .max(0),
    };
    let video_start_ms = cut_source
        .tracks
        .iter()
        .find(|t| t.track_type == TrackType::Video)
        .and_then(|t| t.minimum_timestamp_ns)
        .map(|ns| ((ns + 500_000) / 1_000_000) as i64)
        .unwrap_or(offset_ms);

    let track_files: Vec<PathBuf> = plan
        .track_files()
        .into_iter()
        .map(Path::to_path_buf)
        .collect();
    let mut warnings = Vec::new();
    let mut rewritten_tracks = Vec::with_capacity(plan.tracks.len());
    for (idx, mut track) in std::mem::take(&mut plan.tracks).into_iter().enumerate() {
        if track.from_source {
            if track.keep {
                let cut_track = cut_by_source_id
                    .get(&track.source_track_id)
                    .ok_or_else(|| MuxError::ToolFailed {
                        tool: "ffmpeg".to_owned(),
                        said: format!(
                            "missing cut track for source track {}",
                            track.source_track_id
                        ),
                    })?;
                track.source_file = cut_path.clone();
                track.source_track_id = cut_track.id;
                track.codec = cut_track.codec.clone();
                track.source_bytes = cut_track.bytes;
                track.delay_ms = shift_delay(track.delay_ms, offset_ms);
                rewritten_tracks.push(track);
            }
            continue;
        }
        if track.keep {
            if track.track_type == TrackType::Subtitles
                && track.codec == "SubStationAlpha"
                && track
                    .source_file
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("ass"))
            {
                let bytes = fs::read(&track.source_file).map_err(unreadable(&track.source_file))?;
                let trim_end_ms = end_ms.saturating_sub(track.delay_ms.unwrap_or(0));
                let trimmed = trim_ass_for_cut(&bytes, trim_end_ms);
                let staged_ass = stage.path.join(format!("sub_{idx}.ass"));
                fs::write(&staged_ass, trimmed).map_err(not_writable(&staged_ass))?;
                track.source_file = staged_ass;
            } else {
                let staged = stage.path.join(format!("added_{idx}.mkv"));
                let (cut, said) =
                    cut_added_track(tools, &ff, plan, track, &staged, end_ms, cancel)?;
                track = cut;
                warnings.extend(said);
            }
            track.delay_ms = shift_delay(track.delay_ms, offset_ms);
        }
        rewritten_tracks.push(track);
    }
    plan.tracks = rewritten_tracks;

    let mut extracted_plans = Vec::new();
    for file in &track_files {
        let kept: Vec<_> = plan
            .source_attachments
            .iter()
            .filter(|a| a.keep && a.source_file == *file)
            .collect();
        if kept.is_empty() {
            continue;
        }
        let in_file = if *file == video_path {
            source.attachments.clone()
        } else {
            read_source(tools, file, Some(cancel))?.attachments
        };
        let mut extract_pairs = Vec::with_capacity(kept.len());
        for att in kept {
            let ext = safe_stage_extension(&att.name, "bin");
            let number = extracted_plans.len();
            let dest = stage.path.join(format!("src_att_{number}.{ext}"));
            let meta = in_file.iter().find(|s| s.id == att.id);
            extract_pairs.push((att.id, dest.clone()));
            extracted_plans.push(MuxAttachmentPlan {
                path: dest,
                name: att.name.clone(),
                mime_type: meta
                    .map(|m| m.content_type.clone())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| {
                        font_mime_type(&att.name, plan.legacy_font_types).to_owned()
                    }),
                description: meta.and_then(|m| m.description.clone()),
                keep: true,
                is_font: false,
            });
        }
        extract_to_files(
            tools,
            file,
            MatroskaPart::Attachments,
            &extract_pairs,
            Some(cancel),
        )?;
    }
    plan.attachments.extend(extracted_plans);
    plan.source_attachments.clear();

    let offset_ns = u64::try_from(offset_ms.max(0))
        .unwrap_or(0)
        .saturating_mul(1_000_000);
    let end_ns = u64::try_from(end_ms.max(0))
        .unwrap_or(0)
        .saturating_mul(1_000_000);
    match plan.chapters_choice {
        ChapterSourceChoice::Video => {
            if source.chapter_count > 0 && source.container_type == "Matroska" {
                let raw = read_chapters(tools, &video_path, Some(cancel))?;
                let trimmed = raw.trim_to_range(offset_ns, end_ns);
                if !trimmed.is_empty() {
                    let xml = write_chapters_xml(&trimmed, tools.version)?;
                    let chapters_path = stage.path.join("chapters.xml");
                    fs::write(&chapters_path, xml.as_bytes())
                        .map_err(not_writable(&chapters_path))?;
                    plan.chapters_choice = ChapterSourceChoice::Hss;
                    plan.chapters_file = Some(chapters_path);
                } else {
                    plan.chapters_choice = ChapterSourceChoice::None;
                    plan.chapters_file = None;
                }
            } else {
                plan.chapters_choice = ChapterSourceChoice::None;
                plan.chapters_file = None;
            }
        }
        ChapterSourceChoice::Hss => {
            if let Some(ch_path) = plan.chapters_file.clone() {
                let bytes = fs::read(&ch_path).map_err(unreadable(&ch_path))?;
                let raw = parse_chapters_xml(&bytes)?;
                let trimmed = raw.trim_to_range(offset_ns, end_ns);
                if !trimmed.is_empty() {
                    let xml = write_chapters_xml(&trimmed, tools.version)?;
                    let chapters_path = stage.path.join("chapters.xml");
                    fs::write(&chapters_path, xml.as_bytes())
                        .map_err(not_writable(&chapters_path))?;
                    plan.chapters_file = Some(chapters_path);
                } else {
                    plan.chapters_choice = ChapterSourceChoice::None;
                    plan.chapters_file = None;
                }
            }
        }
        ChapterSourceChoice::None => {}
    }

    plan.clear_split();

    let warning = if video_start_ms < start_ms {
        let early_ms = start_ms - video_start_ms;
        let actual_ts = format_ms_timestamp(video_start_ms).unwrap_or_default();
        format!(
            "FLAC audio track detected: cut via ffmpeg stream copy instead of mkvmerge --split; video snapped to preceding keyframe at {actual_ts} ({early_ms} ms before requested start)."
        )
    } else {
        "FLAC audio track detected: cut via ffmpeg stream copy instead of mkvmerge --split."
            .to_owned()
    };
    warnings.push(warning);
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
