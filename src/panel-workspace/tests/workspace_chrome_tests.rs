use std::sync::{
    Arc, Mutex,
    atomic::{AtomicI64, Ordering},
};

use gpui::{AppContext as _, BorrowAppContext as _};
use hikari_dock::{ENVELOPE_SCHEMA_VERSION, WorkspaceEnvelope};
use hikari_i18n::{I18n, Pseudo};
use hikari_panel_workspace::{
    LogController, LogPanelRegistration, LogPanelView, LogSeverity, PANEL_LOG, PRESET_EDITING,
    PRESET_TIMING, PRESET_TRANSLATION, PRESET_TYPESETTING, PanelPlacementState,
    SessionTabLayoutRecord, TabLayoutSessionController, TabLayoutsBar, UserGuideController,
    dialog_help_button, user_guide_menu_action,
};
use hikari_shell::{
    AspectPair, GUIDE_HOME_URL, GuideSurface, I18nEntity, PanelRegistration, SourceGeometry,
    StatusBarController, StatusBarField, StatusBarInputs, StatusBarProgress, UserGuideRouter,
    assert_pseudo_localized, guide_links, guide_url, has_guide_page, install_shell_globals,
    source_aspect,
};
use serde_json::json;

fn en_i18n() -> I18n {
    I18n::bundled()
}

fn ass_doc_inputs(width: i32, height: i32, key: usize) -> StatusBarInputs {
    StatusBarInputs {
        document: true,
        document_key: key,
        ass: true,
        script_width: width,
        script_height: height,
        ..StatusBarInputs::default()
    }
}

fn with_video(mut input: StatusBarInputs) -> StatusBarInputs {
    input.video = true;
    input.client_width = 480;
    input.frame_width = 320;
    input.frame_height = 240;
    input.zoom_percent = 1.0;
    input.duration_ms = 1960;
    input.fps = 24000.0 / 1001.0;
    input.aspect = AspectPair {
        width: 4,
        height: 3,
    };
    input.video_path = "/media/episode 01.mkv".to_owned();
    input
}

// parity: StatusBarTests::withoutMediaOnlyTheSubtitlesResolutionShows
#[test]
fn without_media_only_the_subtitles_resolution_shows() {
    let empty = StatusBarController::fields_for(&StatusBarInputs::default());
    assert!(empty.text.iter().all(String::is_empty));

    let ass = StatusBarController::fields_for(&ass_doc_inputs(640, 480, 1));
    assert_eq!(
        ass.get(StatusBarField::SubtitlesResolution),
        "640 \u{00D7} 480"
    );
    for (idx, field) in ass.text.iter().enumerate() {
        if idx != StatusBarField::SubtitlesResolution as usize {
            assert!(field.is_empty(), "field {idx} should be empty");
        }
    }

    let mut srt = ass_doc_inputs(640, 480, 1);
    srt.ass = false;
    assert!(
        StatusBarController::fields_for(&srt)
            .text
            .iter()
            .all(String::is_empty)
    );
}

// parity: StatusBarTests::withMediaEveryVideoFieldShows
#[test]
fn with_media_every_video_field_shows() {
    let f = StatusBarController::fields_for(&with_video(ass_doc_inputs(1280, 720, 1)));
    assert_eq!(f.get(StatusBarField::HelpText), "");
    assert_eq!(f.get(StatusBarField::VideoScale), "150");
    assert_eq!(f.get(StatusBarField::VideoZoom), "100");
    assert_eq!(f.get(StatusBarField::VideoDuration), "00:00:01,960");
    assert_eq!(f.get(StatusBarField::FramesPerSecond), "23.976");
    assert_eq!(f.get(StatusBarField::VideoResolution), "320 \u{00D7} 240");
    assert_eq!(f.get(StatusBarField::AspectRatio), "4 : 3");
    assert_eq!(
        f.get(StatusBarField::SubtitlesResolution),
        "1280 \u{00D7} 720"
    );
    assert_eq!(f.get(StatusBarField::VideoName), "episode 01.mkv");

    let bare = StatusBarController::fields_for(&with_video(StatusBarInputs::default()));
    assert_eq!(bare.get(StatusBarField::SubtitlesResolution), "");
    assert_eq!(bare.get(StatusBarField::VideoName), "episode 01.mkv");
}

