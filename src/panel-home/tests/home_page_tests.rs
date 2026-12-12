use hikari_i18n::I18n;
use hikari_panel_home::{
    HomeFocusTarget, HomeKey, HomePageState, HomePluginEntry, HomeRecentEntry, ScrollingCardLayout,
    StartupOfferSnapshot, WhatsNewContent, jpeg_dimensions,
};
use hikari_settings::{SettingValue, ids};
use hikari_theme::{BuiltinTheme, ThemePicks, builtin_resolved};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

struct TempDirGuard {
    root: PathBuf,
}

impl TempDirGuard {
    fn new(tag: &str) -> Self {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "hikari-home-page-{}-{}-{}",
            std::process::id(),
            n,
            tag
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("mkdir");
        Self { root }
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn fill_recent(home: &mut HomePageState, count: usize) {
    let rows = (1..=count)
        .map(|i| HomeRecentEntry {
            name: format!("ep{i:02}.ass"),
            path: format!("/shows/ep{i:02}.ass"),
        })
        .collect();
    home.set_recent_files(rows);
}

// parity: HomePageTests::theBuiltInContentIsBeta6sFourItems
#[test]
fn the_built_in_content_is_beta6s_four_items() {
    let mut content = WhatsNewContent::new();
    content.set_version("0.1.0-beta.6");
    assert_eq!(content.items().len(), 4);
    assert!(!content.caption().is_empty());
    assert_eq!(
        content.credit(),
        "Sprite Fright © Blender Foundation | studio.blender.org, CC BY 4.0"
    );
    let pic_path = content.picture().expect("picture");
    assert!(pic_path.ends_with("0.1.0-beta.6.jpg"));
    let pic_bytes = fs::read(pic_path).expect("read jpg");
    assert_eq!(jpeg_dimensions(&pic_bytes), Some((600, 216)));

    let icons_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/icons");
    for item in content.items() {
        assert!(
            icons_dir.join(format!("{}.svg", item.icon)).is_file(),
            "missing icon {}",
            item.icon
        );
        assert!(!item.name.is_empty());
        assert!(item.text.ends_with('.'));
    }
}

// parity: HomePageTests::everyContentFileIsExtractedForTranslation
#[test]
fn every_content_file_is_extracted_for_translation() {
    let dir = WhatsNewContent::bundled_dir();
    let ftl_path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../i18n/locales/en/whats-new.ftl");
    let ftl = fs::read_to_string(ftl_path).expect("read whats-new.ftl");
    assert!(WhatsNewContent::untranslated_texts(&dir, &ftl).is_empty());
    assert!(!WhatsNewContent::source_texts(&dir).is_empty());
}

// parity: HomePageTests::aLanguageSwitchTranslatesTheShownContent
#[test]
fn a_language_switch_translates_the_shown_content() {
    let mut content = WhatsNewContent::new();
    content.set_version("0.1.0-beta.6");
    let caption = content.caption();
    let changes_before = content.change_count();
    content.set_translator(Some(Box::new(|src| Some(format!("[{src}]")))));
    assert!(content.change_count() > changes_before);
    assert_eq!(content.caption(), format!("[{caption}]"));
    let first = &content.items()[0];
    assert!(first.name.starts_with('['));
    assert!(first.text.starts_with('['));
}

// parity: HomePageTests::everyPictureIsAJpegOfTheRightSize
#[test]
fn every_picture_is_a_jpeg_of_the_right_size() {
    let dir = WhatsNewContent::bundled_dir();
    let mut tomls = Vec::new();
    for entry in fs::read_dir(&dir).expect("read dir").flatten() {
        let p = entry.path();
        if p.extension().and_then(|e| e.to_str()) == Some("toml") {
            tomls.push(p);
        }
    }
    assert!(!tomls.is_empty());
    for toml in tomls {
        let stem = toml.file_stem().and_then(|s| s.to_str()).unwrap();
        let pic = dir.join(format!("{stem}.jpg"));
        assert!(pic.is_file(), "missing picture {}", pic.display());
        let bytes = fs::read(&pic).expect("read jpg");
        assert!(bytes.len() <= 150 * 1024);
        assert_eq!(jpeg_dimensions(&bytes), Some((600, 216)));
    }
}

// parity: HomePageTests::aVersionUsesItsOwnFileOrTheNewestOlderOne
#[test]
fn a_version_uses_its_own_file_or_the_newest_older_one() {
    let dir = TempDirGuard::new("version-order");
    for name in [
        "0.1.0-beta.5.toml",
        "0.1.0-beta.6.toml",
        "0.2.0.toml",
        "notes.toml",
    ] {
        fs::write(dir.root.join(name), "caption = \"x\"\n").expect("write");
    }
    let cases = [
        ("0.1.0-beta.6", Some("0.1.0-beta.6.toml")),
        ("0.1.0-beta.7", Some("0.1.0-beta.6.toml")),
        ("0.1.0-beta.10", Some("0.1.0-beta.6.toml")),
        ("0.1.0", Some("0.1.0-beta.6.toml")),
        ("0.3.1", Some("0.2.0.toml")),
        ("0.1.0-beta.4", None),
        ("dev", None),
    ];
    for (ver, expected) in cases {
        let found = WhatsNewContent::file_for(&dir.root, ver)
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()));
        assert_eq!(found.as_deref(), expected, "version {ver}");
    }
}

