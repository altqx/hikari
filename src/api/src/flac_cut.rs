use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use hikari_ass::{SaveOptions, encode_ass, load_ass};
use hikari_document::SubtitleDocument;
use hikari_matroska::ffmpeg::{
    CutSegmentParams, FfmpegError, FfmpegTools, cut_segment_ffmpeg, format_ms_timestamp,
    probe_media,
};
use hikari_matroska::mux::chapters::{ChapterSet, parse_chapters_xml, write_chapters_xml};
use hikari_matroska::mux::queue::MuxJobState;
use hikari_matroska::mux::runner::run_mkvmerge;
use hikari_matroska::mux::split::{build_ffmpeg_stream_maps, is_unsplittable_split_codec};
use hikari_matroska::mux::{
    ChapterSourceChoice, MatroskaPart, MayReplace, MkvToolNixTools, MuxAttachmentPlan, MuxError,
    MuxPlan, MuxSource, MuxTrackPlan, SourceAttachmentPlan, SourceTrack, TrackType,
    deterministic_seed, extract_to_files, font_mime_type, not_writable, read_chapters, read_source,
    unreadable,
};

pub enum FlacCutError {
    Mux(MuxError),
    Ffmpeg(FfmpegError),
}

impl From<MuxError> for FlacCutError {
    fn from(error: MuxError) -> Self {
        Self::Mux(error)
    }
}

impl From<FfmpegError> for FlacCutError {
    fn from(error: FfmpegError) -> Self {
        Self::Ffmpeg(error)
    }
}

impl From<FlacCutError> for MuxError {
    fn from(error: FlacCutError) -> Self {
        match error {
            FlacCutError::Mux(error) => error,
            FlacCutError::Ffmpeg(FfmpegError::Cancelled) => Self::Cancelled,
            FlacCutError::Ffmpeg(error) => ffmpeg_failed(error.to_string()),
        }
    }
}

pub struct FlacCut<'a> {
    pub tools: &'a MkvToolNixTools,
    pub ffmpeg: &'a FfmpegTools,
    pub source: &'a MuxSource,
    pub start_ms: i64,
    pub end_ms: i64,
    pub start_name: &'static str,
    pub cancel: Option<&'a AtomicBool>,
}

