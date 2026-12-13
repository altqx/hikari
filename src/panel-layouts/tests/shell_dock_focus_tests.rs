use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use hikari_dock::geometry::ScreenRect;
use hikari_i18n::I18n;
use hikari_panel_layouts::arrangement::{LayoutRect, clear_plugin_panel_info, plugin_panel_info};
use hikari_panel_layouts::presets::{PRESET_EDITING, PRESET_TIMING};
use hikari_panel_layouts::shell_dock::{
    ActiveWindowTarget, DropPayloadKind, PANEL_FOCUS_MARK_LEG_PX, PROGRESS_CARD_TARGET,
    ShellDockLayoutController, panel_reachable_in_window, timing_audio_height,
};
use hikari_theme::{BuiltinTheme, ThemePicks, builtin_resolved};

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        static SEQ: AtomicUsize = AtomicUsize::new(1);
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "hikari-shell-dock-{tag}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    fn file(&self, name: &str) -> PathBuf {
        self.path.join(name)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn start_shell(tmp: &TempDir) -> ShellDockLayoutController {
    ShellDockLayoutController::new(
        Some(tmp.file("layout.json")),
        Some(tmp.file("layouts.json")),
        I18n::bundled(),
    )
}

// parity: ShellTest::focusingTheReferenceDoesNotRetarget
#[test]
fn focusing_the_reference_does_not_retarget() {
    let tmp = TempDir::new("ref-no-retarget");
    let mut shell = start_shell(&tmp);
    shell
        .focus
        .set_editing_target(Some("episode.ass".to_owned()));
    shell
        .focus
        .set_reference_target(Some("original.ass".to_owned()));
    shell.layouts.host_mut().set_has_reference(true);

    shell
        .focus
        .focus_control("Reference", "referenceGrid", false);
    assert_eq!(shell.focus.focused_panel(), "Reference");
    assert_eq!(shell.focus.editing_target(), Some("episode.ass"));
    assert!(!shell.focus.allow_content_command("original.ass"));
    assert!(shell.focus.allow_content_command("episode.ass"));
}

// parity: ShellTest::f6TraversesTheMajorPanels
#[test]
fn f6_traverses_the_major_panels() {
    let tmp = TempDir::new("f6-major");
    let mut shell = start_shell(&tmp);
    shell.layouts.host_mut().set_has_reference(true);
    shell.focus.focus_control("Grid", "editingGrid", false);

    let mut forward = Vec::new();
    for _ in 0..5 {
        forward.push(shell.focus.cycle_f6(true, &shell.layouts).unwrap());
    }
    assert_eq!(forward, ["Reference", "Video", "Audio", "Editor", "Grid"]);

    let mut backward = Vec::new();
    for _ in 0..5 {
        backward.push(shell.focus.cycle_f6(false, &shell.layouts).unwrap());
    }
    assert_eq!(backward, ["Editor", "Audio", "Video", "Reference", "Grid"]);
}

// parity: ShellTest::f6SkipsAHiddenReferenceAndWorksFromText
#[test]
fn f6_skips_a_hidden_reference_and_works_from_text() {
    let tmp = TempDir::new("f6-skips-ref");
    let mut shell = start_shell(&tmp);
    assert!(!shell.layouts.host().is_open("Reference"));

    shell.focus.focus_control("Editor", "lineText", false);
    assert_eq!(shell.focus.focused_panel(), "Editor");
    assert_eq!(
        shell.focus.cycle_f6(true, &shell.layouts).as_deref(),
        Some("Grid")
    );
    assert_eq!(
        shell.focus.cycle_f6(true, &shell.layouts).as_deref(),
        Some("Video")
    );
}

// parity: ShellTest::focusReturnsToWhereItWasInAPanel
#[test]
fn focus_returns_to_where_it_was_in_a_panel() {
    let tmp = TempDir::new("focus-returns");
    let mut shell = start_shell(&tmp);
    shell.focus.focus_control("Editor", "styleChoice", false);
    assert_eq!(
        shell.focus.cycle_f6(true, &shell.layouts).as_deref(),
        Some("Grid")
    );
    assert_eq!(
        shell.focus.cycle_f6(false, &shell.layouts).as_deref(),
        Some("Editor")
    );
    assert_eq!(shell.focus.focused_control(), "styleChoice");
    assert_eq!(
        shell.focus.cycle_f6(true, &shell.layouts).as_deref(),
        Some("Grid")
    );
    assert_eq!(shell.focus.focused_control(), "editingGrid");
}