// parity: HomePageTests::aFileShowsAtMostFourItemsInItsOrder
#[test]
fn a_file_shows_at_most_four_items_in_its_order() {
    let dir = TempDirGuard::new("max-four");
    let mut toml = String::from("caption = \"Look\"\npicture = \"0.2.0.jpg\"\n");
    for i in 1..=6 {
        toml.push_str(&format!(
            "[[item]]\nicon = \"theme\"\nname = \"Item {i}\"\ntext = \"Text.\"\n"
        ));
    }
    fs::write(dir.root.join("0.2.0.toml"), toml).expect("write");
    let mut content = WhatsNewContent::new();
    content.set_folder(&dir.root);
    content.set_version("0.2.0");
    let items = content.items();
    assert_eq!(items.len(), 4);
    assert_eq!(items[0].name, "Item 1");
    assert_eq!(items[3].name, "Item 4");
    assert_eq!(
        content.picture(),
        Some(dir.root.join("0.2.0.jpg").as_path())
    );

    content.set_version("0.1.0");
    assert!(content.items().is_empty());
    assert!(content.caption().is_empty());
}

// parity: HomePageTests::thePageTakesQuietsTokens
#[test]
fn the_page_takes_quiets_tokens() {
    for (w, h) in [(1366.0_f32, 768.0_f32), (1280.0_f32, 800.0_f32)] {
        let mut home = HomePageState::new(I18n::bundled());
        fill_recent(&mut home, 12);
        home.set_session_files(vec!["a.ass".to_owned(), "b.ass".to_owned()]);
        let layout = home.layout(w, h);

        assert_eq!(layout.quick_open.width, 360.0);
        assert_eq!(layout.filter.width, 200.0);
        assert_eq!(layout.radius, 6);
        assert_eq!(layout.home_open.top(), layout.home_new.top());
        assert_eq!(layout.home_open_folder.top(), layout.home_new.top());
        assert_eq!(layout.home_open_video.top(), layout.home_new.top());
        assert_eq!(layout.home_more.top(), layout.home_new.top());
        assert_eq!(layout.home_open.left() - layout.home_new.right(), 8.0);
        assert_eq!(
            home.home_new_border_colour(),
            builtin_resolved(BuiltinTheme::Light, &ThemePicks::default())
                .roles
                .accent()
        );
        assert_eq!(layout.home_whats_new.width, 320.0);
        assert_eq!(
            layout.home_whats_new.left() - layout.home_continue.right(),
            20.0
        );
        assert_eq!(
            layout.home_plugins.top() - layout.home_whats_new.bottom(),
            12.0
        );
        assert_eq!(layout.home_continue.top() - layout.home_new.bottom(), 16.0);
        let margin = ((w - 1120.0) / 2.0).max(24.0);
        assert_eq!(layout.home_new.left(), margin);
        assert_eq!(layout.home_whats_new.right(), w - margin);
        for rect in [
            layout.quick_open,
            layout.home_more,
            layout.home_continue,
            layout.home_recent_list,
            layout.home_whats_new,
            layout.home_plugins,
        ] {
            assert!(layout.viewport.contains(rect));
        }
        assert!(layout.home_recent_list.height >= 3.0 * layout.recent_row_height);
        assert!(layout.whats_new_heading_semibold);
    }
}

