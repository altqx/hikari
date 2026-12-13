use hikari_i18n::I18n;
use hikari_panel_home::{
    AudioDeviceEntry, AudioDevicesPort, ColdStartCallbacks, ColdStartShell,
    FirstListingInBackground, StartupWindowPhase,
};
use std::cell::RefCell;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

struct TempDirGuard {
    root: PathBuf,
}

impl TempDirGuard {
    fn new(tag: &str) -> Self {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "hikari-cold-start-{}-{}-{}",
            std::process::id(),
            n,
            tag
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("mkdir");
        Self { root }
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

struct LazyMockBackend {
    loaded: AtomicBool,
}

impl LazyMockBackend {
    fn new() -> Self {
        Self {
            loaded: AtomicBool::new(false),
        }
    }
}

impl AudioDevicesPort for LazyMockBackend {
    fn outputs(&self) -> Vec<AudioDeviceEntry> {
        self.loaded.store(true, Ordering::Release);
        vec![AudioDeviceEntry {
            id: "dev-speakers".to_owned(),
            name: "Speakers".to_owned(),
            is_default: true,
        }]
    }

    fn backend_loaded(&self) -> bool {
        self.loaded.load(Ordering::Acquire)
    }
}

struct CountingAudioPort {
    listings: AtomicUsize,
    watches: AtomicUsize,
}

impl CountingAudioPort {
    fn new() -> Self {
        Self {
            listings: AtomicUsize::new(0),
            watches: AtomicUsize::new(0),
        }
    }
}

impl AudioDevicesPort for CountingAudioPort {
    fn outputs(&self) -> Vec<AudioDeviceEntry> {
        self.listings.fetch_add(1, Ordering::AcqRel);
        vec![AudioDeviceEntry {
            id: "dev-speakers".to_owned(),
            name: "Speakers".to_owned(),
            is_default: true,
        }]
    }

    fn watch(&self, _on_change: Box<dyn Fn() + Send + Sync>) {
        self.watches.fetch_add(1, Ordering::AcqRel);
    }
}

struct StuckFirstListingPort {
    gate: (Mutex<bool>, Condvar),
    listings: AtomicUsize,
}

impl StuckFirstListingPort {
    fn new() -> Self {
        Self {
            gate: (Mutex::new(false), Condvar::new()),
            listings: AtomicUsize::new(0),
        }
    }

    fn release(&self) {
        let (lock, cv) = &self.gate;
        let mut released = lock.lock().unwrap();
        *released = true;
        cv.notify_all();
    }
}

impl AudioDevicesPort for StuckFirstListingPort {
    fn outputs(&self) -> Vec<AudioDeviceEntry> {
        if self.listings.fetch_add(1, Ordering::AcqRel) == 0 {
            let (lock, cv) = &self.gate;
            let mut released = lock.lock().unwrap();
            while !*released {
                released = cv.wait(released).unwrap();
            }
        }
        vec![
            AudioDeviceEntry {
                id: "dev-speakers".to_owned(),
                name: "Speakers".to_owned(),
                is_default: true,
            },
            AudioDeviceEntry {
                id: "dev-headset".to_owned(),
                name: "Headset".to_owned(),
                is_default: false,
            },
        ]
    }
}

// parity: ColdStartTests::theMediaBackendWaitsForTheOutputList
#[test]
fn the_media_backend_waits_for_the_output_list() {
    let backend = Arc::new(LazyMockBackend::new());
    let mut shell = ColdStartShell::new(I18n::bundled());
    shell.set_audio_port(backend.clone());

    assert!(!backend.backend_loaded());
    shell.start_synchronous(ColdStartCallbacks::default());
    assert!(!backend.backend_loaded());
    assert_eq!(shell.audio_output_name(), "System default");

    let menu = shell.audio_output_menu();
    assert!(backend.backend_loaded());
    assert_eq!(menu, vec!["System default", "Speakers"]);
}

// parity: ColdStartTests::gettingStartedListsNoAudioDevicesBeforeItsSoundRow
#[test]
fn getting_started_lists_no_audio_devices_before_its_sound_row() {
    let port = Arc::new(CountingAudioPort::new());
    let mut shell = ColdStartShell::new(I18n::bundled());
    shell.set_audio_port(port.clone());
    shell.set_getting_started_due(true);

    shell.start_synchronous(ColdStartCallbacks::default());
    assert!(shell.getting_started().open);
    assert_eq!(port.listings.load(Ordering::Acquire), 0);
    assert_eq!(port.watches.load(Ordering::Acquire), 0);

    shell.open_settings_dialog("general");
    assert_eq!(port.listings.load(Ordering::Acquire), 0);

    let media_idx = shell
        .getting_started()
        .pages
        .iter()
        .position(|p| p == "media")
        .expect("media page");
    assert!(media_idx > 0);
    assert!(shell.getting_started_go_to(media_idx));
    assert_eq!(
        shell.getting_started().output_devices,
        vec!["System default", "Speakers"]
    );
    assert!(port.listings.load(Ordering::Acquire) > 0);
    assert_eq!(port.watches.load(Ordering::Acquire), 1);
    assert_eq!(shell.getting_started().selected_audio_device_index, 0);
}

// parity: ColdStartTests::settingsStaysResponsiveWhileTheFirstDeviceListingIsStuck
#[test]
fn settings_stays_responsive_while_the_first_device_listing_is_stuck() {
    let stuck = Arc::new(StuckFirstListingPort::new());
    let bg = Arc::new(FirstListingInBackground::new(stuck.clone()));
    let mut shell = ColdStartShell::new(I18n::bundled());
    shell.set_background_audio_listing(bg.clone());
    shell.start_synchronous(ColdStartCallbacks::default());

    let t0 = Instant::now();
    shell.open_settings_dialog("audio");
    assert!(t0.elapsed() < Duration::from_millis(200));
    assert!(shell.settings_dialog_open());
    assert!(!bg.is_ready());
    assert_eq!(shell.settings_output_devices(), &["System default"]);

    stuck.release();
    bg.join();
    assert!(bg.is_ready());

    shell.close_settings_dialog();
    shell.open_settings_dialog("audio");
    assert_eq!(
        shell.settings_output_devices(),
        &["System default", "Speakers", "Headset"]
    );
}

// parity: ColdStartTests::gettingStartedOpensAfterTheFirstFrame
#[test]
fn getting_started_opens_after_the_first_frame() {
    let mut shell = ColdStartShell::new(I18n::bundled());
    shell.set_getting_started_due(true);
    let mut open_before_frame = true;
    let mut seen_first_frame = false;
    let cbs = ColdStartCallbacks {
        on_first_frame: Some(Box::new(|s| {
            seen_first_frame = true;
            open_before_frame = s.getting_started().open;
        })),
        ..ColdStartCallbacks::default()
    };
    shell.start_synchronous(cbs);
    assert!(seen_first_frame);
    assert!(!open_before_frame);
    assert!(shell.getting_started().open);
}

// parity: ColdStartTests::anIncubatedMainIsShownOnlyOnceComplete
#[test]
fn an_incubated_main_is_shown_only_once_complete() {
    let mut shell = ColdStartShell::new(I18n::bundled());
    let steps = RefCell::new(Vec::new());
    let cbs = ColdStartCallbacks {
        on_created: Some(Box::new(|s| {
            steps.borrow_mut().push("created");
            assert!(!s.visible());
            assert_eq!(s.phase(), StartupWindowPhase::Created);
        })),
        on_complete: Some(Box::new(|s| {
            steps.borrow_mut().push("complete");
            assert!(!s.visible());
            assert!(!s.framed());
            assert_eq!(s.phase(), StartupWindowPhase::Completed);
        })),
        ..ColdStartCallbacks::default()
    };
    shell.start_deferred(cbs);
    assert_eq!(*steps.borrow(), vec!["created", "complete"]);
    assert!(shell.visible());
    assert!(shell.framed());
}

// parity: ColdStartTests::anIncubatedMainIsBuiltLikeASynchronousOne
#[test]
fn an_incubated_main_is_built_like_a_synchronous_one() {
    let mut sync_shell = ColdStartShell::new(I18n::bundled());
    let mut sync_names = Default::default();
    let sync_cbs = ColdStartCallbacks {
        on_first_frame: Some(Box::new(|s| {
            sync_names = s.component_names_at_first_frame();
        })),
        ..ColdStartCallbacks::default()
    };
    sync_shell.start_synchronous(sync_cbs);

    let mut deferred_shell = ColdStartShell::new(I18n::bundled());
    let mut deferred_names = Default::default();
    let mut loading_at_complete = usize::MAX;
    let deferred_cbs = ColdStartCallbacks {
        on_complete: Some(Box::new(|s| {
            loading_at_complete = s.pending_loader_count();
        })),
        on_first_frame: Some(Box::new(|s| {
            deferred_names = s.component_names_at_first_frame();
        })),
        ..ColdStartCallbacks::default()
    };
    deferred_shell.start_deferred(deferred_cbs);

    assert_eq!(loading_at_complete, 0);
    assert_eq!(sync_names, deferred_names);
    assert!(!sync_names.is_empty());
}

// parity: ColdStartTests::gettingStartedOpensAfterTheFirstFrameOfAnIncubatedMain
#[test]
fn getting_started_opens_after_the_first_frame_of_an_incubated_main() {
    let mut shell = ColdStartShell::new(I18n::bundled());
    shell.set_getting_started_due(true);
    let mut open_at_created = true;
    let mut open_at_complete = true;
    let mut open_at_first_frame = true;
    let cbs = ColdStartCallbacks {
        on_created: Some(Box::new(|s| open_at_created = s.getting_started().open)),
        on_complete: Some(Box::new(|s| open_at_complete = s.getting_started().open)),
        on_first_frame: Some(Box::new(|s| open_at_first_frame = s.getting_started().open)),
        ..ColdStartCallbacks::default()
    };
    shell.start_deferred(cbs);
    assert!(!open_at_created);
    assert!(!open_at_complete);
    assert!(!open_at_first_frame);
    assert!(shell.getting_started().open);
}

// parity: ColdStartTests::aSavedLayoutLeavesAnIncubatedMainHiddenUntilComplete
#[test]
fn a_saved_layout_leaves_an_incubated_main_hidden_until_complete() {
    let dir = TempDirGuard::new("saved-layout-hidden");
    let layout_path = dir.path("layout.json");

    let mut first = ColdStartShell::new(I18n::bundled());
    first.set_layout_file(&layout_path);
    first.start_synchronous(ColdStartCallbacks::default());
    assert!(first.save_layout());
    assert!(layout_path.is_file());

    let mut second = ColdStartShell::new(I18n::bundled());
    second.set_layout_file(&layout_path);
    second.set_getting_started_due(true);
    let mut visible_at_created = true;
    let mut visible_at_complete = true;
    let cbs = ColdStartCallbacks {
        on_created: Some(Box::new(|s| visible_at_created = s.visible())),
        on_complete: Some(Box::new(|s| visible_at_complete = s.visible())),
        ..ColdStartCallbacks::default()
    };
    second.start_deferred(cbs);
    assert!(!visible_at_created);
    assert!(!visible_at_complete);
    assert_eq!(second.shown_before_complete(), 0);
    assert!(second.getting_started().open);
}

// parity: ColdStartTests::aClosedPanelsBodyIsBuiltOnItsFirstOpenAndKept
#[test]
fn a_closed_panels_body_is_built_on_its_first_open_and_kept() {
    let mut shell = ColdStartShell::new(I18n::bundled());
    shell.start_synchronous(ColdStartCallbacks::default());
    assert!(shell.arrangement_settled());

    for closed in [
        "historyPanel",
        "searchPanel",
        "automationPanel",
        "spellPanel",
        "qcNotesPanel",
        "logPanel",
        "nodeGraphPanelHost",
        "templatePanel",
        "timingPanel",
        "postprocessorPanel",
        "stylesPanel",
        "explorerPanel",
        "referencePanel",
    ] {
        let slot = shell.panel(closed).expect(closed);
        assert!(slot.body_instance_id.is_none(), "{closed} built eagerly");
        assert_eq!(slot.build_count, 0);
    }

    let built = shell.show_panel("historyPanel").expect("build history");
    assert_eq!(
        shell.panel("historyPanel").unwrap().body_kind,
        "historyTool"
    );
    assert_eq!(shell.panel("historyPanel").unwrap().build_count, 1);
    assert!(shell.close_panel("historyPanel"));
    assert!(!shell.panel("historyPanel").unwrap().is_open);
    assert_eq!(
        shell.panel("historyPanel").unwrap().body_instance_id,
        Some(built)
    );
    assert_eq!(shell.panel("historyPanel").unwrap().build_count, 1);

    let log = shell.ensure_body("logPanel").expect("build log");
    assert_eq!(shell.panel("logPanel").unwrap().body_instance_id, Some(log));
    assert!(!shell.panel("logPanel").unwrap().is_open);
}

// parity: ColdStartTests::aPanelTheDefaultLayoutLeavesOpenIsBuiltBeforeTheArrangementSettles
#[test]
fn a_panel_the_default_layout_leaves_open_is_built_before_the_arrangement_settles() {
    let mut shell = ColdStartShell::new(I18n::bundled());
    shell.set_project_folder_open(true);
    let mut arranged = false;
    let mut explorer_open = false;
    let mut explorer_built = false;
    let cbs = ColdStartCallbacks {
        on_arranged: Some(Box::new(|s| {
            arranged = true;
            let slot = s.panel("explorerPanel").unwrap();
            explorer_open = slot.is_open;
            explorer_built = slot.body_instance_id.is_some();
        })),
        ..ColdStartCallbacks::default()
    };
    shell.start_synchronous(cbs);
    assert!(arranged);
    assert!(explorer_open);
    assert!(explorer_built);
}

// parity: ColdStartTests::anIncubatedMainRestoresItsSavedLayoutBeforeTheFirstFrame
#[test]
fn an_incubated_main_restores_its_saved_layout_before_the_first_frame() {
    let dir = TempDirGuard::new("restore-before-frame");
    let layout_path = dir.path("layout.json");

    let mut first = ColdStartShell::new(I18n::bundled());
    first.set_layout_file(&layout_path);
    first.start_synchronous(ColdStartCallbacks::default());
    first.show_panel("historyPanel");
    assert!(first.save_layout());

    let mut second = ColdStartShell::new(I18n::bundled());
    second.set_layout_file(&layout_path);
    let mut first_frame = false;
    let mut arranged_at_frame = false;
    let mut history_open_at_frame = false;
    let mut history_built_at_frame = false;
    let cbs = ColdStartCallbacks {
        on_first_frame: Some(Box::new(|s| {
            first_frame = true;
            arranged_at_frame = s.arrangement_settled();
            let h = s.panel("historyPanel").unwrap();
            history_open_at_frame = h.is_open;
            history_built_at_frame = h.body_instance_id.is_some();
        })),
        ..ColdStartCallbacks::default()
    };
    second.start_deferred(cbs);
    assert!(first_frame);
    assert!(arranged_at_frame);
    assert!(history_open_at_frame);
    assert!(history_built_at_frame);
}

// parity: ColdStartTests::aFileForwardedWhileMainIncubatesOpensInIt
#[test]
fn a_file_forwarded_while_main_incubates_opens_in_it() {
    let dir = TempDirGuard::new("forwarded-incubating");
    let forwarded = dir.path("forwarded.ass");
    fs::write(&forwarded, "[Script Info]\n").expect("write");

    let mut shell = ColdStartShell::new(I18n::bundled());
    let taken_while_hidden = RefCell::new(false);
    let mut titles_at_completion = Vec::new();
    let forwarded_clone = forwarded.clone();
    let cbs = ColdStartCallbacks {
        on_created: Some(Box::new(|s| {
            *taken_while_hidden.borrow_mut() = !s.visible();
            s.forward_file(&forwarded_clone);
        })),
        on_complete: Some(Box::new(|s| {
            titles_at_completion = s.open_titles().to_vec();
        })),
        ..ColdStartCallbacks::default()
    };
    shell.start_deferred(cbs);
    assert!(*taken_while_hidden.borrow());
    assert!(!titles_at_completion.contains(&"forwarded.ass".to_owned()));

    shell.set_window_ready_for_forwarded();
    assert!(shell.open_titles().contains(&"forwarded.ass".to_owned()));
}

// parity: ColdStartTests::aPanelAPluginShowsAtStartOpensInAnIncubatedMain
#[test]
fn a_panel_a_plugin_shows_at_start_opens_in_an_incubated_main() {
    let mut shell = ColdStartShell::new(I18n::bundled());
    let mut open_at_created = Vec::new();
    let cbs = ColdStartCallbacks {
        on_created: Some(Box::new(|s| {
            s.queue_plugin_startup_panel("plugin.sample.panel");
            open_at_created = s.open_plugin_panels().to_vec();
        })),
        ..ColdStartCallbacks::default()
    };
    shell.start_deferred(cbs);
    assert!(open_at_created.is_empty());
    assert_eq!(shell.open_plugin_panels(), &["plugin.sample.panel"]);
}

// parity: ColdStartTests::theMcpServerListensOnlyOnceTheIncubatedMainHasLoaded
#[test]
fn the_mcp_server_listens_only_once_the_incubated_main_has_loaded() {
    let mut shell = ColdStartShell::new(I18n::bundled());
    shell.set_mcp_enabled(true);
    let mut listening_at_created = true;
    let mut listening_at_complete = true;
    let cbs = ColdStartCallbacks {
        on_created: Some(Box::new(|s| listening_at_created = s.mcp_listening())),
        on_complete: Some(Box::new(|s| listening_at_complete = s.mcp_listening())),
        ..ColdStartCallbacks::default()
    };
    shell.start_deferred(cbs);
    assert!(!listening_at_created);
    assert!(!listening_at_complete);
    assert!(shell.mcp_listening());
}

// parity: ColdStartTests::theCommandPalettesFirstOpenBuildsNoMenu
#[test]
fn the_command_palettes_first_open_builds_no_menu() {
    let mut shell = ColdStartShell::new(I18n::bundled());
    shell.start_synchronous(ColdStartCallbacks::default());
    let elapsed_ms = shell.open_command_palette(">");
    assert!(elapsed_ms < 100);
    for menu in shell.title_bar_menus() {
        assert_eq!(menu.count(), 0, "menu {} was built eagerly", menu.title);
    }
}

// parity: ColdStartTests::thePalettesPlacesAreTheSameWithTheMenusBuilt
#[test]
fn the_palettes_places_are_the_same_with_the_menus_built() {
    let mut shell = ColdStartShell::new(I18n::bundled());
    shell.start_synchronous(ColdStartCallbacks::default());
    let unbuilt = shell.command_places();
    assert!(unbuilt.len() > 100);
    for menu in shell.title_bar_menus() {
        assert_eq!(menu.count(), 0);
    }

    shell.build_menus();
    for menu in shell.title_bar_menus() {
        assert!(menu.count() > 0);
    }
    let built = shell.command_places();
    assert_eq!(unbuilt, built);
}

// parity: ColdStartTests::theLongestStartBlockIsReported
#[test]
fn the_longest_start_block_is_reported() {
    let mut shell = ColdStartShell::new(I18n::bundled());
    shell.set_getting_started_due(true);
    shell.start_synchronous(ColdStartCallbacks::default());
    assert!(shell.getting_started().open);
    let report = shell.heartbeat();
    assert!(report.longest_block_ms <= report.loaded_ms);
}

// parity: ColdStartTests::titleBarMenusWaitForTheirFirstOpen
#[test]
fn title_bar_menus_wait_for_their_first_open() {
    let mut shell = ColdStartShell::new(I18n::bundled());
    shell.start_synchronous(ColdStartCallbacks::default());
    assert_eq!(shell.title_bar_menus().len(), 8);
    for menu in shell.title_bar_menus() {
        assert_eq!(menu.count(), 0);
    }

    assert!(shell.run_global_hotkey("GLOBAL_ABOUT"));
    assert!(shell.about_dialog_open());
    for menu in shell.title_bar_menus() {
        assert_eq!(menu.count(), 0);
    }

    shell.title_bar_menu_mut("fileMenu").unwrap().open();
    let file_menu = &shell.title_bar_menus()[0];
    assert!(file_menu.count() > 0);
    assert!(file_menu.rows.iter().any(|r| r.id == "openFolderMenuItem"));
}

// parity: ColdStartTests::theLayoutMenusOfAnIncubatedMainListTheLayoutsThenTheActions
#[test]
fn the_layout_menus_of_an_incubated_main_list_the_layouts_then_the_actions() {
    let dir = TempDirGuard::new("layout-menus");
    let layout_path = dir.path("layout.json");

    let mut first = ColdStartShell::new(I18n::bundled());
    first.set_layout_file(&layout_path);
    first.start_synchronous(ColdStartCallbacks::default());
    assert!(first.save_layout_as("Mine"));

    let mut second = ColdStartShell::new(I18n::bundled());
    second.set_layout_file(&layout_path);
    second.start_deferred(ColdStartCallbacks::default());

    let expected = [
        "Editing",
        "Timing",
        "Translation",
        "Typesetting",
        "Karaoke",
        "Mine",
        "-",
        "Save layout as…",
        "Reset this layout",
        "Restore the previous layout",
        "Manage layouts",
        "-",
        "Lock layout",
    ]
    .join(" | ");
    assert_eq!(second.layout_menu_rows().join(" | "), expected);
    second.build_menus();
    assert_eq!(second.layout_menu_rows().join(" | "), expected);
}

// parity: ColdStartTests::menuRowsDrawOnTheirMenusFirstOpen
#[test]
fn menu_rows_draw_on_their_menus_first_open() {
    let mut shell = ColdStartShell::new(I18n::bundled());
    let mut grid_rows_at_first_frame = usize::MAX;
    let cbs = ColdStartCallbacks {
        on_first_frame: Some(Box::new(|s| {
            grid_rows_at_first_frame = s
                .title_bar_menus()
                .iter()
                .find(|m| m.id == "gridMenu")
                .unwrap()
                .count();
        })),
        ..ColdStartCallbacks::default()
    };
    shell.start_synchronous(cbs);
    assert_eq!(grid_rows_at_first_frame, 0);

    shell.finish_post_first_frame_menu_population();
    let total_waiting_rows: usize = shell
        .title_bar_menus()
        .iter()
        .flat_map(|m| m.rows.iter())
        .filter(|r| !r.drawn)
        .count();
    assert!(total_waiting_rows > 100, "got {total_waiting_rows}");

    for lazy_ctx in ["videoContextMenu", "audioMoreMenu", "lineTextMenu"] {
        assert_eq!(shell.lazy_context_menu(lazy_ctx).unwrap().count(), 0);
    }

    let grid = shell.title_bar_menu_mut("gridMenu").unwrap();
    assert!(!grid.has_opened);
    assert!(grid.count() > 30);
    grid.open();
    assert!(grid.opened);
    assert!(grid.rows.iter().all(|r| r.drawn));
    grid.close();
}