// parity: ShellTest::f6ReachesTheProgressCard
#[test]
fn f6_reaches_the_progress_card() {
    let tmp = TempDir::new("f6-progress-card");
    let mut shell = start_shell(&tmp);
    shell.focus.set_progress_card_visible(true);
    shell.focus.focus_panel("Grid", false);

    let mut reached = false;
    for _ in 0..12 {
        if shell.focus.cycle_f6(true, &shell.layouts).as_deref() == Some(PROGRESS_CARD_TARGET) {
            reached = true;
            break;
        }
    }
    assert!(reached);

    // Even when every major dock panel is closed, F6 still reaches the visible progress card.
    for p in ["Video", "Audio", "Editor", "Grid"] {
        shell.layouts.host_mut().set_open(p, false);
    }
    assert_eq!(
        shell.focus.cycle_f6(true, &shell.layouts).as_deref(),
        Some(PROGRESS_CARD_TARGET)
    );
}

// parity: ShellTest::focusFollowsThePointer
#[test]
fn focus_follows_the_pointer() {
    let tmp = TempDir::new("focus-follows-pointer");
    let mut shell = start_shell(&tmp);
    shell.focus.set_focus_follows_pointer(true);
    shell.focus.focus_control("Grid", "editingGrid", false);

    assert!(shell.focus.on_pointer_enter_panel("Audio", &shell.layouts));
    assert_eq!(shell.focus.focused_panel(), "Audio");
    assert!(shell.focus.focus_mark("Audio", 400.0).visible);
    assert!(!shell.focus.focus_mark("Grid", 400.0).visible);

    assert!(shell.focus.on_pointer_enter_panel("Video", &shell.layouts));
    assert_eq!(shell.focus.focused_panel(), "Video");
    assert!(shell.focus.on_pointer_enter_panel("Grid", &shell.layouts));
    assert_eq!(shell.focus.focused_panel(), "Grid");

    assert!(shell.focus.on_pointer_enter_panel("Audio", &shell.layouts));
    // An open non-focusing tooltip/popup suppresses pointer-driven focus changes.
    shell.focus.set_popup_open(true);
    assert!(!shell.focus.on_pointer_enter_panel("Grid", &shell.layouts));
    assert_eq!(shell.focus.focused_panel(), "Audio");
}

// parity: ShellTest::focusedPanelShowsTheAccentCornerMark
#[test]
fn focused_panel_shows_the_accent_corner_mark() {
    let tmp = TempDir::new("accent-corner-mark");
    let mut shell = start_shell(&tmp);
    shell.focus.set_theme(BuiltinTheme::Dark);
    shell.focus.focus_control("Grid", "editingGrid", false);

    let accent = builtin_resolved(BuiltinTheme::Dark, &ThemePicks::default())
        .roles
        .accent();
    let header_w = 400.0;
    let mark = shell.focus.focus_mark("Grid", header_w);
    assert!(mark.visible);
    assert_eq!(mark.colour, accent);
    assert!((8.0..=10.0).contains(&mark.leg));
    assert_eq!(mark.leg, PANEL_FOCUS_MARK_LEG_PX);
    assert_eq!(mark.width, mark.leg);
    assert_eq!(mark.height, mark.leg);
    assert_eq!(mark.top, 0.0);
    assert_eq!(mark.left + mark.width, header_w);
    assert!(!mark.mirrored);
    assert!(!mark.accepts_pointer);
    assert!(mark.contains_point(header_w - 0.5, 0.5));
    assert!(mark.contains_point(header_w - 2.5, 1.5));
    assert!(!mark.contains_point(header_w - mark.leg + 0.5, mark.leg - 0.5));
    assert!(!shell.focus.focus_mark("Audio", header_w).visible);
}

// parity: ShellTest::floatingPanelShowsTheCornerMark
#[test]
fn floating_panel_shows_the_corner_mark() {
    let tmp = TempDir::new("floating-corner-mark");
    let mut shell = start_shell(&tmp);
    assert!(shell.set_panel_floating("Audio", true));
    assert_eq!(
        shell.focus.active_window(),
        &ActiveWindowTarget::Floating("Audio".to_owned())
    );
    let accent = builtin_resolved(BuiltinTheme::Dark, &ThemePicks::default())
        .roles
        .accent();
    let mark = shell.focus.focus_mark("Audio", 320.0);
    assert!(mark.visible);
    assert_eq!(mark.colour, accent);
    assert!(mark.contains_point(319.5, 0.5));

    shell.focus.focus_control("Grid", "editingGrid", false);
    assert_eq!(shell.focus.active_window(), &ActiveWindowTarget::Main);
    assert!(!shell.focus.focus_mark("Audio", 320.0).visible);
    assert!(shell.focus.focus_mark("Grid", 400.0).visible);
}