// parity: HomePageTests::oneColumnUnderAThousandWide
#[test]
fn one_column_under_a_thousand_wide() {
    let mut home = HomePageState::new(I18n::bundled());
    fill_recent(&mut home, 4);
    home.set_session_files(vec!["a.ass".to_owned()]);
    let layout = home.layout(900.0, 680.0);

    assert!(layout.one_column);
    assert!(!layout.whats_new_picture_visible);
    assert!(layout.home_whats_new.top() >= layout.home_continue.bottom());
    assert!(layout.home_whats_new.bottom() <= layout.home_recent_list.top());
    assert!(layout.home_whats_new.height <= 200.0);
    assert!(!layout.whats_new_scrolls);
    assert_eq!(layout.whats_new_visible_items, 3);
    for rect in &layout.whats_new_item_rects {
        assert!(layout.home_whats_new.contains(*rect));
    }
    assert!(layout.home_whats_new.contains(layout.whats_new_all_rect));
    assert_eq!(layout.home_plugins.top(), layout.home_whats_new.top());
    assert!(layout.home_plugins.left() > layout.home_whats_new.right());
    assert!(layout.viewport.contains(layout.home_recent_list));
}

// parity: HomePageTests::aScrollingCardKeepsItsTextWidthAndPutsTheBarInItsPadding
#[test]
fn a_scrolling_card_keeps_its_text_width_and_puts_the_bar_in_its_padding() {
    let card_w = 320.0_f32;
    let padding = 16.0_f32;
    let content_h = 180.0_f32;
    let mut scrolled = false;
    let mut still = false;
    for h in (40..=400).step_by(2) {
        let layout = ScrollingCardLayout::compute(card_w, h as f32, padding, content_h);
        assert_eq!(layout.words_width, card_w - 2.0 * padding);
        assert_eq!(layout.scrollbar_visible, layout.scrolls);
        if !layout.scrolls {
            still = true;
            continue;
        }
        scrolled = true;
        assert!(layout.scrollbar_rect.left() >= layout.text_right);
        assert!(layout.scrollbar_rect.right() <= card_w);
    }
    assert!(scrolled && still);
}