// parity: StatusBarTests::valuesCarryNoUnits
#[test]
fn values_carry_no_units() {
    let mut input = with_video(ass_doc_inputs(1280, 720, 1));
    input.client_width = 333;
    input.zoom_percent = 2.4999;
    let f = StatusBarController::fields_for(&input);
    assert_eq!(f.get(StatusBarField::VideoScale), "104");
    assert_eq!(f.get(StatusBarField::VideoZoom), "249");

    input.fps = 25.0;
    assert_eq!(
        StatusBarController::fields_for(&input).get(StatusBarField::FramesPerSecond),
        "25"
    );
    input.fps = 29.97;
    assert_eq!(
        StatusBarController::fields_for(&input).get(StatusBarField::FramesPerSecond),
        "29.97"
    );
    input.fps = 0.0;
    assert_eq!(
        StatusBarController::fields_for(&input).get(StatusBarField::FramesPerSecond),
        "0"
    );

    input.duration_ms = 5_025_678;
    assert_eq!(
        StatusBarController::fields_for(&input).get(StatusBarField::VideoDuration),
        "01:23:45,678"
    );

    input.frame_width = 0;
    let f = StatusBarController::fields_for(&input);
    assert_eq!(f.get(StatusBarField::VideoScale), "");
    assert_eq!(f.get(StatusBarField::VideoZoom), "");
    assert_eq!(f.get(StatusBarField::VideoResolution), "");
    assert_eq!(f.get(StatusBarField::VideoDuration), "01:23:45,678");
}

// parity: StatusBarTests::theAspectRatioIsLegacysReducedPair
#[test]
fn the_aspect_ratio_is_legacys_reduced_pair() {
    assert_eq!(
        source_aspect(SourceGeometry {
            width: 320,
            height: 240,
            sar_num: 0,
            sar_den: 1,
        }),
        AspectPair {
            width: 4,
            height: 3,
        }
    );
    assert_eq!(
        source_aspect(SourceGeometry {
            width: 1920,
            height: 1080,
            sar_num: 1,
            sar_den: 1,
        }),
        AspectPair {
            width: 16,
            height: 9,
        }
    );
    assert_eq!(
        source_aspect(SourceGeometry {
            width: 320,
            height: 240,
            sar_num: 32,
            sar_den: 27,
        }),
        AspectPair {
            width: 379,
            height: 240,
        }
    );
    assert_eq!(
        source_aspect(SourceGeometry {
            width: 720,
            height: 480,
            sar_num: 8,
            sar_den: 9,
        }),
        AspectPair {
            width: 4,
            height: 3,
        }
    );
    assert_eq!(
        source_aspect(SourceGeometry::default()),
        AspectPair {
            width: 0,
            height: 0,
        }
    );
}

// parity: StatusBarTests::theResolutionWarningFollowsLegacysSetters
#[test]
fn the_resolution_warning_follows_legacys_setters() {
    let none = StatusBarInputs::default();
    let ass = ass_doc_inputs(1280, 720, 1);
    let ass_video = with_video(ass.clone());
    assert!(!StatusBarController::next_mismatch(&none, &ass, false));
    assert!(StatusBarController::next_mismatch(&ass, &ass_video, false));

    let matching = with_video(ass_doc_inputs(320, 240, 1));
    assert!(!StatusBarController::next_mismatch(
        &ass_doc_inputs(320, 240, 1),
        &matching,
        true
    ));
    assert!(!StatusBarController::next_mismatch(
        &ass_video, &matching, true
    ));
    assert!(StatusBarController::next_mismatch(
        &matching, &ass_video, false
    ));
    assert!(StatusBarController::next_mismatch(
        &ass_video, &ass_video, true
    ));
    assert!(!StatusBarController::next_mismatch(
        &ass_video, &ass_video, false
    ));

    let mut zoomed = ass_video.clone();
    zoomed.client_width = 900;
    zoomed.zoom_percent = 2.0;
    assert!(StatusBarController::next_mismatch(
        &ass_video, &zoomed, true
    ));

    let mut srt = ass.clone();
    srt.ass = false;
    let srt_video = with_video(srt);
    assert!(StatusBarController::next_mismatch(
        &ass_doc_inputs(1280, 720, 1),
        &srt_video,
        false
    ));
    let mut other = srt_video.clone();
    other.document_key = 2;
    assert!(!StatusBarController::next_mismatch(
        &srt_video, &other, true
    ));

    let mut converted = srt_video.clone();
    converted.ass = true;
    assert!(StatusBarController::next_mismatch(
        &srt_video, &converted, true
    ));

    let converted_matching = with_video(ass_doc_inputs(320, 240, 1));
    let mut srt_matching_video = converted_matching.clone();
    srt_matching_video.ass = false;
    assert!(!StatusBarController::next_mismatch(
        &srt_matching_video,
        &converted_matching,
        true
    ));

    let mut second_ass = ass_video.clone();
    second_ass.document_key = 2;
    assert!(StatusBarController::next_mismatch(
        &srt_video,
        &second_ass,
        false
    ));
    assert!(!StatusBarController::next_mismatch(&ass_video, &ass, true));

    let mut next_video = matching.clone();
    next_video.video_path = "/media/episode 02.mkv".to_owned();
    assert!(!StatusBarController::next_mismatch(
        &ass_video,
        &next_video,
        true
    ));
    assert!(!StatusBarController::next_mismatch(
        &none,
        &with_video(StatusBarInputs::default()),
        false
    ));
}