// parity: ShellTest::panelFocusMarkMirrorsRightToLeft
#[test]
fn panel_focus_mark_mirrors_right_to_left() {
    let tmp = TempDir::new("focus-mark-rtl");
    let mut shell = start_shell(&tmp);
    shell.focus.focus_control("Grid", "editingGrid", false);
    shell.focus.set_rtl(true);

    let header_w = 400.0;
    let mark = shell.focus.focus_mark("Grid", header_w);
    assert!(mark.visible);
    assert!(mark.mirrored);
    assert_eq!(mark.left, 0.0);
    assert_eq!(mark.top, 0.0);
    assert!(mark.contains_point(0.5, 0.5));
    assert!(!mark.contains_point(mark.leg - 0.5, mark.leg - 0.5));
    assert!(!mark.contains_point(header_w - 0.5, 0.5));

    shell.focus.set_rtl(false);
    let ltr = shell.focus.focus_mark("Grid", header_w);
    assert!(!ltr.mirrored);
    assert!(ltr.contains_point(header_w - 0.5, 0.5));
}

// parity: ShellTest::panelsFloatDockHideAndKeepTheirState
#[test]
fn panels_float_dock_hide_and_keep_their_state() {
    let tmp = TempDir::new("float-dock-hide-state");
    let mut shell = start_shell(&tmp);
    shell
        .focus
        .set_editing_target(Some("episode.ass".to_owned()));
    shell.set_editor_draft(Some("first!".to_owned()));

    assert!(shell.set_panel_floating("Editor", true));
    assert!(shell.layouts.host().is_floating("Editor"));
    assert_eq!(shell.editor_draft(), Some("first!"));
    assert_eq!(shell.focus.editing_target(), Some("episode.ass"));

    assert!(shell.set_panel_floating("Editor", false));
    assert!(!shell.layouts.host().is_floating("Editor"));
    assert_eq!(shell.editor_draft(), Some("first!"));

    shell.close_panel("Grid");
    assert!(!shell.layouts.host().is_open("Grid"));
    assert_eq!(shell.focus.editing_target(), Some("episode.ass"));

    shell.show_panel("Grid");
    assert!(shell.layouts.host().is_open("Grid"));
    assert_eq!(shell.focus.focused_panel(), "Grid");
}

// parity: ShellTest::floatF6AndShowActivateTheFloatingPanelsWindow
#[test]
fn float_f6_and_show_activate_the_floating_panels_window() {
    let tmp = TempDir::new("float-f6-activate");
    let mut shell = start_shell(&tmp);
    shell.focus.focus_control("Grid", "editingGrid", false);

    assert!(shell.set_panel_floating("Editor", true));
    assert_eq!(
        shell.focus.active_window(),
        &ActiveWindowTarget::Floating("Editor".to_owned())
    );
    assert_eq!(shell.focus.focused_panel(), "Editor");

    assert_eq!(
        shell.focus.cycle_f6(true, &shell.layouts).as_deref(),
        Some("Grid")
    );
    assert_eq!(shell.focus.active_window(), &ActiveWindowTarget::Main);

    assert_eq!(
        shell.focus.cycle_f6(false, &shell.layouts).as_deref(),
        Some("Editor")
    );
    assert_eq!(
        shell.focus.active_window(),
        &ActiveWindowTarget::Floating("Editor".to_owned())
    );

    assert_eq!(
        shell.focus.cycle_f6(false, &shell.layouts).as_deref(),
        Some("Audio")
    );
    assert_eq!(shell.focus.active_window(), &ActiveWindowTarget::Main);

    shell.focus.focus_control("Grid", "editingGrid", false);
    shell.show_panel("Editor");
    assert_eq!(
        shell.focus.active_window(),
        &ActiveWindowTarget::Floating("Editor".to_owned())
    );
    assert_eq!(shell.focus.focused_panel(), "Editor");

    assert!(shell.set_panel_floating("Editor", false));
    assert_eq!(shell.focus.active_window(), &ActiveWindowTarget::Main);
}

