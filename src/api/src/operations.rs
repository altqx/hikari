use hikari_document::{ContentId, DocumentId, DocumentSession, SubtitleDocument};
use serde_json::{Map, Value, json};

use crate::application_ops::{
    op_commands_list, op_commands_run, op_panels_focus, op_panels_list, op_panels_set_open,
    op_project_info, op_settings_get, op_settings_list, op_settings_open, op_settings_set,
};
use crate::automation_ops::{op_automation_macros, op_automation_run, op_automation_run_macro};
use crate::block_ops::{op_blocks_list, op_hss_inspect};
use crate::document_ops::{
    op_documents_get, op_documents_list, op_info_list, op_lines_find, op_lines_get, op_lines_list,
    op_selection_get, op_styles_list,
};
use crate::effects_ops::{
    op_effects_apply, op_effects_edit, op_effects_graph, op_effects_graphs, op_effects_preview,
    op_effects_save,
};
use crate::file_ops::{op_files_list, op_files_read, op_files_write};
use crate::font_ops::{
    op_fonts_attach, op_fonts_audit, op_fonts_check_coverage, op_fonts_collect, op_fonts_list,
    op_fonts_search,
};
use crate::generated_ops::{
    op_generated_bake, op_generated_remove, op_generated_reroll, op_generated_update_rules,
};
use crate::host::{ApiHost, DocumentHost};
use crate::hss_patch_ops::{op_hss_check, op_hss_convert, op_hss_patch};
use crate::karaoke_ops::{
    op_karaoke_align, op_karaoke_apply_template, op_karaoke_check, op_karaoke_furigana,
    op_karaoke_kanji, op_karaoke_onsets, op_karaoke_snap, op_karaoke_split, op_karaoke_syllables,
    op_karaoke_template_preview, op_karaoke_time,
};
use crate::mark_ops::{op_marks_clear, op_marks_list, op_marks_set};
use crate::media_mux_ops::{
    op_clips_list, op_clips_read, op_media_burn_clip, op_media_extract_audio, op_media_inspect,
    op_mux_cut, op_mux_plan, op_mux_run,
};
use crate::media_ops::{
    op_audio_info, op_audio_peaks, op_audio_silence_segments, op_media_active, op_video_colours,
    op_video_frame, op_video_frame_at_time, op_video_frames, op_video_info, op_video_ink_bounds,
    op_video_keyframes, op_video_set_keyframes, op_video_time_of_frame,
};
use crate::nodes::{op_nodes_catalogue, op_nodes_validate};
use crate::plugin_ops::{
    op_formats_list, op_plugins_install, op_plugins_list, op_plugins_manifest, op_plugins_review,
    op_plugins_run, op_plugins_scaffold, op_status_items_set,
};
use crate::presence_ops::op_presence_set_text;
use crate::problem_ops::{op_problems_clear, op_problems_fix, op_problems_list, op_problems_set};
use crate::program_ops::{op_programs_run, op_programs_send, op_programs_start, op_programs_stop};
use crate::qc_ops::{
    op_document_compare, op_grammar_check, op_japanese_tokenize, op_qc_audit, op_spelling_check,
};
use crate::registry::{API_VERSION, Api, ApiError, ApiResult, Caller, OpKind, err, errors, fail};
use crate::skill_ops::{op_skills_list, op_skills_read};
use crate::timing_ops::{
    op_align_run, op_timing_apply_lead, op_timing_fix_overlaps, op_timing_snap_to_keyframes,
};
use crate::translation_ops::{op_translation_project, op_translation_project_write};
use crate::typeset_ops::{
    op_typeset_apply, op_typeset_check, op_typeset_clip, op_typeset_drawing, op_typeset_hydra,
    op_typeset_perspective, op_typeset_shift,
};
use crate::vcs_ops::{op_git, op_vcs_refs, op_vcs_show};
use crate::visual_ops::{
    op_motion_apply_tracking, op_motion_inspect, op_node_trace_image, op_visual_measure_text_bbox,
    op_visual_sample_frame_color, op_visual_solve_perspective,
};
use crate::workspace_ops::{
    op_document_export, op_document_reload, op_document_resample, op_project_list_files,
    op_project_open_document, op_project_status,
};
use crate::write_ops::{op_document_apply, op_group_begin, op_group_end, op_selection_set};