// parity: StatusBarTests::tooltipsNameWhatEachFieldShows
#[test]
fn tooltips_name_what_each_field_shows() {
    let i18n = en_i18n();
    let plain = StatusBarController::tooltips_for(&i18n, "");
    assert_eq!(
        plain,
        [
            "",
            "",
            "Video zoom",
            "Video duration",
            "Frames per second",
            "",
            "",
            "Subtitles resolution",
            "Video file name",
        ]
    );
    let with_tc = StatusBarController::tooltips_for(&i18n, "/media/tc/ep 01.txt");
    assert_eq!(
        with_tc[StatusBarField::FramesPerSecond as usize],
        "Frames per second, average of the timecodes file ep 01.txt"
    );
}

// parity: StatusBarTests::progressShowsInTheFirstField
#[test]
fn progress_shows_in_the_first_field() {
    let i18n = en_i18n();
    let now = Arc::new(AtomicI64::new(1000));
    let clock = Arc::clone(&now);
    let mut progress = StatusBarProgress::new(Arc::new(move || clock.load(Ordering::Relaxed)));

    progress.start("Loading external fonts", &i18n);
    assert_eq!(
        progress.status_text(),
        "Loading external fonts 0%. Time elapsed: 0:00:00.00"
    );
    now.fetch_add(61_239, Ordering::Relaxed);
    progress.set_progress(42, &i18n);
    assert_eq!(
        progress.status_text(),
        "Loading external fonts 42%. Time elapsed: 0:01:01.23"
    );
    progress.end();
    assert_eq!(progress.status_text(), "");
    assert_eq!(progress.change_count(), 3);

    progress.set_status_text("Autosave");
    progress.start("", &i18n);
    assert_eq!(progress.status_text(), "Autosave");
    now.fetch_add(5, Ordering::Relaxed);
    progress.set_progress(7, &i18n);
    assert_eq!(
        progress.status_text(),
        "Loading external fonts 7%. Time elapsed: 0:00:00.00"
    );
}

// parity: LogControllerTests::messagesAreStampedAndOnlyNoticesAskForAToast
#[test]
fn messages_are_stamped_and_only_notices_ask_for_a_toast() {
    let mut log = LogController::new();
    log.set_clock(Arc::new(|| "12:34:56".to_owned()));
    log.set_notice_listener_connected(true);

    log.log("quiet", LogSeverity::Info, "");
    assert_eq!(log.notices().len(), 0);
    assert_eq!(log.history(), "12:34:56 quiet\n");

    let noticed = log
        .notice(
            LogSeverity::Error,
            "Open subtitles",
            "Cannot open file",
            "not UTF-8\nline 48",
            0,
        )
        .expect("connected listener receives notice");
    assert_eq!(log.notices().len(), 1);
    assert_eq!(noticed.id, 2);
    assert_eq!(noticed.severity, LogSeverity::Error);
    assert_eq!(noticed.title, "Open subtitles");
    assert_eq!(noticed.details, "not UTF-8\nline 48");
    assert_eq!(log.last_message(), "Cannot open file");
    assert_eq!(
        log.history(),
        "12:34:56 quiet\n12:34:56 Open subtitles: Cannot open file\n    not UTF-8\n    line 48\n"
    );
    assert_eq!(log.info_count(), 1);
    assert_eq!(log.error_count(), 1);
    assert_eq!(log.shown_row_count(), 2);
}

// parity: LogControllerTests::thePanelKeepsTheLastTenThousandRows
#[test]
fn the_panel_keeps_the_last_ten_thousand_rows() {
    let mut log = LogController::new();
    log.set_clock(Arc::new(|| "12:34:56".to_owned()));
    for i in 1..=10_005 {
        let sev = if i % 2 != 0 {
            LogSeverity::Info
        } else {
            LogSeverity::Warning
        };
        log.log(i.to_string(), sev, "");
    }
    assert_eq!(log.shown_row_count(), 10_000);
    let shown = log.shown_entries();
    assert_eq!(shown.first().unwrap().text, "6");
    assert_eq!(shown.last().unwrap().text, "10005");
    assert!(log.history().starts_with("12:34:56 6\n12:34:56 7\n"));
    assert_eq!(log.info_count(), 5_000);
    assert_eq!(log.warning_count(), 5_000);

    log.set_notice_listener_connected(true);
    let n = log
        .notice(LogSeverity::Error, "Save", "not saved", "", 0)
        .unwrap();
    assert_eq!(n.id, 10_006);
    assert_eq!(log.shown_row_count(), 10_000);
    assert_eq!(log.error_count(), 1);
    log.reveal(10_006);
    assert_eq!(log.row_of(10_006), Some(9_999));
    log.reveal(3);
    assert_eq!(log.row_of(3), None);
}