// parity: HomePageTests::continueShowsOneStateInOrder
#[test]
fn continue_shows_one_state_in_order() {
    let mut home = HomePageState::new(I18n::bundled());
    assert!(!home.continue_state().visible);

    home.set_session_files(vec![
        "a.ass".to_owned(),
        "b.ass".to_owned(),
        "c.ass".to_owned(),
        "d.ass".to_owned(),
        "e.ass".to_owned(),
    ]);
    let s = home.continue_state();
    assert_eq!(s.shows, "session");
    assert_eq!(s.title, "Continue where you left off");
    assert_eq!(s.line, "5 documents · a.ass, b.ass, c.ass and 2 more");
    assert!(s.show_restore);
    assert_eq!(s.accessible_name, "Continue: Continue where you left off");

    home.set_project(
        "Sprite Fright",
        vec!["01.ass".to_owned(), "02.ass".to_owned()],
    );
    let p = home.continue_state();
    assert_eq!(p.shows, "project");
    assert_eq!(p.title, "Sprite Fright");
    assert_eq!(p.line, "Last tabs: 01.ass, 02.ass");
    assert_eq!(p.reopen_tabs_label, "Reopen last tabs (2)");
    assert!(p.show_last_session);
    assert!(!p.show_restore);

    home.set_offer(StartupOfferSnapshot {
        kind: "ask".to_owned(),
        restorable: true,
        names: vec!["x.ass".to_owned()],
        autosave_count: 0,
    });
    let a = home.continue_state();
    assert_eq!(a.shows, "ask");
    assert_eq!(a.title, "Restore the last session?");
    assert_eq!(a.line, "1 document · x.ass");
    assert!(a.show_always);
    assert!(a.show_restore);
    assert!(!a.show_reopen_tabs);

    home.set_offer(StartupOfferSnapshot {
        kind: "crash".to_owned(),
        restorable: true,
        names: vec!["x.ass".to_owned()],
        autosave_count: 2,
    });
    let c = home.continue_state();
    assert_eq!(c.shows, "crash");
    assert_eq!(c.title, "HikariSub did not close properly");
    assert!(
        c.line
            .ends_with("Unsaved work in 2 documents was autosaved."),
        "{}",
        c.line
    );
    assert_eq!(
        c.border_colour,
        builtin_resolved(BuiltinTheme::Light, &ThemePicks::default())
            .roles
            .warning()
    );
    assert!(c.show_dismiss && c.show_autosaves && c.show_restore);
    assert_eq!(c.restore_label, "Restore session");
    assert_eq!(
        c.accessible_name,
        "Continue: HikariSub did not close properly"
    );
    let layout = home.layout(1366.0, 768.0);
    assert!(layout.continue_dismiss.right() <= layout.continue_autosaves.left());
    assert!(layout.continue_autosaves.right() <= layout.continue_restore.left());

    home.dismiss_continue_offer();
    assert_eq!(home.continue_state().shows, "project");
}

// parity: HomePageTests::whatsNewShowsTwoItemsBesideContinueAndClosesForThisVersion
#[test]
fn whats_new_shows_two_items_beside_continue_and_closes_for_this_version() {
    let mut home = HomePageState::new(I18n::bundled());
    fill_recent(&mut home, 3);
    assert!(home.whats_new_visible());
    assert_eq!(home.whats_new_heading(), "New in 0.1.0-beta.6");
    assert_eq!(home.whats_new_shown_items(1366.0).len(), 4);

    home.set_session_files(vec!["a.ass".to_owned()]);
    assert_eq!(home.whats_new_shown_items(1366.0).len(), 2);

    home.click_whats_new_all();
    assert_eq!(home.all_news_requests(), 1);

    home.click_whats_new_close();
    assert_eq!(
        home.settings().text(ids::HOME_WHATS_NEW_CLOSED),
        "0.1.0-beta.6"
    );
    assert!(!home.whats_new_visible());

    home.set_version("0.1.0-beta.7");
    assert!(home.whats_new_visible());
    assert_eq!(home.whats_new_heading(), "New in 0.1.0-beta.7");
}