// parity: ShellTest::fileDropAreaLeavesPanelDragsToTheDockingEngine
#[test]
fn file_drop_area_leaves_panel_drags_to_the_docking_engine() {
    let tmp = TempDir::new("file-drop-guard");
    let shell = start_shell(&tmp);
    assert!(shell.accepts_file_drop(DropPayloadKind::ExternalFiles));
    assert!(!shell.accepts_file_drop(DropPayloadKind::DockPanelDrag));
}

// parity: ShellTest::floatingWindowCloseUnloadsTheReference
#[test]
fn floating_window_close_unloads_the_reference() {
    let tmp = TempDir::new("floating-close-ref");
    let mut shell = start_shell(&tmp);
    shell.layouts.host_mut().set_has_reference(true);
    shell
        .focus
        .set_reference_target(Some("original.ass".to_owned()));
    assert!(shell.layouts.host().is_open("Reference"));

    assert!(shell.set_panel_floating("Reference", true));
    assert!(shell.layouts.host().is_floating("Reference"));
    shell.close_panel("Reference");
    assert!(!shell.layouts.host().is_open("Reference"));
    assert!(!shell.layouts.host().has_reference);
    assert!(shell.focus.reference_target().is_none());
}

// parity: ShellTest::panelMenuHoldsMoveFloatAndClose
#[test]
fn panel_menu_holds_move_float_and_close() {
    let tmp = TempDir::new("panel-menu-rows");
    let mut shell = start_shell(&tmp);
    let rows = shell.panel_menu_rows("Editor");
    assert!(rows.move_panel);
    assert!(rows.float_panel);
    assert!(rows.close_panel);
    assert!(!rows.float_checked);

    assert!(shell.set_panel_floating("Editor", true));
    assert!(shell.panel_menu_rows("Editor").float_checked);

    assert!(shell.set_panel_floating("Editor", false));
    assert!(shell.layouts.set_locked(true));
    let locked_rows = shell.panel_menu_rows("Editor");
    assert!(!locked_rows.move_panel);
    assert!(!locked_rows.float_panel);
    assert!(!locked_rows.close_panel);
}

// parity: ShellTest::doubleClickOnAHeaderFloatsAndDocks
#[test]
fn double_click_on_a_header_floats_and_docks() {
    let tmp = TempDir::new("dclick-header");
    let mut shell = start_shell(&tmp);
    assert!(!shell.layouts.host().is_floating("Audio"));

    assert!(shell.double_click_header("Audio"));
    assert!(shell.layouts.host().is_floating("Audio"));
    assert_eq!(
        shell.focus.active_window(),
        &ActiveWindowTarget::Floating("Audio".to_owned())
    );

    assert!(shell.double_click_header("Audio"));
    assert!(!shell.layouts.host().is_floating("Audio"));
    assert_eq!(shell.focus.active_window(), &ActiveWindowTarget::Main);
}

// parity: ShellTest::everyPanelDocksInASmallWindowAndStaysReachable
#[test]
fn every_panel_docks_in_a_small_window_and_stays_reachable() {
    let tmp = TempDir::new("small-window-reachable");
    let mut shell = start_shell(&tmp);
    let fit = shell.resize_window(960, 640);
    assert!(fit.fits());
    for panel in ["Video", "Audio", "Editor", "Grid"] {
        assert!(shell.layouts.host().is_open(panel));
        assert!(panel_reachable_in_window(
            LayoutRect::new(0, 0, 240, 200),
            960,
            640
        ));
    }
}

// parity: ShellTest::timingLayoutPutsAudioAcrossAThirdOfTheHeight
#[test]
fn timing_layout_puts_audio_across_a_third_of_the_height() {
    let tmp = TempDir::new("timing-audio-third");
    let mut shell = start_shell(&tmp);
    for height in [768, 800, 1080] {
        shell.resize_window(1280, height);
        assert!(shell.apply_preset(PRESET_TIMING));
        assert!((shell.audio_height_ratio() - (1.0 / 3.0)).abs() < 0.01);
        let expected = timing_audio_height(height);
        assert!((expected as f32 - height as f32 / 3.0).abs() <= 1.0);
    }
}

// parity: ShellTest::everyArrangementFitsTheDockingArea
#[test]
fn every_arrangement_fits_the_docking_area() {
    let tmp = TempDir::new("every-arrangement-fits");
    let mut shell = start_shell(&tmp);
    for &arrangement in ShellDockLayoutController::all_arrangements() {
        for (w, h) in [(1280, 800), (1366, 768)] {
            for side_bars_off in [false, true] {
                let fit = shell.verify_arrangement_fit(arrangement, w, h, side_bars_off);
                assert!(
                    fit.fits(),
                    "{arrangement} {w}x{h} off={side_bars_off}: min={} > area={}",
                    fit.layout_min_width,
                    fit.docking_area_width
                );
            }
        }
    }
}