// parity: LogControllerTests::theEntriesFilterBySeverityAndText
#[test]
fn the_entries_filter_by_severity_and_text() {
    let mut log = LogController::new();
    log.notice(LogSeverity::Info, "Hotkeys", "removed", "", 0);
    log.notice(LogSeverity::Warning, "Hotkeys", "invalid", "", 0);
    log.notice(LogSeverity::Error, "Save", "not saved", "disk full", 0);

    log.set_show_info(false);
    fn texts(l: &LogController) -> Vec<&str> {
        l.shown_entries()
            .into_iter()
            .map(|e| e.text.as_str())
            .collect()
    }
    assert_eq!(texts(&log), vec!["invalid", "not saved"]);

    log.set_filter_text("DISK");
    assert_eq!(texts(&log), vec!["not saved"]);

    log.set_filter_text("hotkeys");
    assert_eq!(texts(&log), vec!["invalid"]);
    assert_eq!(log.shown_text().matches('\n').count(), 1);

    log.notice(LogSeverity::Warning, "Hotkeys", "again", "", 0);
    assert_eq!(texts(&log), vec!["invalid", "again"]);
}

// parity: LogControllerTests::detailsMarksItsEntryWhateverTheFilters
#[test]
fn details_marks_its_entry_whatever_the_filters() {
    let mut log = LogController::new();
    log.notice(
        LogSeverity::Info,
        "Delete unused styles",
        "2 deleted",
        "",
        0,
    );
    log.notice(LogSeverity::Warning, "Hotkeys", "invalid", "", 0);

    log.set_show_info(false);
    log.set_filter_text("hotkeys");
    log.reveal(1);
    assert_eq!(log.reveal_count(), 1);
    assert_eq!(log.marked(), 1);
    assert!(log.show_info());
    assert_eq!(log.filter_text(), "");
    assert_eq!(log.row_of(1), Some(0));

    log.reveal(0);
    assert_eq!(log.marked(), 0);
    assert_eq!(log.reveal_count(), 2);
}

// parity: LogControllerTests::noticesBeforeTheToastsAreGivenAgain
#[test]
fn notices_before_the_toasts_are_given_again() {
    let mut log = LogController::new();
    for i in 1..=12 {
        log.notice(
            LogSeverity::Warning,
            "Hotkeys",
            format!("retired {i}"),
            "",
            0,
        );
    }
    log.set_notice_listener_connected(true);
    log.notice(LogSeverity::Info, "Hotkeys", "connected", "", 0);
    assert_eq!(log.notices().len(), 1);

    let replayed = log.replay_notices();
    assert_eq!(replayed.len(), 10);
    assert_eq!(log.notices().len(), 11);
    assert_eq!(log.notices()[1].id, 3);
    assert_eq!(log.notices()[1].text, "retired 3");
    assert_eq!(log.notices()[10].text, "retired 12");

    assert!(log.replay_notices().is_empty());
    assert_eq!(log.notices().len(), 11);
    assert_eq!(log.warning_count(), 12);
}

// parity: LogControllerTests::messagesFromOtherThreadsArePublishedHere
#[test]
fn messages_from_other_threads_are_published_here() {
    let mut log = LogController::new();
    log.set_notice_listener_connected(true);
    let sender = log.sender();
    let handle = std::thread::spawn(move || {
        sender.log("from a worker", LogSeverity::Info, "");
        sender.notice(LogSeverity::Warning, "Audio", "noticed by a worker", "", 0);
    });
    handle.join().unwrap();

    assert_eq!(log.drain_queued(), 2);
    assert_eq!(log.notices().len(), 1);
    assert_eq!(log.last_message(), "noticed by a worker");
    assert_eq!(log.shown_row_count(), 2);
}

// parity: UserGuideTests::theTableNamesRealSurfaces
#[test]
fn the_table_names_real_surfaces() {
    let links = guide_links();
    assert!(!links.is_empty());
    let mut seen = std::collections::HashSet::new();
    for link in links {
        assert!(
            seen.insert((link.kind, link.id)),
            "duplicate guide link {:?} {}",
            link.kind,
            link.id
        );
        assert!(link.path.starts_with("/en/docs/"));
    }
    assert!(has_guide_page(GuideSurface::Panel, "Grid"));
    assert!(has_guide_page(GuideSurface::Panel, "Log"));
    assert!(has_guide_page(GuideSurface::Panel, "Spellchecker.grammar"));
    assert!(has_guide_page(GuideSurface::Window, "settings"));
    assert!(!has_guide_page(GuideSurface::Window, "about"));
}