// parity: HomePageTests::thePluginsCardFollowsWhatIsInstalledAndWaiting
#[test]
fn the_plugins_card_follows_what_is_installed_and_waiting() {
    let mut home = HomePageState::new(I18n::bundled());
    let empty = home.plugins_card();
    assert_eq!(
        empty.line,
        "Official plugins add formats, presets and themes."
    );
    assert!(empty.show_marketplace);
    assert!(!empty.show_manage);
    assert!(!empty.show_updates_badge);

    home.set_plugins(vec![
        HomePluginEntry {
            id: "com.example.alpha".to_owned(),
            name: "Alpha".to_owned(),
            enabled: true,
            pending_permissions_version: None,
        },
        HomePluginEntry {
            id: "com.example.beta".to_owned(),
            name: "Beta".to_owned(),
            enabled: true,
            pending_permissions_version: None,
        },
        HomePluginEntry {
            id: "com.example.gamma".to_owned(),
            name: "Gamma".to_owned(),
            enabled: true,
            pending_permissions_version: None,
        },
        HomePluginEntry {
            id: "com.example.delta".to_owned(),
            name: "Delta".to_owned(),
            enabled: true,
            pending_permissions_version: None,
        },
        HomePluginEntry {
            id: "com.example.off".to_owned(),
            name: "Off".to_owned(),
            enabled: false,
            pending_permissions_version: None,
        },
    ]);
    let installed = home.plugins_card();
    assert_eq!(installed.line, "4 on · Alpha, Beta, Gamma…");
    assert!(installed.show_manage);
    assert!(!installed.show_update_all);

    home.set_marketplace_updates(2);
    let with_updates = home.plugins_card();
    assert!(with_updates.show_updates_badge);
    assert_eq!(with_updates.updates_badge_text, "2 updates");
    assert!(with_updates.show_update_all);
    assert!(!with_updates.show_manage);
    home.click_plugins_update_all();
    assert_eq!(home.update_all_calls(), 1);

    home.set_plugins(vec![HomePluginEntry {
        id: "com.example.alpha".to_owned(),
        name: "Alpha".to_owned(),
        enabled: true,
        pending_permissions_version: Some("2.0.0".to_owned()),
    }]);
    let review = home.plugins_card();
    assert!(
        review.line.ends_with("1 update asks for more permissions."),
        "{}",
        review.line
    );
    assert!(review.show_review);
    assert!(!review.show_update_all);
    home.click_plugins_review();
    assert_eq!(
        home.plugins_requests(),
        &[("installed".to_owned(), "com.example.alpha".to_owned())]
    );

    assert!(home.set_setting(ids::PLUGINS_CHECK_UPDATES, SettingValue::Bool(false)));
    let off = home.plugins_card();
    assert!(!off.show_updates_badge);
    assert!(off.line.contains("Update checks are off."), "{}", off.line);
    home.activate_plugins_line_link("settings");
    assert_eq!(home.setting_requests(), &[ids::PLUGINS_CHECK_UPDATES]);
}

// parity: HomePageTests::theAiCardShowsWhileAiIsOffUntilClosed
#[test]
fn the_ai_card_shows_while_ai_is_off_until_closed() {
    let mut home = HomePageState::new(I18n::bundled());
    assert!(home.set_setting(ids::AI_OFF, SettingValue::Bool(false)));
    assert!(!home.ai_card_visible());
    assert!(home.set_setting(ids::AI_OFF, SettingValue::Bool(true)));
    assert!(home.ai_card_visible());
    home.click_ai_turn_on();
    assert_eq!(home.ai_turn_on_requests(), 1);
    home.click_ai_close();
    assert!(home.settings().boolean(ids::HOME_AI_CARD_CLOSED));
    assert!(!home.ai_card_visible());
}

// parity: HomePageTests::recentSwitchesBetweenFilesAndProjectsAndKeepsTheChoice
#[test]
fn recent_switches_between_files_and_projects_and_keeps_the_choice() {
    let mut home = HomePageState::new(I18n::bundled());
    fill_recent(&mut home, 2);
    assert!(!home.recent_tab_visible());

    home.set_recent_projects(vec![HomeRecentEntry {
        name: "Sprite Fright".to_owned(),
        path: "/shows/sprite".to_owned(),
    }]);
    assert!(home.recent_tab_visible());
    assert_eq!(home.filtered_recent_rows().len(), 2);

    home.select_recent_tab(1);
    assert_eq!(home.settings().text(ids::HOME_RECENT_TAB), "projects");
    assert_eq!(home.filtered_recent_rows().len(), 1);
    assert_eq!(home.recent_list_accessible_name(), "Recent projects");

    home.set_recent_projects(Vec::new());
    assert!(!home.recent_tab_visible());
    assert_eq!(home.filtered_recent_rows().len(), 2);
}