#[inline]
pub(crate) fn dispatch_operation(
    api: &mut Api,
    host: &mut ApiHost<'_>,
    caller: &Caller,
    kind: OpKind,
    op: &str,
    params: &Value,
) -> ApiResult {
    match kind {
        OpKind::ApiVersion => {
            let mut m = Map::new();
            m.insert("version".to_owned(), Value::from(API_VERSION));
            Ok(Value::Object(m))
        }
        OpKind::DocumentsList => op_documents_list(host, caller),
        OpKind::DocumentsGet => op_documents_get(host, caller, params),
        OpKind::LinesList => op_lines_list(host, caller, params),
        OpKind::LinesGet => op_lines_get(host, caller, params),
        OpKind::LinesFind => op_lines_find(host, caller, params),
        OpKind::BlocksList => op_blocks_list(api, host, caller, params),
        OpKind::HssInspect => op_hss_inspect(api, host, caller, params),
        OpKind::HssCheck => op_hss_check(api, host, caller, params),
        OpKind::HssPatch => op_hss_patch(api, host, caller, params),
        OpKind::HssConvert => op_hss_convert(api, host, caller, params),
        OpKind::GeneratedBake => op_generated_bake(api, host, caller, params),
        OpKind::GeneratedRemove => op_generated_remove(api, host, caller, params),
        OpKind::GeneratedReroll => op_generated_reroll(api, host, caller, params),
        OpKind::GeneratedUpdateRules => op_generated_update_rules(api, host, caller, params),
        OpKind::StylesList => op_styles_list(host, caller, params),
        OpKind::InfoList => op_info_list(host, caller, params),
        OpKind::SelectionGet => op_selection_get(host, caller, params),
        OpKind::SelectionSet => op_selection_set(api, host, caller, params),
        OpKind::DocumentApply => op_document_apply(api, host, caller, params),
        OpKind::GroupBegin => op_group_begin(api, host, caller, params),
        OpKind::GroupEnd => op_group_end(api, host, caller),
        OpKind::FilesList => op_files_list(api, host, caller, params),
        OpKind::FilesRead => op_files_read(api, host, caller, params),
        OpKind::FilesWrite => op_files_write(api, host, caller, params),
        OpKind::SkillsList => op_skills_list(host, caller),
        OpKind::SkillsRead => op_skills_read(host, caller, params),
        OpKind::ProblemsList => op_problems_list(host, caller, params),
        OpKind::ProblemsSet => op_problems_set(host, caller, params),
        OpKind::ProblemsClear => op_problems_clear(host, caller, params),
        OpKind::ProblemsFix => op_problems_fix(api, host, caller, params),
        OpKind::MarksSet => op_marks_set(host, caller, params),
        OpKind::MarksClear => op_marks_clear(host, caller, params),
        OpKind::MarksList => op_marks_list(host, caller, params),
        OpKind::PresenceSetText => op_presence_set_text(host, caller, params),
        OpKind::VcsRefs => op_vcs_refs(host, caller, params),
        OpKind::VcsShow => op_vcs_show(host, caller, params),
        OpKind::Git => op_git(host, caller, op, params),
        OpKind::PluginsList => op_plugins_list(host),
        OpKind::PluginsManifest => op_plugins_manifest(host, params),
        OpKind::PluginsScaffold => op_plugins_scaffold(),
        OpKind::PluginsReview => op_plugins_review(api, host, caller, params),
        OpKind::PluginsInstall => op_plugins_install(api, host, caller, params),
        OpKind::PluginsRun => op_plugins_run(host, caller, params),
        OpKind::StatusItemsSet => op_status_items_set(host, caller, params),
        OpKind::FormatsList => op_formats_list(host),
        OpKind::ProjectInfo => op_project_info(host),
        OpKind::ProjectStatus => op_project_status(api, host, caller),
        OpKind::ProjectListFiles => op_project_list_files(api, host, caller, params),
        OpKind::ProjectOpenDocument => op_project_open_document(api, host, caller, params),
        OpKind::DocumentResample => op_document_resample(api, host, caller, params),
        OpKind::DocumentExport => op_document_export(api, host, caller, params),
        OpKind::DocumentReload => op_document_reload(api, host, caller, params),
        OpKind::CommandsList => op_commands_list(host, params),
        OpKind::CommandsRun => op_commands_run(host, caller, params),
        OpKind::PanelsList => op_panels_list(host),
        OpKind::PanelsOpen => op_panels_set_open(host, params, true),
        OpKind::PanelsClose => op_panels_set_open(host, params, false),
        OpKind::PanelsFocus => op_panels_focus(host, params),
        OpKind::SettingsList => op_settings_list(host, caller, params),
        OpKind::SettingsGet => op_settings_get(host, caller, params),
        OpKind::SettingsSet => op_settings_set(host, caller, params),
        OpKind::SettingsOpen => op_settings_open(host, caller, params),
        OpKind::TranslationProject => op_translation_project(host, caller, params),
        OpKind::TranslationProjectWrite => op_translation_project_write(host, caller, params),
        OpKind::ProgramsRun => op_programs_run(api, host, caller, params),
        OpKind::ProgramsStart => op_programs_start(api, host, caller, params),
        OpKind::ProgramsSend => op_programs_send(host, caller, params),
        OpKind::ProgramsStop => op_programs_stop(host, caller, params),
        OpKind::AutomationMacros => op_automation_macros(host, params),
        OpKind::AutomationRunMacro => op_automation_run_macro(host, caller, params),
        OpKind::AutomationRun => op_automation_run(host, caller, params),
        OpKind::VideoInfo => op_video_info(host),
        OpKind::VideoFrameAtTime => op_video_frame_at_time(host, params),
        OpKind::VideoTimeOfFrame => op_video_time_of_frame(host, params),
        OpKind::VideoFrame => op_video_frame(host, caller, params),
        OpKind::VideoInkBounds => op_video_ink_bounds(host, caller, params),
        OpKind::VideoColours => op_video_colours(host, params),
        OpKind::VideoKeyframes => op_video_keyframes(host, params),
        OpKind::VideoFrames => op_video_frames(host, params),
        OpKind::VideoSetKeyframes => op_video_set_keyframes(api, host, caller, params),
        OpKind::AudioInfo => op_audio_info(host),
        OpKind::AudioPeaks => op_audio_peaks(host, params),
        OpKind::AudioSilenceSegments => op_audio_silence_segments(host, params),
        OpKind::MediaActive => op_media_active(host),
        OpKind::MediaInspect => op_media_inspect(api, host, caller, params),
        OpKind::MediaExtractAudio => op_media_extract_audio(api, host, caller, params),
        OpKind::MuxPlan => op_mux_plan(api, host, caller, params),
        OpKind::MuxCut => op_mux_cut(api, host, caller, params),
        OpKind::MuxRun => op_mux_run(api, host, caller, params),
        OpKind::MediaBurnClip => op_media_burn_clip(api, host, caller, params),
        OpKind::ClipsList => op_clips_list(host),
        OpKind::ClipsRead => op_clips_read(host, params),
        OpKind::NodesCatalogue => op_nodes_catalogue(params),
        OpKind::NodesValidate => op_nodes_validate(params),
        OpKind::EffectsGraphs => op_effects_graphs(host, caller, params),
        OpKind::EffectsGraph => op_effects_graph(host, caller, params),
        OpKind::EffectsEdit => op_effects_edit(params),
        OpKind::EffectsPreview => op_effects_preview(host, caller, params),
        OpKind::EffectsSave => op_effects_save(api, host, caller, params),
        OpKind::EffectsApply => op_effects_apply(api, host, caller, params),
        OpKind::TypesetPerspective => op_typeset_perspective(host, caller, params),
        OpKind::TypesetClip => op_typeset_clip(host, caller, params),
        OpKind::TypesetDrawing => op_typeset_drawing(host, caller, params),
        OpKind::TypesetShift => op_typeset_shift(host, caller, params),
        OpKind::TypesetHydra => op_typeset_hydra(host, caller, params),
        OpKind::TypesetCheck => op_typeset_check(host, caller, params),
        OpKind::TypesetApply => op_typeset_apply(api, host, caller, params),
        OpKind::KaraokeSyllables => op_karaoke_syllables(host, caller, params),
        OpKind::KaraokeSplit => op_karaoke_split(host, caller, params),
        OpKind::KaraokeTime => op_karaoke_time(host, caller, params),
        OpKind::KaraokeOnsets => op_karaoke_onsets(host, params),
        OpKind::KaraokeSnap => op_karaoke_snap(host, caller, params),
        OpKind::KaraokeKanji => op_karaoke_kanji(host, caller, params),
        OpKind::KaraokeFurigana => op_karaoke_furigana(host, caller, params),
        OpKind::KaraokeCheck => op_karaoke_check(host, caller, params),
        OpKind::KaraokeTemplatePreview => op_karaoke_template_preview(api, host, caller, params),
        OpKind::KaraokeApplyTemplate => op_karaoke_apply_template(api, host, caller, params),
        OpKind::KaraokeAlign => op_karaoke_align(host, caller, params),
        OpKind::FontsList => op_fonts_list(host, caller, params),
        OpKind::FontsAudit => op_fonts_audit(api, host, caller, params),
        OpKind::FontsCheckCoverage => op_fonts_check_coverage(host, caller, params),
        OpKind::FontsSearch => op_fonts_search(host, caller, params),
        OpKind::FontsCollect => op_fonts_collect(api, host, caller, params),
        OpKind::FontsAttach => op_fonts_attach(api, host, caller, params),
        OpKind::TimingSnapToKeyframes => op_timing_snap_to_keyframes(api, host, caller, params),
        OpKind::TimingFixOverlaps => op_timing_fix_overlaps(api, host, caller, params),
        OpKind::TimingApplyLead => op_timing_apply_lead(api, host, caller, params),
        OpKind::AlignRun => op_align_run(api, host, caller, params),
        OpKind::QcAudit => op_qc_audit(api, host, caller, params),
        OpKind::SpellingCheck => op_spelling_check(api, host, caller, params),
        OpKind::GrammarCheck => op_grammar_check(api, host, caller, params),
        OpKind::JapaneseTokenize => op_japanese_tokenize(host, caller, params),
        OpKind::DocumentCompare => op_document_compare(api, host, caller, params),
        OpKind::VisualSampleFrameColor => op_visual_sample_frame_color(host, params),
        OpKind::VisualMeasureTextBbox => op_visual_measure_text_bbox(host, caller, params),
        OpKind::VisualSolvePerspective => op_visual_solve_perspective(host, caller, params),
        OpKind::MotionInspect => op_motion_inspect(host, caller, params),
        OpKind::MotionApplyTracking => op_motion_apply_tracking(api, host, caller, params),
        OpKind::NodeTraceImage => op_node_trace_image(api, host, caller, params),
        OpKind::Delegate => fail(
            errors::UNAVAILABLE,
            format!("Operation \"{op}\" is not wired on this host."),
        ),
    }
}