// parity: UserGuideTests::homeOpensTheGuidesHome
#[test]
fn home_opens_the_guides_home() {
    hikari_test_support::run_headless(|session| async move {
        let opened = Arc::new(Mutex::new(Vec::<String>::new()));
        let opened_cb = Arc::clone(&opened);
        session.update(|cx| {
            install_shell_globals(cx);
            cx.update_global::<UserGuideRouter, _>(|r, _| {
                r.set_opener(Arc::new(move |url| {
                    opened_cb.lock().unwrap().push(url.to_owned());
                }));
                r.set_focused_panel(None);
            });
            let url = UserGuideController::trigger_focused_panel_f1(cx);
            assert_eq!(url, GUIDE_HOME_URL);
        });
        assert_eq!(opened.lock().unwrap().as_slice(), &[GUIDE_HOME_URL]);
        Ok(())
    })
    .unwrap();
}

// parity: UserGuideTests::f1OnEachPanelOpensItsPage
#[test]
fn f1_on_each_panel_opens_its_page() {
    hikari_test_support::run_headless(|session| async move {
        let opened = Arc::new(Mutex::new(Vec::<String>::new()));
        let opened_cb = Arc::clone(&opened);
        let panels: Vec<&'static str> = guide_links()
            .iter()
            .filter(|l| l.kind == GuideSurface::Panel && !l.id.contains('.'))
            .map(|l| l.id)
            .collect();
        assert!(panels.len() >= 20);

        session.update(|cx| {
            install_shell_globals(cx);
            cx.update_global::<UserGuideRouter, _>(|r, _| {
                r.set_opener(Arc::new(move |url| {
                    opened_cb.lock().unwrap().push(url.to_owned());
                }));
            });
            for &panel in &panels {
                cx.update_global::<UserGuideRouter, _>(|r, _| {
                    r.set_focused_panel(Some(panel.to_owned()));
                });
                let url = UserGuideController::trigger_focused_panel_f1(cx);
                assert_eq!(url, guide_url(GuideSurface::Panel, panel));
            }
        });
        assert_eq!(opened.lock().unwrap().len(), panels.len());
        Ok(())
    })
    .unwrap();
}

// parity: UserGuideTests::f1InTheGrammarModeOpensItsPage
#[test]
fn f1_in_the_grammar_mode_opens_its_page() {
    hikari_test_support::run_headless(|session| async move {
        let opened = Arc::new(Mutex::new(Vec::<String>::new()));
        let opened_cb = Arc::clone(&opened);
        session.update(|cx| {
            install_shell_globals(cx);
            cx.update_global::<UserGuideRouter, _>(|r, _| {
                r.set_opener(Arc::new(move |url| {
                    opened_cb.lock().unwrap().push(url.to_owned());
                }));
                r.set_focused_panel_with_submode("Spellchecker", Some("grammar".to_owned()));
            });
            assert_eq!(
                UserGuideController::trigger_focused_panel_f1(cx),
                "https://hikarisub.org/en/docs/checking/grammar"
            );
            cx.update_global::<UserGuideRouter, _>(|r, _| {
                r.set_focused_panel_with_submode("Spellchecker", Some("spelling".to_owned()));
            });
            assert_eq!(
                UserGuideController::trigger_focused_panel_f1(cx),
                guide_url(GuideSurface::Panel, "Spellchecker")
            );
        });
        assert_eq!(opened.lock().unwrap().len(), 2);
        Ok(())
    })
    .unwrap();
}

// parity: UserGuideTests::theMenuItemOpensTheFocusedPanelsPage
#[test]
fn the_menu_item_opens_the_focused_panels_page() {
    hikari_test_support::run_headless(|session| async move {
        let i18n = en_i18n();
        let action = user_guide_menu_action(&i18n);
        assert_eq!(action.label, "User &guide");

        let opened = Arc::new(Mutex::new(Vec::<String>::new()));
        let opened_cb = Arc::clone(&opened);
        session.update(|cx| {
            install_shell_globals(cx);
            cx.update_global::<UserGuideRouter, _>(|r, _| {
                r.set_opener(Arc::new(move |url| {
                    opened_cb.lock().unwrap().push(url.to_owned());
                }));
                r.set_focused_panel(Some("Grid".to_owned()));
            });
            let url = UserGuideController::trigger_menu_action(cx);
            assert_eq!(url, guide_url(GuideSurface::Panel, "Grid"));
        });
        assert_eq!(
            opened.lock().unwrap().as_slice(),
            &[guide_url(GuideSurface::Panel, "Grid")]
        );
        Ok(())
    })
    .unwrap();
}