impl FlacCut<'_> {
    pub fn stage(
        &self,
        plan: &mut MuxPlan,
        stage: &Path,
        mut on_progress: impl FnMut(u8),
    ) -> Result<Vec<String>, FlacCutError> {
        let &Self {
            tools,
            ffmpeg,
            source,
            start_ms,
            end_ms,
            start_name,
            cancel,
        } = self;
        let video_path = plan.video_file().ok_or(MuxError::NoVideo)?.to_path_buf();
        let stream_maps = build_ffmpeg_stream_maps(source, plan)?;
        let cut_path = stage.join("cut_source.mkv");
        cut_segment_ffmpeg(
            ffmpeg,
            &CutSegmentParams {
                input: video_path.clone(),
                output: cut_path.clone(),
                start_ms,
                end_ms,
                stream_maps,
            },
            cancel,
            |pct| on_progress(pct / 2),
        )?;

        let cut_source = read_source(tools, &cut_path, cancel)?;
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
            return Err(ffmpeg_failed(format!(
                "cut segment produced {} track(s), expected {}",
                cut_source.tracks.len(),
                mapped_source_tracks.len()
            ))
            .into());
        }
        let mut cut_by_source_id: BTreeMap<u64, &SourceTrack> = BTreeMap::new();
        for (orig_track, cut_track) in mapped_source_tracks.into_iter().zip(&cut_source.tracks) {
            if cut_track.track_type != orig_track.track_type {
                return Err(ffmpeg_failed(format!(
                    "cut segment track {} had type {:?}, expected {:?}",
                    cut_track.id, cut_track.track_type, orig_track.track_type
                ))
                .into());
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
            None => probe_media(ffmpeg, &cut_path, cancel)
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
                    let cut_track =
                        cut_by_source_id
                            .get(&track.source_track_id)
                            .ok_or_else(|| {
                                ffmpeg_failed(format!(
                                    "missing cut track for source track {}",
                                    track.source_track_id
                                ))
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
                    let bytes =
                        fs::read(&track.source_file).map_err(unreadable(&track.source_file))?;
                    let trim_end_ms = end_ms.saturating_sub(track.delay_ms.unwrap_or(0));
                    let trimmed = trim_ass_for_cut(&bytes, trim_end_ms);
                    let staged_ass = stage.join(format!("sub_{idx}.ass"));
                    fs::write(&staged_ass, trimmed).map_err(not_writable(&staged_ass))?;
                    track.source_file = staged_ass;
                } else {
                    let staged = stage.join(format!("added_{idx}.mkv"));
                    let (cut, said) = self.cut_added_track(plan, track, &staged)?;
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
                read_source(tools, file, cancel)?.attachments
            };
            let mut extract_pairs = Vec::with_capacity(kept.len());
            for att in kept {
                let ext = safe_stage_extension(&att.name, "bin");
                let number = extracted_plans.len();
                let dest = stage.join(format!("src_att_{number}.{ext}"));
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
                cancel,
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
        let chapters = match (plan.chapters_choice, &plan.chapters_file) {
            (ChapterSourceChoice::Video, _)
                if source.chapter_count > 0 && source.container_type == "Matroska" =>
            {
                Some(read_chapters(tools, &video_path, cancel)?)
            }
            (ChapterSourceChoice::Video, _) => Some(ChapterSet::default()),
            (ChapterSourceChoice::Hss, Some(file)) => {
                let bytes = fs::read(file).map_err(unreadable(file))?;
                Some(parse_chapters_xml(&bytes)?)
            }
            _ => None,
        };
        if let Some(chapters) = chapters {
            let trimmed = chapters.trim_to_range(offset_ns, end_ns);
            plan.chapters_choice = ChapterSourceChoice::None;
            plan.chapters_file = None;
            if !trimmed.is_empty() {
                let xml = write_chapters_xml(&trimmed, tools.version)?;
                let chapters_path = stage.join("chapters.xml");
                fs::write(&chapters_path, xml.as_bytes()).map_err(not_writable(&chapters_path))?;
                plan.chapters_choice = ChapterSourceChoice::Hss;
                plan.chapters_file = Some(chapters_path);
            }
        }

        plan.clear_split();

        let warning = if video_start_ms < start_ms {
            let early_ms = start_ms - video_start_ms;
            let actual_ts = format_ms_timestamp(video_start_ms).unwrap_or_default();
            format!(
                "FLAC audio track detected: cut via ffmpeg stream copy instead of mkvmerge --split; video snapped to preceding keyframe at {actual_ts} ({early_ms} ms before requested {start_name})."
            )
        } else {
            "FLAC audio track detected: cut via ffmpeg stream copy instead of mkvmerge --split."
                .to_owned()
        };
        warnings.push(warning);
        Ok(warnings)
    }

    fn cut_added_track(
        &self,
        plan: &MuxPlan,
        track: MuxTrackPlan,
        staged: &Path,
    ) -> Result<(MuxTrackPlan, Vec<String>), FlacCutError> {
        let needs_ffmpeg = is_unsplittable_split_codec(&track.codec);
        let end = format_ms_timestamp(self.end_ms)?;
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
            self.tools,
            &alone,
            &MayReplace::default(),
            self.cancel,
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
            })
            .into());
        }
        let mut cut_path = staged.to_path_buf();
        if needs_ffmpeg {
            cut_path = staged.with_extension("cut.mkv");
            cut_segment_ffmpeg(
                self.ffmpeg,
                &CutSegmentParams {
                    input: staged.to_path_buf(),
                    output: cut_path.clone(),
                    start_ms: 0,
                    end_ms: self.end_ms,
                    stream_maps: vec!["0:a:0".to_owned()],
                },
                self.cancel,
                |_| {},
            )?;
        }
        let cut_source = read_source(self.tools, &cut_path, self.cancel)?;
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
}

fn ffmpeg_failed(said: String) -> MuxError {
    MuxError::ToolFailed {
        tool: "ffmpeg".to_owned(),
        said,
    }
}

pub(crate) fn safe_stage_extension(name: &str, fallback: &str) -> String {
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