pub(crate) fn can_see_document(caller: &Caller, docs: &dyn DocumentHost, id: DocumentId) -> bool {
    caller.all_documents || docs.editing_target() == Some(id) || caller.attached.contains(&id)
}

pub(crate) fn bool_param(params: &Value, key: &str, default: bool) -> bool {
    params.get(key).and_then(Value::as_bool).unwrap_or(default)
}

/// The Document a call names, else the editing target.
pub(crate) fn target<'a>(
    host: &'a ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> Result<(DocumentId, &'a DocumentSession), Box<ApiError>> {
    let docs = host
        .documents
        .as_deref()
        .ok_or_else(|| err(errors::UNAVAILABLE, "No documents are available."))?;
    let id = resolve_document(docs, caller, params)?;
    let session = docs
        .session(id)
        .ok_or_else(|| err(errors::NOT_FOUND, "No Document is open."))?;
    Ok((id, session))
}

pub(crate) fn finish_edit(
    api: &mut Api,
    host: &mut ApiHost<'_>,
    caller: &Caller,
    id: DocumentId,
    name: &str,
    before: Option<SubtitleDocument>,
    previous: ContentId,
) {
    if let (Some(before), Some(review), Some(docs)) = (
        before,
        host.review.as_deref_mut(),
        host.documents.as_deref(),
    ) && let Some(session) = docs.session(id)
    {
        review.record_document_edit(
            id,
            &caller.id,
            &caller.label,
            name,
            &before,
            previous,
            session,
        );
    }
    if let Some(docs) = host.documents.as_deref_mut() {
        docs.committed(id);
    }
    api.document_changed(host, id);
}

pub(crate) fn resolve_document(
    docs: &dyn DocumentHost,
    caller: &Caller,
    params: &Value,
) -> Result<DocumentId, Box<ApiError>> {
    let id = match params.get("document").and_then(Value::as_u64) {
        Some(raw) => {
            let id = DocumentId(raw);
            if !can_see_document(caller, docs, id) {
                return Err(Box::new(ApiError::with_data(
                    errors::NOT_GRANTED,
                    "Only the active Document and the attached ones are available without the documents.all grant.",
                    json!({ "document": raw }),
                )));
            }
            id
        }
        None => docs
            .editing_target()
            .ok_or_else(|| err(errors::NOT_FOUND, "No Document is open."))?,
    };
    if docs.session(id).is_none() {
        return Err(Box::new(ApiError::with_data(
            errors::NOT_FOUND,
            format!("No open Document has id {}.", id.0),
            json!({ "document": id.0 }),
        )));
    }
    Ok(id)
}