// parity: ShellTest::sideBarsSqueezedByOpenedPanelsGrowBackWithTheWindowButNotWithTheArrangement
#[test]
fn side_bars_squeezed_by_opened_panels_grow_back_with_the_window_but_not_with_the_arrangement() {
    let tmp = TempDir::new("sidebars-squeeze-regrow");
    let mut shell = start_shell(&tmp);
    shell.resize_window(1020, 800);
    shell.reset_side_bars();
    let (saved_l, _saved_r) = shell.saved_side_bar_widths();

    for extra in ["Reference", "Spellchecker", "Log"] {
        shell.show_panel(extra);
    }
    let (squeezed_l, squeezed_r) = shell.side_bar_widths();
    assert!(
        squeezed_l < saved_l,
        "squeezed_l={squeezed_l} saved_l={saved_l}"
    );

    // Switching arrangement does NOT grow the squeezed side bars back.
    assert!(shell.enter_node_effects());
    assert_eq!(shell.side_bar_widths(), (squeezed_l, squeezed_r));

    // Resizing the window larger DOES allow the squeezed side bars to grow back.
    let grown = shell.resize_window(1920, 1080);
    assert!(grown.fits());
    assert_eq!(shell.side_bar_widths().0, saved_l);
}

// parity: ShellTest::mainWindowKeepsTheDockedLayoutsMinimum
#[test]
fn main_window_keeps_the_docked_layouts_minimum() {
    let tmp = TempDir::new("main-window-minimum");
    let shell = start_shell(&tmp);
    let (dw, dh) = shell.docked_layout_minimum();
    assert!(dw > 300 && dh > 200);

    let screen = ScreenRect::new(0, 0, 1920, 1080);
    let (min_w, min_h) = shell.main_window_minimum(40, 80, screen);
    assert_eq!(min_w, (dw + 40).min(screen.width));
    assert_eq!(min_h, (dh + 80).min(screen.height));

    let tiny_screen = ScreenRect::new(0, 0, 400, 300);
    let (clamped_w, clamped_h) = shell.main_window_minimum(40, 80, tiny_screen);
    assert!(clamped_w <= tiny_screen.width);
    assert!(clamped_h <= tiny_screen.height);
}

// parity: ShellTest::resetLayoutRedocksAPanelAtItsFirstPlace
#[test]
fn reset_layout_redocks_a_panel_at_its_first_place() {
    let tmp = TempDir::new("reset-redocks");
    let mut shell = start_shell(&tmp);
    assert!(shell.set_panel_floating("Editor", true));
    assert!(shell.layouts.host().is_floating("Editor"));

    assert!(shell.reset_layout());
    assert!(shell.layouts.host().is_open("Editor"));
    assert!(!shell.layouts.host().is_floating("Editor"));
}

// parity: ShellTest::floatingPanelsOffEveryScreenComeBack
#[test]
fn floating_panels_off_every_screen_come_back() {
    let tmp = TempDir::new("floating-offscreen-back");
    let mut shell = start_shell(&tmp);
    let screen = ScreenRect::new(0, 0, 1920, 1080);
    assert!(shell.set_panel_floating("Editor", true));
    shell
        .layouts
        .host_mut()
        .set_floating_rect("Editor", LayoutRect::new(5000, 4000, 420, 300));

    let moved = shell.recover_offscreen_floating(&[screen]);
    assert_eq!(moved, 1);
    let rect = shell.layouts.host().floating_rect("Editor").unwrap();
    let strip = ScreenRect::new(rect.x, rect.y, rect.width, 30);
    assert!(screen.intersected(strip).width >= 80);
}

// parity: ShellTest::theTimingLayoutOpensThePostprocessorWithItsPreset
#[test]
fn the_timing_layout_opens_the_postprocessor_with_its_preset() {
    let tmp = TempDir::new("timing-opens-postprocessor");
    let mut shell = start_shell(&tmp);
    assert!(shell.apply_preset(PRESET_TIMING));
    assert_eq!(shell.layouts.preset(), PRESET_TIMING);
    assert!(!shell.layouts.host().is_open("Video"));
    assert!(shell.layouts.panel_shown("Postprocessor"));
}

