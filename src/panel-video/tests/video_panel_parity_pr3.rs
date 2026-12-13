#![forbid(unsafe_code)]

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use gpui::{App, AppContext as _, TestAppContext};
use hikari_ass::load_ass;
use hikari_document::{DocumentSession, Selection, SubtitleDocument};
use hikari_settings::{Defaults, SettingValue, WindowId, ids};
use hikari_shell::{I18nEntity, I18nHandle, SettingsEntity, SettingsHandle, install_shell_globals};
use hikari_tools::center_times::centered_time;
use hikari_tools::timebase::LegacyTimebase as ToolsTimebase;
use hikari_video::overlay::{OverlayFrame, OverlayPixels, RenderError, RenderSnapshot};
use hikari_video::properties::{
    LAYOUT_RESOLUTION_STEP, LayoutQuestion, LayoutResMismatch, LegacyColourMatrix,
    MATRIX_CONVERSION_STEP, MatrixQuestion, Resolution, VideoColour, VideoPropertyAction,
    ffms_colour,
};
use hikari_video::selection::{LIBASS_PROVIDER, SubtitleRendererSelection};
use hikari_video::sources::NextFileStep;
use hikari_video::subtitle_render::SubtitleRendererPort;
use hikari_video::timing::LegacyTimebase as VideoTimebase;

use hikari_panel_video::{
    DummyVideoFrameSource, LiveEditOverlayBridge, SubtitleBoundaryStepper, TabTimecodesRegistry,
    VIDEO_FILE_WALK_NOTICE_KEY, VideoFolderNavigator, VideoIndexingState, VideoOpenFailureStage,
    VideoOpenLog, VideoPanelView, VideoPropertiesCoordinator, VideoRecentStore,
    VideoRefreshCoalescer, VideoSourceMeta, VideoSubtitleFilterBridge,
    center_selected_times_in_frames, enumerate_video_folder, insert_time_from_video,
    normalize_lexical_path, read_timecodes_file_bounded, register_video_commands,
    register_video_panel, warn_removed_ffms2_hotkeys,
};

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(tag: &str) -> Self {
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "hikari-panel-video-pr3-{}-{seq}-{tag}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn setup_env(cx: &mut App) {
    install_shell_globals(cx);
    let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
    cx.set_global(SettingsHandle(settings));
    let i18n = cx.new(|_| I18nEntity::bundled());
    cx.set_global(I18nHandle(i18n));
    register_video_panel(cx);
    register_video_commands(cx);
}

fn load_session(ass: &str) -> DocumentSession {
    let loaded = load_ass(ass.as_bytes());
    let doc = SubtitleDocument::new(loaded.document);
    let mut session = DocumentSession::new(doc, false);
    let first_id = session.document().lines().next().map(|l| l.id);
    if let Some(id) = first_id {
        let mut selected = BTreeSet::new();
        selected.insert(id);
        session.set_selection(Selection {
            active: Some(id),
            selected,
            anchor: Some(id),
            extent: None,
        });
    }
    session
}

fn touch(path: &Path) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent");
    }
    fs::write(path, b"video").expect("write stub file");
}

struct StubRenderer {
    pixel_tag: u8,
}

impl SubtitleRendererPort for StubRenderer {
    fn prepare(&mut self, _snapshot: RenderSnapshot) -> Result<u64, RenderError> {
        Ok(1)
    }

    fn render(
        &mut self,
        _time_us: i64,
        width: i32,
        height: i32,
    ) -> Result<OverlayFrame, RenderError> {
        let w = width.max(1) as usize;
        let h = height.max(1) as usize;
        let mut pixels = vec![0u8; w * h * 4];
        pixels[0] = self.pixel_tag;
        pixels[3] = 255;
        Ok(OverlayFrame {
            width,
            height,
            stride: w * 4,
            empty: false,
            pixels: OverlayPixels::from_vec(pixels),
            ..Default::default()
        })
    }
}