// parity: HomePageTests::anEmptyListOffersImportsWithoutAFrameAndAFilterSaysWhatItMissed
#[test]
fn an_empty_list_offers_imports_without_a_frame_and_a_filter_says_what_it_missed() {
    let mut home = HomePageState::new(I18n::bundled());
    assert!(home.recent_empty_state_visible());
    assert_eq!(home.recent_box_border_width(), 0.0);
    assert!(!home.filter_visible());
    home.click_empty_import_text();
    home.click_empty_import_settings();
    assert_eq!(
        home.command_requests(),
        &[
            "GLOBAL_IMPORT_TEXT".to_owned(),
            "GLOBAL_IMPORT_LEGACY_SETTINGS".to_owned(),
        ]
    );
    home.take_focus();
    assert_eq!(home.active_focus(), HomeFocusTarget::HomeNew);

    fill_recent(&mut home, 2);
    assert_eq!(home.recent_box_border_width(), 1.0);
    home.set_filter_text("ep03");
    assert!(home.no_match_visible());
    assert_eq!(home.no_match_text(), "Nothing matches “ep03”.");
}

// parity: HomePageTests::theQuickOpenFieldOpensQuickOpenWithWhatIsTyped
#[test]
fn the_quick_open_field_opens_quick_open_with_what_is_typed() {
    let mut home = HomePageState::new(I18n::bundled());
    home.set_focus(HomeFocusTarget::HomeQuickOpen);
    home.handle_key(HomeKey::Char('>'));
    home.handle_key(HomeKey::Return);
    assert_eq!(home.quick_open_requests(), &[">".to_owned(), String::new()]);
    assert_eq!(home.quick_open_keys(), "Ctrl-P");
    home.set_shortcut_labels("", "");
    assert_eq!(home.quick_open_keys(), "");
    assert_eq!(home.open_folder_keys(), "");
}

// parity: HomePageTests::tabGoesThroughThePageInTheSpecsOrder
#[test]
fn tab_goes_through_the_page_in_the_specs_order() {
    let mut home = HomePageState::new(I18n::bundled());
    fill_recent(&mut home, 2);
    home.set_session_files(vec!["a.ass".to_owned()]);
    home.set_focus(HomeFocusTarget::HomeQuickOpen);

    let expected = [
        HomeFocusTarget::HomeNew,
        HomeFocusTarget::HomeOpen,
        HomeFocusTarget::HomeOpenFolder,
        HomeFocusTarget::HomeOpenVideo,
        HomeFocusTarget::HomeMore,
        HomeFocusTarget::HomeContinueRestore,
        HomeFocusTarget::HomeFilter,
        HomeFocusTarget::HomeRecentRow0,
        HomeFocusTarget::WhatsNewClose,
    ];
    for target in expected {
        home.handle_key(HomeKey::Tab);
        assert_eq!(home.active_focus(), target);
    }

    home.set_focus(HomeFocusTarget::HomeOpen);
    home.handle_key(HomeKey::Right);
    assert_eq!(home.active_focus(), HomeFocusTarget::HomeOpenFolder);
    home.handle_key(HomeKey::Left);
    assert_eq!(home.active_focus(), HomeFocusTarget::HomeOpen);

    home.handle_key(HomeKey::CtrlF);
    assert_eq!(home.active_focus(), HomeFocusTarget::HomeFilter);
    home.handle_key(HomeKey::Char('x'));
    assert_eq!(home.filter_text(), "x");
    home.handle_key(HomeKey::Escape);
    assert_eq!(home.filter_text(), "");
    home.handle_key(HomeKey::Escape);
    assert_eq!(home.active_focus(), HomeFocusTarget::HomeRecentList);
}

// parity: HomePageTests::moreOpensItsMenuWithTheCatalogueRow
#[test]
fn more_opens_its_menu_with_the_catalogue_row() {
    let mut home = HomePageState::new(I18n::bundled());
    home.open_more_menu();
    assert!(home.more_menu_open());
    assert_eq!(home.more_catalogue_text(), "New files use no catalogue…");

    assert!(home.set_setting(
        ids::NEW_STYLE_CATALOG,
        SettingValue::Text("Fansub basics".to_owned())
    ));
    assert_eq!(home.more_catalogue_text(), "New files use: Fansub basics…");
    home.trigger_more_catalogue();
    assert_eq!(home.setting_requests(), &[ids::NEW_STYLE_CATALOG]);
}