// parity: ShellTest::editHistoryOpensHistoryBesideThePostprocessorAndFocusesTheCurrentStep
#[test]
fn edit_history_opens_history_beside_the_postprocessor_and_focuses_the_current_step() {
    let tmp = TempDir::new("edit-history-menu");
    let mut shell = start_shell(&tmp);
    shell.reset_side_bars();
    assert!(shell.apply_preset(PRESET_EDITING));
    shell.set_history_cursor(1);
    assert!(!shell.layouts.panel_shown("History"));

    shell.trigger_edit_history();
    assert!(shell.layouts.panel_shown("History"));
    assert!(!shell.layouts.panel_shown("Postprocessor"));
    assert_eq!(shell.focus.focused_panel(), "History");
    assert_eq!(shell.focus.focused_control(), "historyList");
    assert_eq!(shell.history_cursor(), 1);
    let panels = &shell.layouts.side_bars().second.panels;
    let post_idx = panels.iter().position(|p| p == "Postprocessor").unwrap();
    assert_eq!(
        panels.get(post_idx + 1).map(String::as_str),
        Some("History")
    );
}

// parity: ShellTest::nodeEffectsModeHasItsOwnLayout
#[test]
fn node_effects_mode_has_its_own_layout() {
    let tmp = TempDir::new("node-effects-layout");
    let mut shell = start_shell(&tmp);
    shell.layouts.host_mut().set_open("Audio", false);

    assert!(shell.enter_node_effects());
    assert!(shell.in_node_effects());
    assert!(shell.layouts.host().is_open("NodeGraph"));
    assert!(shell.layouts.host().is_open("NodeInspector"));
    assert!(!shell.layouts.host().is_open("Grid"));
    shell.layouts.host_mut().set_open("NodeOutput", false);

    assert!(shell.leave_node_effects());
    assert!(!shell.in_node_effects());
    assert!(shell.layouts.host().is_open("Grid"));
    assert!(!shell.layouts.host().is_open("Audio"));
    assert!(tmp.file("layout-node-effects.json").exists());

    // Re-entering restores the persisted node-effects layout (NodeOutput still closed).
    assert!(shell.enter_node_effects());
    assert!(shell.layouts.host().is_open("NodeGraph"));
    assert!(!shell.layouts.host().is_open("NodeOutput"));
}

// parity: ShellTest::aPluginPanelDocksFloatsPersistsAndKeepsItsPlace
#[test]
fn a_plugin_panel_docks_floats_persists_and_keeps_its_place() {
    let tmp = TempDir::new("plugin-panel-persist");
    let dock_id = {
        let mut shell = start_shell(&tmp);
        let id = shell.register_plugin_panel("org.example.demo", "notes", "Notes", "Demo");
        shell.show_panel(&id);
        assert!(shell.layouts.host().is_open(&id));
        assert!(shell.set_panel_floating(&id, true));
        let place = LayoutRect::new(220, 160, 480, 320);
        shell.layouts.host_mut().set_floating_rect(&id, place);
        assert!(shell.layouts.save_for_quit());
        id
    };

    clear_plugin_panel_info(&dock_id);
    let shell = start_shell(&tmp);
    assert!(shell.layouts.host().is_open(&dock_id));
    assert!(shell.layouts.host().is_floating(&dock_id));
    assert_eq!(
        shell.layouts.host().floating_rect(&dock_id),
        Some(LayoutRect::new(220, 160, 480, 320))
    );
    let info = plugin_panel_info(&dock_id).unwrap();
    assert_eq!(info.title, "Notes");
    assert_eq!(info.plugin_name, "Demo");
    clear_plugin_panel_info(&dock_id);
}

// parity: ShellTest::withAiOffShowingOrFloatingAPanelFocusesThatPanel
#[test]
fn with_ai_off_showing_or_floating_a_panel_focuses_that_panel() {
    let tmp = TempDir::new("ai-off-focus");
    let mut shell = start_shell(&tmp);
    shell.set_ai_enabled(false);
    assert!(!shell.ai_enabled());

    shell.focus.focus_control("Editor", "lineText", false);
    shell.show_panel("Styles");
    assert!(shell.layouts.host().is_open("Styles"));
    assert_eq!(shell.focus.focused_panel(), "Styles");

    shell.focus.focus_control("Editor", "lineText", false);
    assert!(shell.set_panel_floating("Styles", true));
    assert!(shell.layouts.host().is_floating("Styles"));
    assert_eq!(shell.focus.focused_panel(), "Styles");
    assert_eq!(
        shell.focus.active_window(),
        &ActiveWindowTarget::Floating("Styles".to_owned())
    );
}