// parity: UserGuideTests::windowsOpenTheirPage
#[test]
fn windows_open_their_page() {
    hikari_test_support::run_headless(|session| async move {
        let i18n = en_i18n();
        let opened = Arc::new(Mutex::new(Vec::<String>::new()));
        let opened_cb = Arc::clone(&opened);
        session.update(|cx| {
            install_shell_globals(cx);
            cx.update_global::<UserGuideRouter, _>(|r, _| {
                r.set_opener(Arc::new(move |url| {
                    opened_cb.lock().unwrap().push(url.to_owned());
                }));
            });

            let settings = UserGuideController::for_dialog(&i18n, "settings", true);
            let btn = settings.help_button();
            assert!(btn.visible);
            assert_eq!(btn.text.as_ref(), "Help");
            assert_eq!(btn.icon_role, "help");
            assert!(!btn.focusable);
            assert_eq!(
                settings.trigger_window_f1(cx),
                guide_url(GuideSurface::Window, "settings")
            );
            assert_eq!(
                settings.trigger_help_click(cx).as_deref(),
                Some(guide_url(GuideSurface::Window, "settings").as_str())
            );

            let hidden_bar = dialog_help_button(&i18n, "settings", false);
            assert!(!hidden_bar.visible);

            let about = UserGuideController::for_dialog(&i18n, "about", true);
            assert!(!about.help_button().visible);
            assert!(about.trigger_help_click(cx).is_none());
            assert_eq!(about.trigger_window_f1(cx), GUIDE_HOME_URL);
            assert_eq!(
                guide_url(GuideSurface::Window, "perspectiveTracking"),
                "https://hikarisub.org/en/docs/typesetting/perspective#perspective-tracking"
            );
            assert_eq!(
                guide_url(GuideSurface::Window, "motionData"),
                "https://hikarisub.org/en/docs/typesetting/motion-tracking#applying-motion-data"
            );
            assert_eq!(
                guide_url(GuideSurface::Window, "extendTracking"),
                "https://hikarisub.org/en/docs/typesetting/motion-tracking#extending-tracked-lines"
            );
        });
        assert_eq!(opened.lock().unwrap().len(), 3);
        Ok(())
    })
    .unwrap();
}

// parity: TabLayoutsTest::openingAPanelTwiceInARowLandsItOnce
#[test]
fn opening_a_panel_twice_in_a_row_lands_it_once() {
    let dir = std::env::temp_dir().join("hikari-tab-layouts-open-once");
    let mut ctrl = TabLayoutSessionController::new(dir.join("layout.json"));
    ctrl.apply_preset(PRESET_EDITING);
    assert_eq!(ctrl.active_preset(), PRESET_EDITING);
    assert!(!ctrl.active_state().has_place("Search"));

    assert!(ctrl.open_panel_once("Search"));
    assert!(!ctrl.open_panel_once("Search"));
    assert!(ctrl.active_state().is_open("Search"));
    assert!(!ctrl.active_state().is_floating("Search"));
    assert_eq!(ctrl.active_state().dock_right_of_grid(), Some("Search"));
    assert_eq!(ctrl.active_state().tab_count("Search"), 1);
    assert_eq!(ctrl.active_state().floating.len(), 0);
}

// parity: TabLayoutsTest::aMultiFileOpenKeepsTheReusedTabsArrangement
#[test]
fn a_multi_file_open_keeps_the_reused_tabs_arrangement() {
    let dir = std::env::temp_dir().join("hikari-tab-layouts-multifile");
    let mut ctrl = TabLayoutSessionController::new(dir.join("layout.json"));
    ctrl.active_state_mut().set_floating("Audio", true);

    ctrl.open_dropped_files(&[("a.ass".to_owned(), false), ("b.ass".to_owned(), true)]);
    assert_eq!(ctrl.tab_count(), 2);
    assert_eq!(ctrl.active_index(), 1);
    assert_eq!(ctrl.active_preset(), PRESET_TRANSLATION);

    let session = ctrl.snapshot_session(false);
    assert_eq!(session.tabs.len(), 2);
    assert_eq!(session.tabs[0].preset, PRESET_EDITING);
    assert_eq!(session.tabs[0].floating_count, 1);

    assert!(ctrl.select_tab(0));
    assert_eq!(ctrl.active_preset(), PRESET_EDITING);
    assert!(ctrl.active_state().is_open("Audio"));
    assert!(ctrl.active_state().is_floating("Audio"));
}