// parity: ShellTest::nextFileWalksTheVideosFolder
#[gpui::test]
fn next_file_walks_the_videos_folder(cx: &mut TestAppContext) {
    cx.update(setup_env);
    let tmp = TempDirGuard::new("walk-folder");
    let a = tmp.path().join("a.mkv");
    let b = tmp.path().join("b.MKV");
    let c = tmp.path().join("c.mp4");
    let note = tmp.path().join("notes.txt");
    for p in [&a, &b, &c, &note] {
        touch(p);
    }

    cx.update(|cx| {
        let i18n = cx.global::<I18nHandle>().0.read(cx).runtime();
        let mut nav = VideoFolderNavigator::new();

        assert_eq!(
            nav.step_file(Some(&a), true),
            Some(NextFileStep::Open(b.to_string_lossy().into_owned()))
        );
        assert_eq!(
            nav.step_file(Some(&b), true),
            Some(NextFileStep::Open(c.to_string_lossy().into_owned()))
        );
        assert_eq!(nav.step_file(Some(&c), true), Some(NextFileStep::Restart));

        let prompt = nav.prepare_prompt(Some(&c), false, &[], i18n);
        assert!(prompt.should_ask);
        assert_eq!(prompt.title, "Previous file");
        assert_eq!(prompt.text, "Open the previous video in this folder?");
        assert_eq!(prompt.detail, "b.MKV");
        assert_eq!(prompt.target_path.as_deref(), Some(b.as_path()));

        let hidden = vec![VIDEO_FILE_WALK_NOTICE_KEY.to_owned()];
        let suppressed = nav.prepare_prompt(Some(&b), false, &hidden, i18n);
        assert!(!suppressed.should_ask);
        assert_eq!(suppressed.target_path.as_deref(), Some(a.as_path()));
    });
}

// parity: ShellTest::nextFileWalksTheCaptureFolderInNaturalOrder
#[gpui::test]
fn next_file_walks_the_capture_folder_in_natural_order(_cx: &mut TestAppContext) {
    let tmp = TempDirGuard::new("natural-order");
    for name in [
        "ep10.mkv",
        "ep2.mkv",
        "ep1.mkv",
        "ep03.mkv",
        "ep20.mp4",
        "readme.txt",
    ] {
        touch(&tmp.path().join(name));
    }

    let ordered = enumerate_video_folder(tmp.path()).expect("enumerate");
    let names: Vec<String> = ordered
        .iter()
        .map(|p| {
            Path::new(p)
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    assert_eq!(
        names,
        vec!["ep1.mkv", "ep2.mkv", "ep03.mkv", "ep10.mkv", "ep20.mp4"]
    );

    let mut nav = VideoFolderNavigator::new();
    let mut cur = PathBuf::from(&ordered[0]);
    let mut visited = Vec::new();
    while let Some(NextFileStep::Open(next)) = nav.step_file(Some(&cur), true) {
        visited.push(
            Path::new(&next)
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned(),
        );
        cur = PathBuf::from(next);
    }
    assert_eq!(visited, vec!["ep2.mkv", "ep03.mkv", "ep10.mkv", "ep20.mp4"]);
    assert_eq!(nav.step_file(Some(&cur), true), Some(NextFileStep::Restart));
}

// parity: ShellTest::nextFileListsWhatLegacyListed
#[gpui::test]
fn next_file_lists_what_legacy_listed(_cx: &mut TestAppContext) {
    let tmp = TempDirGuard::new("legacy-list");
    let sub = tmp.path().join("sub");
    fs::create_dir_all(&sub).expect("mkdir sub");
    let a = tmp.path().join("a.mkv");
    let c = tmp.path().join("c.mkv");
    touch(&a);
    touch(&c);
    #[cfg(unix)]
    {
        let _ =
            std::os::unix::fs::symlink(tmp.path().join("missing.mkv"), tmp.path().join("b.mkv"));
    }

    let listed = enumerate_video_folder(tmp.path()).expect("enumerate");
    assert_eq!(
        listed,
        vec![
            a.to_string_lossy().into_owned(),
            c.to_string_lossy().into_owned(),
        ]
    );

    let dotted_c = tmp.path().join("sub").join("..").join("c.mkv");
    assert_eq!(normalize_lexical_path(&dotted_c), c);

    let mut nav = VideoFolderNavigator::new();
    assert_eq!(
        nav.step_file(Some(&dotted_c), true),
        Some(NextFileStep::Restart)
    );
    assert_eq!(
        nav.step_file(Some(&dotted_c), false),
        Some(NextFileStep::Open(a.to_string_lossy().into_owned()))
    );
}

// parity: ShellTest::nextFileWithNoVideoAndNoRecentDoesNothing
#[gpui::test]
fn next_file_with_no_video_and_no_recent_does_nothing(cx: &mut TestAppContext) {
    cx.update(setup_env);

    cx.update(|cx| {
        let i18n = cx.global::<I18nHandle>().0.read(cx).runtime();
        let mut nav = VideoFolderNavigator::new();
        assert_eq!(nav.step_file(None, true), None);
        assert_eq!(nav.step_file(None, false), None);

        for next in [true, false] {
            let prompt = nav.prepare_prompt(None, next, &[], i18n);
            assert!(prompt.detail.is_empty());
            assert!(prompt.target_path.is_none());
        }
    });
}

// parity: ShellTest::videoRecentListsAndDialogFolders
#[gpui::test]
fn video_recent_lists_and_dialog_folders(cx: &mut TestAppContext) {
    cx.update(setup_env);
    let tmp = TempDirGuard::new("recent-lists");
    let clip = tmp.path().join("clip.mkv");
    let cfr = tmp.path().join("cfr.mkv");
    let gone = tmp.path().join("gone.mkv");
    let episode = tmp.path().join("subs").join("ep1.ass");
    let keys = tmp.path().join("keys.txt");
    let bad = tmp.path().join("bad.txt");
    touch(&clip);
    touch(&cfr);
    touch(&episode);
    touch(&keys);
    touch(&bad);

    let pruned = VideoRecentStore::prune_missing(&[gone.to_string_lossy().into_owned()]);
    assert!(pruned.is_empty());

    let mut recent_videos = Vec::new();
    VideoRecentStore::record(&mut recent_videos, &clip);
    VideoRecentStore::record(&mut recent_videos, &cfr);
    let rows = VideoRecentStore::format_menu_rows(&recent_videos);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].0, "1 cfr.mkv");
    assert_eq!(rows[1].0, "2 clip.mkv");

    VideoRecentStore::record(&mut recent_videos, &clip);
    assert_eq!(recent_videos[0], clip.to_string_lossy());
    assert_eq!(
        VideoRecentStore::dialog_folder(Some(&episode), tmp.path()),
        episode.parent().unwrap()
    );
    assert_eq!(
        VideoRecentStore::dialog_folder(None, tmp.path()),
        tmp.path()
    );

    let mut recent_keys = Vec::new();
    VideoRecentStore::record(&mut recent_keys, &keys);
    VideoRecentStore::record(&mut recent_keys, &bad);
    fs::remove_file(&bad).expect("remove bad");
    let key_rows = VideoRecentStore::format_menu_rows(&recent_keys);
    assert_eq!(key_rows.len(), 1);
    assert_eq!(key_rows[0].1, keys);

    cx.update(|cx| {
        let settings = cx.global::<SettingsHandle>().0.clone();
        settings.update(cx, |s, cx| {
            let _ = s.set(
                ids::RECENT_VIDEO,
                SettingValue::List(recent_videos.clone()),
                cx,
            );
        });
        assert_eq!(
            settings.read(cx).list(ids::RECENT_VIDEO, WindowId(0)),
            recent_videos
        );
    });
}

