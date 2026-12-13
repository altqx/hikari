mod common;

use std::collections::BTreeSet;
use std::fs;
use std::thread;
use std::time::Duration;

use common::{TempDir, TestSigner, pf};
use hikari_plugin_protocol::manifest::Confinement;
use hikari_plugin_protocol::registry::FolderGrantRecord;
use hikari_plugin_runtime::installer::Change;
use hikari_plugin_runtime::package::PackageFile;
use hikari_plugins_ui::manager::{PluginManagerController, load_plugin_icon_theme_folder};

fn sample_pkg(id: &str, version: &str, extra: &str) -> (Vec<u8>, Vec<PackageFile>) {
    let manifest = format!(
        r#"{{"id":"{id}","name":"Sample","version":"{version}","api":1,"main":"lua/main.lua","authors":["Ana"]{extra}}}"#
    );
    let files = vec![
        pf("hikari-plugin.json", manifest.as_bytes()),
        pf("lua/main.lua", b"return {}"),
    ];
    (manifest.into_bytes(), files)
}

// parity: PluginManagerTest::aSignedPackageInstallsUpdatesTurnsOffAndUninstalls
#[test]
fn a_signed_package_installs_updates_turns_off_and_uninstalls() {
    let root = TempDir::new("mgr_signed");
    let mut mgr = PluginManagerController::new(Some(root.path.clone()), 1);
    let signer = TestSigner::numbered(1);
    let key = signer.public_key_line();

    let (bytes1, files1) = sample_pkg(
        "org.example.hello",
        "1.0.0",
        &format!(r#","publicKey":"{key}""#),
    );
    let sig1 = signer.sign(&bytes1, "file:hello.hikariplugin");
    let rev1 = mgr.review_package(&bytes1, files1, Some(&sig1)).unwrap();
    assert_eq!(rev1.change, Change::Install);
    assert!(!rev1.needs_retrust);
    mgr.install_reviewed(&rev1, false).unwrap();

    let (bytes2, files2) = sample_pkg(
        "org.example.hello",
        "1.1.0",
        &format!(r#","publicKey":"{key}""#),
    );
    let sig2 = signer.sign(&bytes2, "file:hello.hikariplugin");
    let rev2 = mgr.review_package(&bytes2, files2, Some(&sig2)).unwrap();
    assert_eq!(rev2.change, Change::Update);
    assert!(!rev2.needs_retrust);
    mgr.install_reviewed(&rev2, false).unwrap();

    mgr.set_enabled("org.example.hello", false).unwrap();
    assert!(!mgr.registry().unwrap()["org.example.hello"].enabled);

    mgr.uninstall("org.example.hello", true).unwrap();
    assert!(!mgr.registry().unwrap().contains_key("org.example.hello"));
}

// parity: PluginManagerTest::aKeyChangeOnUpdateIsRefusedUntilRetrusted
#[test]
fn a_key_change_on_update_is_refused_until_retrusted() {
    let root = TempDir::new("mgr_keychange");
    let mut mgr = PluginManagerController::new(Some(root.path.clone()), 1);
    let s1 = TestSigner::numbered(2);
    let s2 = TestSigner::numbered(3);

    let (b1, f1) = sample_pkg(
        "org.example.pin",
        "1.0.0",
        &format!(r#","publicKey":"{}""#, s1.public_key_line()),
    );
    let rev1 = mgr
        .review_package(&b1, f1, Some(&s1.sign(&b1, "v1")))
        .unwrap();
    mgr.install_reviewed(&rev1, false).unwrap();

    let (b2, f2) = sample_pkg(
        "org.example.pin",
        "2.0.0",
        &format!(r#","publicKey":"{}""#, s2.public_key_line()),
    );
    let rev2 = mgr
        .review_package(&b2, f2, Some(&s2.sign(&b2, "v2")))
        .unwrap();
    let q = PluginManagerController::summarize_install_question(&rev2);
    assert!(q.key_changed);
    assert!(q.needs_retrust);
    assert!(mgr.install_reviewed(&rev2, false).is_err());
    mgr.install_reviewed(&rev2, true).unwrap();
    assert_eq!(mgr.registry().unwrap()["org.example.pin"].version, "2.0.0");
}

// parity: PluginManagerTest::anUnsignedPackageIsUnverifiedAndCannotQuietlyReplaceASignedOne
#[test]
fn an_unsigned_package_is_unverified_and_cannot_quietly_replace_a_signed_one() {
    let root = TempDir::new("mgr_unsigned");
    let mut mgr = PluginManagerController::new(Some(root.path.clone()), 1);
    let s1 = TestSigner::numbered(4);

    let (b1, f1) = sample_pkg(
        "org.example.sig",
        "1.0.0",
        &format!(r#","publicKey":"{}""#, s1.public_key_line()),
    );
    let rev1 = mgr
        .review_package(&b1, f1, Some(&s1.sign(&b1, "v1")))
        .unwrap();
    mgr.install_reviewed(&rev1, false).unwrap();

    let (b2, f2) = sample_pkg("org.example.sig", "1.1.0", "");
    let rev2 = mgr.review_package(&b2, f2, None).unwrap();
    let q = PluginManagerController::summarize_install_question(&rev2);
    assert!(q.unverified);
    assert!(q.needs_retrust);
    assert!(mgr.install_reviewed(&rev2, false).is_err());
}

// parity: PluginManagerTest::refusalsSayWhy
#[test]
fn refusals_say_why() {
    let root = TempDir::new("mgr_refusal");
    let mut mgr = PluginManagerController::new(Some(root.path.clone()), 1);
    let bad = vec![pf("hikari-plugin.json", b"{not json")];
    let err = mgr.review_package(b"{not json", bad, None).unwrap_err();
    let reason = PluginManagerController::refusal_reason(&err);
    assert!(!reason.is_empty());
    assert!(mgr.last_error().is_some());
}

// parity: PluginManagerTest::aPluginWithQmlPanelsSaysItShowsItsOwnPanels
#[test]
fn a_plugin_with_qml_panels_says_it_shows_its_own_panels() {
    let root = TempDir::new("mgr_qml");
    let mut mgr = PluginManagerController::new(Some(root.path.clone()), 1);
    let manifest = r#"{"id":"org.example.qml","name":"QML","version":"1.0.0","api":1,"main":"lua/main.lua","tier":"unrestricted","authors":["Ana"],"contributes":{"panels":[{"id":"board","title":"Board","entry":"ui/index.html"}]}}"#;
    let files = vec![
        pf("hikari-plugin.json", manifest.as_bytes()),
        pf("lua/main.lua", b"return {}"),
        pf("ui/index.html", b"<html></html>"),
    ];
    let rev = mgr
        .review_package(manifest.as_bytes(), files, None)
        .unwrap();
    let q = PluginManagerController::summarize_install_question(&rev);
    assert!(q.shows_own_panels);
    assert!(q.full_trust);
}

// parity: PluginManagerTest::theInstallQuestionNamesProgramsAndWhatTheyReach
#[test]
fn the_install_question_names_programs_and_what_they_reach() {
    let root = TempDir::new("mgr_prog");
    let mut mgr = PluginManagerController::new(Some(root.path.clone()), 1);
    let plat = hikari_plugin_runtime::package::this_platform();
    let manifest = format!(
        r#"{{"id":"org.example.prog","name":"Prog","version":"1.0.0","api":1,"main":"lua/main.lua","authors":["Ana"],"permissions":{{"programs":"Runs helper"}},"contributes":{{"programs":[{{"id":"enc","title":"Encoder","network":true,"platforms":{{"{plat}":{{"path":"bin/enc"}}}}}}]}}}}"#
    );
    let files = vec![
        pf("hikari-plugin.json", manifest.as_bytes()),
        pf("lua/main.lua", b"return {}"),
        pf("bin/enc", b"#!/bin/sh\n"),
    ];
    let rev = mgr
        .review_package(manifest.as_bytes(), files, None)
        .unwrap();
    let q = PluginManagerController::summarize_install_question(&rev);
    assert_eq!(q.programs.len(), 1);
    assert_eq!(q.programs[0].title, "Encoder");
    assert!(q.programs[0].network);
    assert_eq!(q.programs[0].confinement, Confinement::default());
    assert!(q.permission_keys.contains(&"programs".to_owned()));
}

// parity: PluginManagerTest::detailsListWhatAPluginAsksForAddsAndKeeps
#[test]
fn details_list_what_a_plugin_asks_for_adds_and_keeps() {
    let root = TempDir::new("mgr_details");
    let mut mgr = PluginManagerController::new(Some(root.path.clone()), 1);
    let manifest = r#"{"id":"org.example.det","name":"Det","version":"1.0.0","api":1,"main":"lua/main.lua","authors":["Ana"],"permissions":{"background":"Timers","network":{"hosts":["api.example.com"],"reason":"API"}},"contributes":{"commands":[{"id":"go","title":"Go"}]}}"#;
    let files = vec![
        pf("hikari-plugin.json", manifest.as_bytes()),
        pf("lua/main.lua", b"return {}"),
    ];
    let rev = mgr
        .review_package(manifest.as_bytes(), files, None)
        .unwrap();
    mgr.install_reviewed(&rev, false).unwrap();
    let inst = mgr.installer().unwrap();
    let reg = inst.registry().unwrap();
    let m = inst.installed_manifest("org.example.det").unwrap();
    let details = PluginManagerController::summarize_details(
        &m,
        &reg["org.example.det"],
        inst.data_folder("org.example.det"),
    );
    assert!(details.asks_for.contains(&"background".to_owned()));
    assert!(
        details
            .asks_for
            .contains(&"network:api.example.com".to_owned())
    );
    assert!(details.adds.contains(&"command:go".to_owned()));
    assert!(details.keeps_data_dir.ends_with("org.example.det"));
}

// parity: PluginManagerTest::aDataOnlyPackageShowsWhatItAddsAndAsksForNothing
#[test]
fn a_data_only_package_shows_what_it_adds_and_asks_for_nothing() {
    let root = TempDir::new("mgr_data");
    let mut mgr = PluginManagerController::new(Some(root.path.clone()), 1);
    let manifest = r#"{"id":"org.example.theme","name":"Quiet Mint","version":"1.0.0","api":1,"authors":["Ana"],"contributes":{"themes":[{"id":"mint","title":"Mint","type":"dark","path":"themes/mint.json"}]}}"#;
    let files = vec![
        pf("hikari-plugin.json", manifest.as_bytes()),
        pf(
            "themes/mint.json",
            br##"{"type":"dark","roles":{"background":"#111111"}}"##,
        ),
    ];
    let rev = mgr
        .review_package(manifest.as_bytes(), files, None)
        .unwrap();
    let q = PluginManagerController::summarize_install_question(&rev);
    assert!(q.data_only);
    assert!(q.permission_keys.is_empty());
    assert!(q.added_items.contains(&"theme:mint".to_owned()));
}

// parity: PluginManagerTest::aShownPluginThemeIsChoosableUntilItGoes
#[test]
fn a_shown_plugin_theme_is_choosable_until_it_goes() {
    let root = TempDir::new("mgr_theme");
    let mut mgr = PluginManagerController::new(Some(root.path.clone()), 1);
    let manifest = r#"{"id":"org.example.th","name":"Theme","version":"1.0.0","api":1,"authors":["Ana"],"contributes":{"themes":[{"id":"dusk","title":"Dusk","type":"dark","path":"themes/dusk.json"}]}}"#;
    let files = vec![
        pf("hikari-plugin.json", manifest.as_bytes()),
        pf(
            "themes/dusk.json",
            br##"{"type":"dark","roles":{"background":"#111111"}}"##,
        ),
    ];
    let rev = mgr
        .review_package(manifest.as_bytes(), files, None)
        .unwrap();
    mgr.install_reviewed(&rev, false).unwrap();
    assert!(mgr.sync_plugin_themes());
    assert_eq!(mgr.active_themes().len(), 1);
    assert_eq!(mgr.active_themes()[0].id, "dusk");

    mgr.set_enabled("org.example.th", false).unwrap();
    assert!(mgr.sync_plugin_themes());
    assert!(mgr.active_themes().is_empty());
}

// parity: PluginManagerTest::syncingPluginThemesBatchesAndSkipsUnchanged
#[test]
fn syncing_plugin_themes_batches_and_skips_unchanged() {
    let root = TempDir::new("mgr_batch");
    let mut mgr = PluginManagerController::new(Some(root.path.clone()), 1);
    let manifest = r#"{"id":"org.example.bth","name":"Batch","version":"1.0.0","api":1,"authors":["Ana"],"contributes":{"themes":[{"id":"a","title":"A","type":"dark","path":"themes/a.json"},{"id":"b","title":"B","type":"light","path":"themes/b.json"}]}}"#;
    let files = vec![
        pf("hikari-plugin.json", manifest.as_bytes()),
        pf(
            "themes/a.json",
            br##"{"type":"dark","roles":{"background":"#111111"}}"##,
        ),
        pf(
            "themes/b.json",
            br##"{"type":"light","roles":{"background":"#ffffff"}}"##,
        ),
    ];
    let rev = mgr
        .review_package(manifest.as_bytes(), files, None)
        .unwrap();
    mgr.install_reviewed(&rev, false).unwrap();
    assert!(mgr.sync_plugin_themes());
    assert_eq!(mgr.theme_sync_count(), 1);
    assert_eq!(mgr.active_themes().len(), 2);
    assert!(!mgr.sync_plugin_themes());
    assert_eq!(mgr.theme_sync_count(), 1);
}

// parity: PluginManagerTest::addPluginIconsLoadsOnlyDeclaredRolesFromFolder
#[test]
fn add_plugin_icons_loads_only_declared_roles_from_folder() {
    let root = TempDir::new("mgr_icons");
    let folder = root.path.join("icons");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("play.svg"), b"<svg></svg>").unwrap();
    fs::write(folder.join("undeclared.svg"), b"<svg></svg>").unwrap();
    fs::write(folder.join("play.png"), b"not svg").unwrap();

    let allowed = BTreeSet::from(["play".to_owned(), "pause".to_owned()]);
    let theme = load_plugin_icon_theme_folder("org.example.ic", "flat", "Flat", &folder, &allowed);
    assert!(theme.icons.contains_key("play"));
    assert!(!theme.icons.contains_key("undeclared"));
    assert_eq!(theme.icons.len(), 1);
}

// parity: PluginManagerTest::rememberedFoldersAreListedAndCanBeForgotten
#[test]
fn remembered_folders_are_listed_and_can_be_forgotten() {
    let root = TempDir::new("mgr_folders");
    let mut mgr = PluginManagerController::new(Some(root.path.clone()), 1);
    let manifest = r#"{"id":"org.example.f","name":"Files","version":"1.0.0","api":1,"main":"lua/main.lua","authors":["Ana"],"permissions":{"files":[{"id":"scripts","title":"Scripts","writable":false,"reason":"Read"}]}}"#;
    let files = vec![
        pf("hikari-plugin.json", manifest.as_bytes()),
        pf("lua/main.lua", b"return {}"),
    ];
    let rev = mgr
        .review_package(manifest.as_bytes(), files, None)
        .unwrap();
    mgr.install_reviewed(&rev, false).unwrap();
    mgr.installer()
        .unwrap()
        .set_grant(
            "org.example.f",
            "scripts",
            Some(FolderGrantRecord {
                path: root.path.to_string_lossy().into_owned(),
                writable: false,
            }),
        )
        .unwrap();
    assert_eq!(mgr.registry().unwrap()["org.example.f"].grants.len(), 1);
    mgr.forget_folder("org.example.f", "scripts").unwrap();
    assert!(mgr.registry().unwrap()["org.example.f"].grants.is_empty());
}

// parity: PluginManagerTest::anUpdateFromFileTakesOnlyTheSamePlugin
#[test]
fn an_update_from_file_takes_only_the_same_plugin() {
    let root = TempDir::new("mgr_same");
    let mut mgr = PluginManagerController::new(Some(root.path.clone()), 1);
    let (b1, f1) = sample_pkg("org.example.a", "1.0.0", "");
    let rev1 = mgr.review_package(&b1, f1, None).unwrap();
    mgr.install_reviewed(&rev1, false).unwrap();

    let (b2, f2) = sample_pkg("org.example.other", "1.1.0", "");
    let err = mgr
        .review_update_from_file("org.example.a", &b2, f2, None)
        .unwrap_err();
    assert!(err.contains("org.example.other"));
}

// parity: PluginManagerTest::anUnreadablePluginsFileIsReported
#[test]
fn an_unreadable_plugins_file_is_reported() {
    let root = TempDir::new("mgr_badreg");
    fs::write(root.path.join("plugins.json"), b"{corrupt json").unwrap();
    let mut mgr = PluginManagerController::new(Some(root.path.clone()), 1);
    assert!(mgr.registry().is_err());
    assert!(mgr.last_error().is_some());
}

// parity: PluginManagerTest::aDevPluginReloadsWhenItsFilesChange
#[test]
fn a_dev_plugin_reloads_when_its_files_change() {
    let root = TempDir::new("mgr_dev");
    let dev_dir = root.path.join("dev-plugin");
    fs::create_dir_all(dev_dir.join("lua")).unwrap();
    fs::write(
        dev_dir.join("hikari-plugin.json"),
        r#"{"id":"org.example.dev","name":"Dev","version":"1.0.0","api":1,"main":"lua/main.lua","authors":["Ana"]}"#,
    )
    .unwrap();
    fs::write(dev_dir.join("lua/main.lua"), b"return { v = 1 }").unwrap();

    let mut mgr = PluginManagerController::new(Some(root.path.clone()), 1);
    mgr.load_dev(&dev_dir).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&dev_dir, dev_dir.join("loop")).unwrap();
    assert!(mgr.poll_dev_reloads().is_empty());
    #[cfg(unix)]
    let _ = fs::remove_file(dev_dir.join("loop"));

    thread::sleep(Duration::from_millis(20));
    fs::write(
        dev_dir.join("hikari-plugin.json"),
        r#"{"id":"org.example.dev","name":"Dev","version":"1.0.1","api":1,"main":"lua/main.lua","authors":["Ana"]}"#,
    )
    .unwrap();
    let reloaded = mgr.poll_dev_reloads();
    assert_eq!(reloaded, vec!["org.example.dev"]);
    assert_eq!(mgr.registry().unwrap()["org.example.dev"].version, "1.0.1");
}

// parity: PluginManagerTest::withoutAUserFolderNothingInstalls
#[test]
fn without_a_user_folder_nothing_installs() {
    let mut mgr = PluginManagerController::new(None, 1);
    let (b, f) = sample_pkg("org.example.none", "1.0.0", "");
    let err = mgr.review_package(&b, f, None).unwrap_err();
    assert!(PluginManagerController::refusal_reason(&err).contains("user folder"));
}