// parity: TabLayoutsTest::theSessionKeepsEachTabsArrangement
#[test]
fn the_session_keeps_each_tabs_arrangement() {
    let i18n = en_i18n();
    let dir = std::env::temp_dir().join("hikari-tab-layouts-session");
    let mut ctrl = TabLayoutSessionController::new(dir.join("layout.json"));
    ctrl.open_dropped_files(&[("a.ass".to_owned(), false)]);
    ctrl.active_state_mut().set_floating("Audio", true);

    ctrl.add_tab("b.ass", false);
    ctrl.apply_preset(PRESET_TIMING);
    assert!(!ctrl.active_state().is_open("Video"));
    ctrl.active_state_mut().set_floating("Audio", false);

    let saved = ctrl.snapshot_session(false);
    assert_eq!(saved.tabs.len(), 2);
    assert_eq!(saved.tabs[0].preset, PRESET_EDITING);
    assert_eq!(saved.tabs[0].floating_count, 1);
    assert_eq!(saved.tabs[1].preset, PRESET_TIMING);
    assert!(!saved.tabs[1].layout_json.is_empty());

    let mut restarted = TabLayoutSessionController::new(dir.join("layout.json"));
    let reports = restarted.load_session(&saved, &i18n);
    assert_eq!(reports.len(), 2);
    assert!(reports.iter().all(|r| r.restored));
    assert_eq!(restarted.tab_count(), 2);
    assert_eq!(restarted.active_index(), 1);
    assert_eq!(restarted.active_preset(), PRESET_TIMING);
    assert!(!restarted.active_state().is_open("Video"));
    assert!(!restarted.active_state().is_floating("Audio"));

    assert!(restarted.select_tab(0));
    assert_eq!(restarted.active_preset(), PRESET_EDITING);
    assert!(restarted.active_state().is_open("Video"));
    assert!(restarted.active_state().is_floating("Audio"));
    assert!(restarted.notice().is_empty());
}

// parity: TabLayoutsTest::theClosingSessionNamesTheArrangementShown
#[test]
fn the_closing_session_names_the_arrangement_shown() {
    let dir = std::env::temp_dir().join("hikari-tab-layouts-closing");
    let mut ctrl = TabLayoutSessionController::new(dir.join("layout.json"));
    ctrl.open_dropped_files(&[("c.ass".to_owned(), false)]);
    ctrl.active_state_mut().set_floating("Audio", true);
    let closed_shown = ctrl.active_state().closed_panels().len();
    assert!(closed_shown < 19);

    let snap = ctrl.close_window_and_snapshot();
    assert!(snap.closed);
    assert_eq!(snap.tabs.len(), 1);
    assert_eq!(snap.tabs[0].floating_count, 1);
    assert_eq!(snap.tabs[0].closed_panels.len(), closed_shown);
    let repeat = ctrl.snapshot_session(true);
    assert_eq!(repeat.tabs[0].closed_panels.len(), closed_shown);
}