// parity: ShellTest::aFailedVideoOpenLogsLegacysMessageForItsStage
#[gpui::test]
fn a_failed_video_open_logs_legacys_message_for_its_stage(cx: &mut TestAppContext) {
    cx.update(setup_env);

    cx.update(|cx| {
        let i18n = cx.global::<I18nHandle>().0.read(cx).runtime();
        let mut log = VideoOpenLog::default();

        let cases = [
            (
                VideoOpenFailureStage::Indexing(String::from("fake indexing error")),
                "Indexing error occurred: fake indexing error",
            ),
            (VideoOpenFailureStage::Source, "Cannot create VideoSource."),
            (
                VideoOpenFailureStage::Convert,
                "Cannot convert video to RGBA",
            ),
        ];

        for (stage, expected) in cases {
            let before = log.count_containing(expected);
            let errors = log.error_count();
            let msg = log.record_failure(&stage, i18n);
            assert_eq!(msg, expected);
            assert_eq!(log.last_message(), expected);
            assert_eq!(log.error_count(), errors + 1);
            assert!(
                log.history()
                    .iter()
                    .any(|h| h == &format!("Open video: {expected}"))
            );
            assert_eq!(log.count_containing(expected), before + 1);
        }

        let unavail = log.record_failure(
            &VideoOpenFailureStage::Unavailable(String::from("the file could not be read")),
            i18n,
        );
        assert!(unavail.starts_with("Video unavailable:"));
        assert_eq!(log.last_message(), unavail);
    });
}

// parity: ShellTest::indexingLeavesTheInterfaceResponsive
#[gpui::test]
fn indexing_leaves_the_interface_responsive(cx: &mut TestAppContext) {
    cx.update(setup_env);

    cx.update(|cx| {
        let i18n = cx.global::<I18nHandle>().0.read(cx).runtime();
        let mut indexing = VideoIndexingState::default();
        indexing.begin("long.mkv", i18n);
        assert!(indexing.is_active());
        assert!(indexing.is_indeterminate());
        assert_eq!(indexing.status_label(), "Indexing long.mkv\u{2026}");

        for step in 0..=2_000 {
            let _ = indexing.report_progress(f64::from(step) / 2_000.0);
        }
        assert!(indexing.progress_reports() > 1);
        assert!(indexing.progress_reports() <= 1001);
        assert!((indexing.progress() - 1.0).abs() < 1e-6);

        indexing.finish();
        assert!(!indexing.is_active());
    });
}

// parity: ShellTest::indexingCancelsAndTheFfms2ToggleIsGone
#[gpui::test]
fn indexing_cancels_and_the_ffms2_toggle_is_gone(cx: &mut TestAppContext) {
    cx.update(setup_env);

    cx.update(|cx| {
        let i18n = cx.global::<I18nHandle>().0.read(cx).runtime();
        let mut indexing = VideoIndexingState::default();
        assert!(!indexing.is_active());
        indexing.begin("longgop.mkv", i18n);
        assert!(indexing.is_active());
        assert!(indexing.is_indeterminate());

        let log = VideoOpenLog::default();
        let before_msg = log.last_message().to_owned();
        indexing.cancel();
        assert!(!indexing.is_active());
        assert!(indexing.is_cancelled());
        assert_eq!(log.last_message(), before_msg);

        let notices = warn_removed_ffms2_hotkeys(&[
            String::from("GLOBAL_VIDEO_INDEXING G=Ctrl-Shift-I"),
            String::from("GLOBAL_SAVE_SUBS G=Ctrl-S"),
        ]);
        assert_eq!(notices.len(), 1);
        assert!(notices[0].contains("Ctrl-Shift-I"));
        assert!(notices[0].contains("Open video with FFMS2"));
    });
}