// parity: TabLayoutsTest::anUnusableTabArrangementShowsEditing
#[test]
fn an_unusable_tab_arrangement_shows_editing() {
    let i18n = en_i18n();
    let base = std::env::temp_dir().join("hikari-tab-layouts-unusable");
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();

    let mut first_state = PanelPlacementState::preset(PRESET_EDITING);
    first_state.close("Video");
    first_state.set_floating("Audio", true);
    let first_json = first_state
        .to_envelope(PRESET_EDITING)
        .to_compact_json()
        .unwrap();

    let valid_refused = PanelPlacementState::preset(PRESET_TYPESETTING)
        .to_envelope(PRESET_TYPESETTING)
        .to_compact_json()
        .unwrap();

    let newer_json = json!({
        "schema": ENVELOPE_SCHEMA_VERSION + 6,
        "preset": PRESET_TYPESETTING
    })
    .to_string();

    let spy_json = json!({
        "schema": ENVELOPE_SCHEMA_VERSION,
        "preset": PRESET_TYPESETTING,
        "panels": ["Spy"]
    })
    .to_string();

    let cases: [(&str, &str, &str, bool); 4] = [
        (
            "{\"schema\": 1, \"payl",
            "not a layout file",
            "b.ass",
            false,
        ),
        (&newer_json, "newer version", "b.ass", false),
        (&spy_json, "Spy", "b.ass", false),
        (&valid_refused, "could not restore", "this tab", true),
    ];

    for (idx, (bad_layout, expected_reason, expected_named, refuse_engine)) in
        cases.into_iter().enumerate()
    {
        let layout_file = base.join(format!("case-{idx}-layout.json"));
        let mut ctrl = TabLayoutSessionController::new(&layout_file);
        if refuse_engine {
            ctrl.set_engine_refuse_predicate(Box::new(|env: &WorkspaceEnvelope| {
                env.preset == PRESET_TYPESETTING
            }));
        }
        let session = hikari_panel_workspace::tab_layouts::SavedSessionLayouts {
            closed: false,
            active_index: 1,
            tabs: vec![
                SessionTabLayoutRecord {
                    path: "a.ass".to_owned(),
                    preset: PRESET_EDITING.to_owned(),
                    layout_json: first_json.clone(),
                    floating_count: 1,
                    closed_panels: Vec::new(),
                },
                SessionTabLayoutRecord {
                    path: "b.ass".to_owned(),
                    preset: PRESET_TYPESETTING.to_owned(),
                    layout_json: bad_layout.to_owned(),
                    floating_count: 0,
                    closed_panels: Vec::new(),
                },
            ],
        };
        let reports = ctrl.load_session(&session, &i18n);
        assert!(reports[0].restored);
        assert!(!reports[1].restored);
        assert_eq!(ctrl.active_index(), 1);
        assert_eq!(ctrl.active_preset(), PRESET_EDITING);

        let notice = ctrl.notice();
        assert!(
            notice.contains(expected_reason) && notice.contains(expected_named),
            "case {idx} notice: {notice}"
        );
        assert!(
            notice.contains(".tab.unrestored"),
            "case {idx} backup path missing: {notice}"
        );
        let backup = reports[1].backup_path.as_ref().unwrap();
        assert_eq!(std::fs::read_to_string(backup).unwrap(), bad_layout);

        for panel in ["Video", "Audio", "Editor", "Grid"] {
            assert!(ctrl.active_state().is_open(panel), "panel {panel} open");
            assert!(
                !ctrl.active_state().is_floating(panel),
                "panel {panel} docked"
            );
        }

        let written = ctrl.snapshot_session(false);
        assert_eq!(written.tabs.len(), 2);
        assert_eq!(written.tabs[1].preset, PRESET_EDITING);

        assert!(ctrl.select_tab(0));
        assert!(!ctrl.active_state().is_open("Video"));
        assert!(ctrl.active_state().is_floating("Audio"));
        assert!(ctrl.active_state().is_open("Editor"));
    }

    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn log_panel_registration_and_tab_layouts_bar_smoke() {
    hikari_test_support::run_headless(|session| async move {
        let i18n = en_i18n();
        let reg = LogPanelRegistration;
        assert_eq!(reg.descriptor().name.as_ref(), PANEL_LOG);
        assert_eq!(reg.descriptor().title_ftl.as_ref(), "main-window-log");

        let bar = TabLayoutsBar::new(&i18n, PRESET_EDITING, "");
        assert_eq!(bar.preset_label(), "Layout: Editing");
        assert!(bar.notice().is_empty());

        session.update(|cx| {
            install_shell_globals(cx);
            let panel = cx.new(|cx| LogPanelView::new(None, cx));
            panel.update(cx, |view, cx| {
                view.controller_mut().log("hello", LogSeverity::Info, "");
                assert_eq!(view.controller().last_message(), "hello");
                let sender = view.controller().sender();
                sender.log("queued", LogSeverity::Warning, "bg");
                assert_eq!(view.drain_queued(cx), 1);
                assert_eq!(view.controller().last_message(), "queued");
            });
        });
        Ok(())
    })
    .unwrap();
}

#[test]
fn log_panel_updates_title_and_empty_state_live_on_locale_change() {
    hikari_test_support::run_headless_no_gpu(|session| async move {
        let (i18n, panel) = session.update(|cx| {
            install_shell_globals(cx);
            let i18n = cx.new(|_| I18nEntity::bundled());
            let panel = cx.new(|cx| LogPanelView::new(Some(i18n.clone()), cx));
            (i18n, panel)
        });

        session.update(|cx| {
            assert_eq!(panel.read(cx).title_text().as_ref(), "Log");
            assert_eq!(
                panel.read(cx).empty_title_text().as_ref(),
                "Nothing logged yet"
            );

            assert!(i18n.update(cx, |entity, cx| entity.set_language("pl", cx)));
        });

        session.update(|cx| {
            assert_eq!(
                panel.read(cx).title_text().as_ref(),
                i18n.read(cx).get("main-window-log").as_ref()
            );
            assert_eq!(
                panel.read(cx).empty_title_text().as_ref(),
                i18n.read(cx).get("main-window-nothing-logged-yet").as_ref()
            );

            assert!(i18n.update(cx, |entity, cx| entity.set_language("en", cx)));
            i18n.update(cx, |entity, cx| entity.set_pseudo(Pseudo::Accents, cx));
        });

        session.update(|cx| {
            let title = panel.read(cx).title_text().to_string();
            let empty = panel.read(cx).empty_title_text().to_string();
            assert_pseudo_localized(
                [("log.title", title.as_str()), ("log.empty", empty.as_str())],
                &[],
            );

            i18n.update(cx, |entity, cx| entity.set_pseudo(Pseudo::None, cx));
        });

        session.update(|cx| {
            assert_eq!(panel.read(cx).title_text().as_ref(), "Log");
            assert_eq!(
                panel.read(cx).empty_title_text().as_ref(),
                "Nothing logged yet"
            );
        });

        Ok(())
    })
    .unwrap();
}