// parity: ShellTest::openingAVideoOffersToSetTheMatrixAndLayoutResolution
#[gpui::test]
fn opening_a_video_offers_to_set_the_matrix_and_layout_resolution(cx: &mut TestAppContext) {
    cx.update(setup_env);
    let mut session = load_session(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: 640\nPlayResY: 360\nYCbCr Matrix: TV.601\n\n\
         [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{\\c&H0000FF&}line\n",
    );
    let video_res = Resolution {
        width: 1280,
        height: 720,
    };
    let colour = VideoColour {
        color_space: ffms_colour::BT709,
        color_range: ffms_colour::RANGE_MPEG,
        ..Default::default()
    };

    let offer = cx.update(|cx| {
        let i18n = cx.global::<I18nHandle>().0.read(cx).runtime();
        VideoPropertiesCoordinator::evaluate_on_open(
            &session,
            video_res,
            colour,
            LayoutResMismatch::OnAspectChange,
            i18n,
        )
    });
    assert_eq!(offer.matrix_check.question, MatrixQuestion::Mismatch);
    assert!(offer.offer_layout_resolution);
    assert_eq!(offer.layout_check.question, LayoutQuestion::Missing);
    assert_eq!(offer.matrix_choices.len(), 3);
    assert!(offer.matrix_choices[1].is_default);
    assert_eq!(
        offer.matrix_choices[2].text,
        "Convert colours and set to TV.709"
    );

    let action = VideoPropertiesCoordinator::apply_matrix_choice(&mut session, "convert", "TV.709")
        .expect("convert matrix");
    assert_eq!(action, VideoPropertyAction::SetToPlayResOrConvert);
    assert_eq!(
        session.document().script_info(b"YCbCr Matrix"),
        Some(b"TV.709".as_slice())
    );
    assert_eq!(
        session.step_name(session.history_cursor()),
        Some(MATRIX_CONVERSION_STEP.as_bytes())
    );
    let converted_text = String::from_utf8_lossy(&session.document().lines().next().unwrap().text);
    assert_ne!(converted_text, "{\\c&H0000FF&}line");
}

// parity: ShellTest::theResolutionQuestionAlsoSetsTheLayoutResolution
#[gpui::test]
fn the_resolution_question_also_sets_the_layout_resolution(cx: &mut TestAppContext) {
    cx.update(setup_env);
    let mut session = load_session(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: 640\nPlayResY: 360\nYCbCr Matrix: TV.709\n\n\
         [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,line\n",
    );
    let video_res = Resolution {
        width: 1920,
        height: 1080,
    };
    let colour = VideoColour {
        color_space: ffms_colour::BT709,
        color_range: ffms_colour::RANGE_MPEG,
        ..Default::default()
    };

    let offer = cx.update(|cx| {
        let i18n = cx.global::<I18nHandle>().0.read(cx).runtime();
        VideoPropertiesCoordinator::evaluate_on_open(
            &session,
            video_res,
            colour,
            LayoutResMismatch::Always,
            i18n,
        )
    });
    assert_eq!(offer.matrix_check.question, MatrixQuestion::None);
    assert!(offer.offer_layout_resolution);
    assert_eq!(
        offer.layout_check.play,
        Resolution {
            width: 640,
            height: 360
        }
    );

    VideoPropertiesCoordinator::apply_layout_resolution(&mut session, video_res)
        .expect("set layout res");
    assert_eq!(
        session.document().script_info(b"LayoutResX"),
        Some(b"1920".as_slice())
    );
    assert_eq!(
        session.document().script_info(b"LayoutResY"),
        Some(b"1080".as_slice())
    );
    assert_eq!(
        session.step_name(session.history_cursor()),
        Some(LAYOUT_RESOLUTION_STEP.as_bytes())
    );
}

// parity: ShellTest::scriptPropertiesMatrixRecoloursTheVideo
#[gpui::test]
fn script_properties_matrix_recolours_the_video(_cx: &mut TestAppContext) {
    let mut session = load_session(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: 1280\nPlayResY: 720\nYCbCr Matrix: TV.709\n\n\
         [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,x\n",
    );
    let mut matrix = LegacyColourMatrix::default();
    let _ = matrix.open(
        ffms_colour::BT709,
        ffms_colour::RANGE_MPEG,
        1280,
        720,
        "TV.709",
    );
    let bt709_rgb = VideoPropertiesCoordinator::ycbcr_sample_to_rgb(&matrix, 180, 60, 200);

    VideoPropertiesCoordinator::apply_matrix_choice(&mut session, "set", "TV.601")
        .expect("set TV.601");
    let change = matrix.set("TV.601").expect("matrix change");
    let bt601_rgb = VideoPropertiesCoordinator::ycbcr_sample_to_rgb(&matrix, 180, 60, 200);
    assert_ne!(bt709_rgb, bt601_rgb);
    assert_eq!(matrix.applied(), "TV.601");
    assert_eq!(
        session.document().script_info(b"YCbCr Matrix"),
        Some(b"TV.601".as_slice())
    );

    assert!(session.undo());
    matrix.revert(&change);
    assert_eq!(matrix.applied(), "TV.709");
    assert_eq!(
        VideoPropertiesCoordinator::ycbcr_sample_to_rgb(&matrix, 180, 60, 200),
        bt709_rgb
    );
}

// parity: ShellTest::untaggedHdVideoIsConvertedAsItsMatrix
#[gpui::test]
fn untagged_hd_video_is_converted_as_its_matrix(_cx: &mut TestAppContext) {
    let mut matrix = LegacyColourMatrix::default();
    let _ = matrix.open(
        ffms_colour::UNSPECIFIED,
        ffms_colour::RANGE_UNSPECIFIED,
        1280,
        720,
        "PC.709",
    );
    assert!(!matrix.source_tagged());
    assert_eq!(matrix.source(), "TV.709");
    assert_eq!(matrix.applied(), "TV.709");

    let rgb_709 = VideoPropertiesCoordinator::ycbcr_sample_to_rgb(&matrix, 180, 60, 200);
    let _ = matrix.set("TV.601");
    let rgb_601 = VideoPropertiesCoordinator::ycbcr_sample_to_rgb(&matrix, 180, 60, 200);
    assert_ne!(rgb_709, rgb_601);
}

// parity: ShellTest::editsInOneTurnRefreshTheVideoOnce
#[gpui::test]
fn edits_in_one_turn_refresh_the_video_once(_cx: &mut TestAppContext) {
    let mut coalescer = VideoRefreshCoalescer::default();
    let before = coalescer.subtitle_updates();

    coalescer.mark_edited("Wafer gym A");
    coalescer.mark_edited("Wafer gym AB");
    coalescer.mark_edited("Wafer gym ABC");
    assert_eq!(coalescer.subtitle_updates(), before);
    assert!(coalescer.is_dirty());

    assert!(coalescer.flush());
    assert_eq!(coalescer.subtitle_updates(), before + 1);
    assert_eq!(coalescer.last_rendered_text(), "Wafer gym ABC");
    assert!(!coalescer.flush());
    assert_eq!(coalescer.subtitle_updates(), before + 1);
}

// parity: ShellTest::subtitleDisplayFilterSwitchesOnTheLoadedVideo
#[gpui::test]
fn subtitle_display_filter_switches_on_the_loaded_video(_cx: &mut TestAppContext) {
    let mut selection = SubtitleRendererSelection::new(StubRenderer { pixel_tag: 0x11 });
    selection.set_external_providers(&["VSFilter"], |name| {
        (name == "VSFilter").then(|| Box::new(StubRenderer { pixel_tag: 0x77 }) as Box<_>)
    });
    let mut bridge = VideoSubtitleFilterBridge::new(selection);
    assert_eq!(bridge.selection().active_name(), LIBASS_PROVIDER);
    let libass_frame = bridge
        .selection_mut()
        .render(1_500_000, 640, 360)
        .expect("libass render");
    assert_eq!(libass_frame.pixels.as_slice()[0], 0x11);

    let gen_before = bridge.overlay_generation();
    assert!(bridge.switch_provider("VSFilter", true));
    assert_eq!(bridge.selection().active_name(), "VSFilter");
    assert_eq!(bridge.overlay_generation(), gen_before + 1);
    let ext_frame = bridge
        .selection_mut()
        .render(1_500_000, 640, 360)
        .expect("ext render");
    assert_eq!(ext_frame.pixels.as_slice()[0], 0x77);

    assert!(bridge.switch_provider(LIBASS_PROVIDER, true));
    assert_eq!(bridge.selection().active_name(), LIBASS_PROVIDER);
}

// parity: ShellTest::liveVideoEditingFollowsTheDraft
#[gpui::test]
fn live_video_editing_follows_the_draft(_cx: &mut TestAppContext) {
    let mut bridge = LiveEditOverlayBridge::new("initial");
    assert_eq!(bridge.shown_text(), "initial");

    bridge.edit_draft("live draft");
    assert_eq!(bridge.shown_text(), "live draft");
    assert_eq!(bridge.committed_text(), "initial");

    let renders_before = bridge.render_count();
    bridge.set_disable_live_editing(true);
    assert_eq!(bridge.shown_text(), "initial");
    assert_eq!(bridge.render_count(), renders_before + 1);

    let renders_disabled = bridge.render_count();
    bridge.edit_draft("hidden draft");
    assert_eq!(bridge.shown_text(), "initial");
    assert_eq!(bridge.render_count(), renders_disabled);

    bridge.commit_draft();
    assert_eq!(bridge.shown_text(), "hidden draft");
    assert_eq!(bridge.committed_text(), "hidden draft");

    bridge.set_disable_live_editing(false);
    bridge.edit_draft("reverted");
    assert_eq!(bridge.shown_text(), "reverted");
    bridge.discard_draft();
    assert_eq!(bridge.shown_text(), "hidden draft");
}

// parity: ShellTest::subtitleBoundariesStepThroughTheLines
#[gpui::test]
fn subtitle_boundaries_step_through_the_lines(_cx: &mut TestAppContext) {
    let session = load_session(
        "[Script Info]\nScriptType: v4.00+\n\n\
         [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         Dialogue: 0,0:00:00.25,0:00:00.75,Default,,0,0,0,,first\n\
         Dialogue: 0,0:00:01.00,0:00:01.50,Default,,0,0,0,,second\n",
    );
    let timebase = VideoTimebase::new(Vec::new(), 25.0);
    let first_at = |ms: i32| timebase.frame_at(ms);
    let last_before = |ms: i32| timebase.frame_at(ms) - 1;

    let mut stepper = SubtitleBoundaryStepper::new(0, 1);
    let b1 = stepper.step(&session, &timebase, true, false).unwrap();
    assert_eq!(b1.frame, first_at(250));
    assert_eq!(stepper.active_line_number(), 1);

    let b2 = stepper.step(&session, &timebase, true, false).unwrap();
    assert_eq!(b2.frame, last_before(750));

    let b3 = stepper.step(&session, &timebase, true, false).unwrap();
    assert_eq!(b3.frame, first_at(1000));
    assert_eq!(stepper.active_line_number(), 2);

    let b4 = stepper.step(&session, &timebase, false, false).unwrap();
    assert_eq!(b4.frame, last_before(750));
    assert_eq!(stepper.active_line_number(), 1);

    let shown = stepper.pending_frame();
    assert!(stepper.step(&session, &timebase, false, true).is_none());
    assert_eq!(stepper.pending_frame(), shown);
}

// parity: ShellTest::quickBoundaryPressesStepFromThePendingFrame
#[gpui::test]
fn quick_boundary_presses_step_from_the_pending_frame(_cx: &mut TestAppContext) {
    let session = load_session(
        "[Script Info]\nScriptType: v4.00+\n\n\
         [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         Dialogue: 0,0:00:00.25,0:00:00.75,Default,,0,0,0,,first\n\
         Dialogue: 0,0:00:01.00,0:00:01.50,Default,,0,0,0,,second\n",
    );
    let timebase = VideoTimebase::new(Vec::new(), 25.0);
    let first_at = |ms: i32| timebase.frame_at(ms);
    let last_before = |ms: i32| timebase.frame_at(ms) - 1;

    let mut stepper = SubtitleBoundaryStepper::new(0, 1);
    assert!(stepper.step(&session, &timebase, true, false).is_some());
    assert!(stepper.step(&session, &timebase, true, false).is_some());
    assert_eq!(stepper.shown_frame(), 0);
    assert_eq!(stepper.pending_frame(), last_before(750));
    stepper.settle();
    assert_eq!(stepper.shown_frame(), last_before(750));
    assert_eq!(stepper.active_line_number(), 1);

    assert!(stepper.step(&session, &timebase, false, false).is_some());
    stepper.settle();
    assert_eq!(stepper.shown_frame(), first_at(250));

    assert!(stepper.step(&session, &timebase, true, false).is_some());
    assert!(stepper.step(&session, &timebase, false, false).is_some());
    stepper.settle();
    assert_eq!(stepper.shown_frame(), first_at(250));
    assert_eq!(stepper.active_line_number(), 1);
}

// parity: ShellTest::aTimecodesFileTimesTheVideoForItsTab
#[gpui::test]
fn a_timecodes_file_times_the_video_for_its_tab(_cx: &mut TestAppContext) {
    let tmp = TempDirGuard::new("tab-timecodes");
    let tc_path = tmp.path().join("fa21-timecodes.txt");
    let mut contents = String::from("# timecode format v2\n");
    for frame in 0..40 {
        contents.push_str(&format!("{}\n", frame * 100));
    }
    fs::write(&tc_path, contents).expect("write timecodes");

    assert!(read_timecodes_file_bounded(tmp.path()).is_err());
    assert_eq!(
        read_timecodes_file_bounded(&tc_path)
            .expect("bounded read")
            .starts_ms
            .len(),
        40
    );

    #[cfg(unix)]
    {
        let link = tmp.path().join("link.txt");
        let _ = std::os::unix::fs::symlink(&tc_path, &link);
        assert!(read_timecodes_file_bounded(&link).is_err());
    }

    let mut session = load_session(
        "[Script Info]\nScriptType: v4.00+\n\n\
         [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a\n",
    );
    let mut tabs = TabTimecodesRegistry::default();
    tabs.select_tab(1);
    assert!(tabs.active().is_none());

    let loaded = tabs.open_for_active_tab(&tc_path).expect("open timecodes");
    assert_eq!(loaded.fps_field_text(), "10");
    assert_eq!(
        loaded.fps_tooltip(),
        "Frames per second, average of the timecodes file fa21-timecodes.txt"
    );

    let tb_vfr = tabs.effective_video_timebase(25.0);
    assert_eq!(tb_vfr.frame_at(1000), 10);
    let inserted_vfr =
        insert_time_from_video(&mut session, &tb_vfr, 24, false).expect("insert vfr");
    assert_eq!(inserted_vfr, 2_350);
    assert_eq!(
        session
            .document()
            .lines()
            .next()
            .unwrap()
            .start
            .value
            .microseconds(),
        2_350_000
    );

    tabs.select_tab(2);
    assert!(tabs.active().is_none());
    tabs.select_tab(1);
    assert!(tabs.active().is_some());

    assert!(tabs.close_for_active_tab());
    assert!(tabs.active().is_none());
    let tb_cfr = tabs.effective_video_timebase(25.0);
    let inserted_cfr =
        insert_time_from_video(&mut session, &tb_cfr, 24, false).expect("insert cfr");
    assert_eq!(inserted_cfr, 940);
}

// parity: ShellTest::insertTimesFromTheVideo
#[gpui::test]
fn insert_times_from_the_video(cx: &mut TestAppContext) {
    cx.update(setup_env);
    let mut session = load_session(
        "[Script Info]\nScriptType: v4.00+\n\n\
         [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         Dialogue: 0,0:00:00.00,0:00:00.50,Default,,0,0,0,,a\n",
    );
    let empty_tb = VideoTimebase::default();
    assert!(insert_time_from_video(&mut session, &empty_tb, 0, false).is_err());

    let source = Arc::new(DummyVideoFrameSource::with_meta(VideoSourceMeta {
        fps: 25.0,
        frame_count: 100,
        ..VideoSourceMeta::dummy(320, 240)
    }));
    let (panel, vcx) = cx.add_window_view(|_window, cx| {
        let i18n = cx.global::<I18nHandle>().0.clone();
        let mut v = VideoPanelView::new(i18n, cx);
        v.set_frame_source(Some(Arc::clone(&source) as _), cx);
        v
    });
    vcx.update(|_window, cx| {
        panel.update(cx, |v, cx| v.seek_to_frame(24, cx));
        assert_eq!(panel.read(cx).current_frame(), 24);
    });

    let cfr = VideoTimebase::new((0..100).map(|f| f * 40).collect(), 25.0);
    let steps = session.history_size();
    insert_time_from_video(&mut session, &cfr, 24, false).expect("insert start");
    assert_eq!(
        session
            .document()
            .lines()
            .next()
            .unwrap()
            .start
            .value
            .microseconds(),
        940_000
    );
    assert_eq!(session.history_size(), steps + 1);
    assert_eq!(
        session.step_name(session.history_cursor()),
        Some(b"Setting start time".as_slice())
    );
}

// parity: ShellTest::centerTimesWithinFramesKeepsEachFrame
#[gpui::test]
fn center_times_within_frames_keeps_each_frame(_cx: &mut TestAppContext) {
    let mut session = load_session(
        "[Script Info]\nScriptType: v4.00+\n\n\
         [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         Dialogue: 0,0:00:00.41,0:00:01.20,Default,,0,0,0,,a\n\
         Dialogue: 0,0:00:01.53,0:00:01.91,Default,,0,0,0,,b\n",
    );
    let empty_tb = ToolsTimebase::default();
    assert!(center_selected_times_in_frames(&mut session, &empty_tb).is_err());

    let tb = ToolsTimebase::new((0..100).map(|f| f * 40).collect(), 25.0);
    let frame_pair = |s: &DocumentSession, idx: usize| {
        let l = s.document().lines().nth(idx).unwrap();
        (
            tb.frame_at((l.start.value.microseconds() / 1_000) as i32),
            tb.frame_at((l.end.value.microseconds() / 1_000) as i32),
        )
    };
    let ms_pair = |s: &DocumentSession, idx: usize| {
        let l = s.document().lines().nth(idx).unwrap();
        (
            l.start.value.microseconds() / 1_000,
            l.end.value.microseconds() / 1_000,
        )
    };

    let before_frames = frame_pair(&session, 0);
    let expected = (
        i64::from(centered_time(&tb, 410)),
        i64::from(centered_time(&tb, 1200)),
    );
    assert_ne!(expected, (410, 1200));

    center_selected_times_in_frames(&mut session, &tb).expect("center");
    assert_eq!(ms_pair(&session, 0), expected);
    assert_eq!(frame_pair(&session, 0), before_frames);
    assert_eq!(ms_pair(&session, 1), (1530, 1910));
    assert_eq!(
        session.step_name(session.history_cursor()),
        Some(b"Centring times".as_slice())
    );

    assert!(session.undo());
    assert_eq!(ms_pair(&session, 0), (410, 1200));
}
