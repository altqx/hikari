mod common;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use common::{TempDir, TestSigner, pf};
use hikari_i18n::I18n;
use hikari_minisign::sha256_hex;
use hikari_plugin_protocol::registry::Source;
use hikari_plugin_runtime::marketplace::Listing;
use hikari_plugin_runtime::package::PackageFile;
use hikari_plugins_ui::marketplace::{MarketplaceController, MarketplaceTransport};
use hikari_plugins_ui::runtime::PluginJobEntry;
use hikari_plugins_ui::shell_flow::{
    ActiveFilePrompt, LineMarkSpec, PluginFilePromptState, PluginJobCardView,
    PluginManagerShellFlow, PluginMarksProjection, PluginPromptKind, resolve_save_target,
};

const BASE_URL: &str = "https://marketplace.test";
const SAMPLE_PKG: &[u8] = b"shell-plugin-archive-bytes";

#[derive(Default)]
struct StubTransport {
    routes: Mutex<BTreeMap<String, Result<Vec<u8>, String>>>,
    requests: Arc<Mutex<Vec<String>>>,
}

impl StubTransport {
    fn set(&self, url: impl Into<String>, body: Vec<u8>) {
        self.routes.lock().unwrap().insert(url.into(), Ok(body));
    }

    fn requests(&self) -> Vec<String> {
        self.requests.lock().unwrap().clone()
    }
}

impl MarketplaceTransport for StubTransport {
    fn get(&self, url: &str, max_bytes: usize) -> Result<Vec<u8>, String> {
        self.requests.lock().unwrap().push(url.to_owned());
        let guard = self.routes.lock().unwrap();
        let Some(entry) = guard.get(url) else {
            return Err(format!("404 {url}"));
        };
        let bytes = entry.clone()?;
        if bytes.len() > max_bytes {
            return Err("exceeded download cap".to_owned());
        }
        Ok(bytes)
    }
}

fn pkg_files(id: &str, name: &str, version: &str, api: i64, extra: &str) -> Vec<PackageFile> {
    let manifest = format!(
        r#"{{"id":"{id}","name":"{name}","version":"{version}","api":{api},"main":"lua/main.lua","authors":["Ana Fansubs"]{extra}}}"#
    );
    vec![
        pf("hikari-plugin.json", manifest.as_bytes()),
        pf("lua/main.lua", b"return {}"),
    ]
}

fn listed_pkg_files(listing: &Listing, name: &str, version: &str, extra: &str) -> Vec<PackageFile> {
    let merged = format!(r#","publicKey":"{}"{extra}"#, listing.public_key.text());
    pkg_files(&listing.id, name, version, 1, &merged)
}

fn ver_json(version: &str, name: &str, tier: &str, bytes: &[u8], url: &str) -> String {
    let sha = sha256_hex(bytes);
    let size = bytes.len();
    format!(
        r#"{{"version":"{version}","api":1,"tier":"{tier}","name":"{name}","summary":"Plugin summary","license":"MIT","authors":["Ana Fansubs"],"permissions":{{}},"url":"{url}","sha256":"{sha}","size":{size},"published":"2026-11-01T10:00:00Z","readme":"https://marketplace.test/readme.md"}}"#
    )
}

fn mount_marketplace(
    transport: &StubTransport,
    market: &TestSigner,
    author: &TestSigner,
) -> String {
    let hello_v11 = ver_json(
        "1.1.0",
        "Hello",
        "restricted",
        SAMPLE_PKG,
        &format!("{BASE_URL}/p/com.example.hello/1.1.0.hikariplugin"),
    );
    let hello_v10 = ver_json(
        "1.0.0",
        "Hello",
        "restricted",
        SAMPLE_PKG,
        &format!("{BASE_URL}/p/com.example.hello/1.0.0.hikariplugin"),
    );
    let native_v10 = ver_json(
        "1.0.0",
        "Native Tools",
        "unrestricted",
        SAMPLE_PKG,
        &format!("{BASE_URL}/p/com.example.native/1.0.0.hikariplugin"),
    );
    let key = author.public_key_line();
    let plugins = format!(
        r#"{{"id":"com.example.hello","author":"ana","authorName":"Ana Fansubs","repo":"https://github.com/ana/hello","publicKey":"{key}","categories":["Timing"],"versions":[{hello_v11},{hello_v10}]}},{{"id":"com.example.native","author":"ana","authorName":"Ana Fansubs","repo":"https://github.com/ana/native","publicKey":"{key}","categories":["Timing"],"versions":[{native_v10}]}}"#
    );
    let body = format!(
        r#"{{"format":1,"serial":2,"generated":"2026-11-02T10:00:00Z","apiVersions":{{"1":"1.0.0"}},"featured":[],"plugins":[{plugins}]}}"#
    );
    let sig = market.sign(
        body.as_bytes(),
        "file:index.json serial:2 generated:2026-11-02T10:00:00Z",
    );
    transport.set(format!("{BASE_URL}/index.json"), body.into_bytes());
    transport.set(format!("{BASE_URL}/index.json.minisig"), sig.into_bytes());
    transport.set(
        format!("{BASE_URL}/p/com.example.hello/1.1.0.hikariplugin"),
        SAMPLE_PKG.to_vec(),
    );
    transport.set(
        format!("{BASE_URL}/p/com.example.native/1.0.0.hikariplugin"),
        SAMPLE_PKG.to_vec(),
    );
    let svg = b"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24'><circle cx='12' cy='12' r='8'/></svg>".to_vec();
    let icon_url = format!("{BASE_URL}/m/icon.svg");
    transport.set(&icon_url, svg);
    icon_url
}

// parity: ShellTest::pluginJobsAndRowMarksShowInTheShell
#[test]
fn plugin_jobs_and_row_marks_show_in_the_shell() {
    let i18n = I18n::bundled();
    let job = PluginJobEntry {
        id: "j1".to_owned(),
        plugin_id: "example.chains".to_owned(),
        plugin_name: "Chains".to_owned(),
        title: "Finding keyframes".to_owned(),
        progress: Some(0.42),
        message: "Frame 1008 of 2400".to_owned(),
        cancelling_since: None,
        last_update: Instant::now(),
        coalesced_updates: 0,
    };
    let card = PluginJobCardView::from_job(&job, &i18n);
    assert_eq!(card.title, "Chains: Finding keyframes");
    assert_eq!(card.message, "Frame 1008 of 2400");
    assert!(!card.indeterminate);
    assert_eq!(card.progress, Some(0.42));
    assert_eq!(card.progress_a11y_name, "Progress");
    assert!((card.fill_width(200.0) - 84.0).abs() < 0.01);

    let mut marks = PluginMarksProjection::default();
    marks.set_marks(
        "example.chains",
        "Chains",
        10,
        "episode.ass",
        vec![
            LineMarkSpec {
                line_id: 1,
                colour: "warning".to_owned(),
                tooltip: "Changed since v1.0".to_owned(),
            },
            LineMarkSpec {
                line_id: 2,
                colour: "danger".to_owned(),
                tooltip: "Removed in v1.1".to_owned(),
            },
        ],
    );
    marks.set_marks(
        "example.other",
        "Other",
        10,
        "episode.ass",
        vec![LineMarkSpec {
            line_id: 2,
            colour: "accent".to_owned(),
            tooltip: "Needs a check".to_owned(),
        }],
    );

    let state_row2 = marks.row_state_text(10, 2, &i18n);
    assert_eq!(state_row2.matches("marked by").count(), 2);
    assert!(state_row2.contains("marked by Chains: Removed in v1.1"));
    assert!(state_row2.contains("marked by Other: Needs a check"));
    assert_eq!(marks.documents_marked_by("example.chains"), vec![10]);
    assert_eq!(
        marks
            .plugin_document_summary("example.chains", 10, &i18n)
            .as_deref(),
        Some("Marks 2 lines in episode.ass")
    );
}

// parity: ShellTest::pluginsInstallFromTheAutomationMenu
#[test]
fn plugins_install_from_the_automation_menu() {
    let i18n = I18n::bundled();
    let root = TempDir::new("shell_install");
    let key_a = TestSigner::numbered(1);
    let key_b = TestSigner::numbered(2);

    let mut flow = PluginManagerShellFlow::new(Some(root.path.clone()), 1);
    assert!(!flow.is_open());
    flow.open_from_automation_menu();
    assert!(flow.is_open());
    assert!(flow.shows_empty_state());

    let extra_a = format!(r#","publicKey":"{}""#, key_a.public_key_line());
    let files_v1 = pkg_files("com.example.hello", "Hello", "1.0.0", 1, &extra_a);
    let sig_v1 = key_a.sign(SAMPLE_PKG, "v1");
    flow.review_file(SAMPLE_PKG, files_v1, Some(&sig_v1), &i18n);
    let prompt = flow.active_prompt().unwrap();
    assert_eq!(prompt.kind, PluginPromptKind::Install);
    assert_eq!(prompt.title, "Install plugin");
    assert_eq!(prompt.text, "Install “Hello” 1.0.0?");
    flow.answer_prompt(true, false).unwrap();
    assert!(!flow.shows_empty_state());

    let actions = flow.row_actions("com.example.hello", None, &i18n).unwrap();
    assert_eq!(
        actions.trust_label,
        format!("Unverified, signed by key {}", key_a.public.id_text())
    );
    assert_eq!(actions.enabled_label, "On");

    assert!(!flow.toggle_enabled("com.example.hello").unwrap());
    let actions = flow.row_actions("com.example.hello", None, &i18n).unwrap();
    assert_eq!(actions.enabled_label, "Off");

    let extra_b = format!(r#","publicKey":"{}""#, key_b.public_key_line());
    let files_v2 = pkg_files("com.example.hello", "Hello", "2.0.0", 1, &extra_b);
    let sig_v2 = key_b.sign(SAMPLE_PKG, "v2");
    flow.review_file(SAMPLE_PKG, files_v2, Some(&sig_v2), &i18n);
    let prompt = flow.active_prompt().unwrap();
    assert_eq!(prompt.kind, PluginPromptKind::Update);
    assert_eq!(prompt.text, "Update “Hello” from 1.0.0 to 2.0.0?");
    assert!(prompt.detail.starts_with(&format!(
        "The signing key changed. The installed copy was signed by key {}, and this one by key {}.",
        key_a.public.id_text(),
        key_b.public.id_text()
    )));
    flow.answer_prompt(false, false).unwrap();
    assert_eq!(
        flow.manager_mut().registry().unwrap()["com.example.hello"].version,
        "1.0.0"
    );

    let files_api99 = pkg_files("com.example.future", "Future", "1.0.0", 99, "");
    flow.review_file(SAMPLE_PKG, files_api99, None, &i18n);
    let prompt = flow.active_prompt().unwrap();
    assert_eq!(prompt.kind, PluginPromptKind::Refusal);
    assert_eq!(prompt.title, "Plugin not installed");
    assert_eq!(
        prompt.text,
        "This plugin needs Hikari API 99, and this HikariSub has API 1. Update HikariSub to install it."
    );
    flow.answer_prompt(false, false).unwrap();

    flow.request_uninstall("com.example.hello", "Hello", &i18n);
    let prompt = flow.active_prompt().unwrap();
    assert_eq!(prompt.kind, PluginPromptKind::Uninstall);
    assert_eq!(prompt.title, "Uninstall plugin");
    assert_eq!(prompt.text, "Uninstall “Hello”?");
    flow.answer_prompt(true, true).unwrap();
    assert!(flow.shows_empty_state());
    assert!(!root.path.join("plugins/com.example.hello").exists());
}

// parity: ShellTest::theMarketplaceInstallsAndMovesListedPlugins
#[test]
fn the_marketplace_installs_and_moves_listed_plugins() {
    let i18n = I18n::bundled();
    let root = TempDir::new("shell_mp_move");
    let market = TestSigner::numbered(9);
    let author = TestSigner::numbered(7);
    let transport = StubTransport::default();
    let icon_url = mount_marketplace(&transport, &market, &author);

    let mut flow = PluginManagerShellFlow::new(Some(root.path.clone()), 1);
    let extra_a = format!(r#","publicKey":"{}""#, author.public_key_line());
    let files_v1 = pkg_files("com.example.hello", "Hello", "1.0.0", 1, &extra_a);
    let sig_v1 = author.sign(SAMPLE_PKG, "v1");
    flow.review_file(SAMPLE_PKG, files_v1, Some(&sig_v1), &i18n);
    flow.answer_prompt(true, false).unwrap();

    let mut mp = MarketplaceController::new(
        Some(BASE_URL.to_owned()),
        market.public,
        Some(root.path.join("serial.txt")),
        1,
        "1.0.0",
    );
    mp.refresh(&transport).unwrap();
    assert_eq!(transport.requests().len(), 2);

    flow.show_plugin("com.example.hello");
    let actions = flow
        .row_actions("com.example.hello", Some(&mp), &i18n)
        .unwrap();
    assert!(actions.show_move_bar);

    let hello_listing = mp.localized_listing("com.example.hello").unwrap();
    let v11 = hello_listing
        .versions
        .iter()
        .find(|v| v.version == "1.1.0")
        .unwrap();
    flow.begin_listed_install(
        &hello_listing,
        v11,
        listed_pkg_files(&hello_listing, "Hello", "1.1.0", ""),
        true,
        &i18n,
    );
    let prompt = flow.active_prompt().unwrap();
    assert_eq!(prompt.text, "Update “Hello” from 1.0.0 to 1.1.0?");
    assert!(
        prompt
            .detail
            .starts_with("Signed by Ana Fansubs and checked against the marketplace.")
    );
    flow.answer_prompt(true, false).unwrap();

    let reg = flow.manager_mut().registry().unwrap();
    assert_eq!(reg["com.example.hello"].source, Source::Marketplace);
    let actions = flow
        .row_actions("com.example.hello", Some(&mp), &i18n)
        .unwrap();
    assert_eq!(actions.trust_label, "From the marketplace");
    assert!(!actions.show_move_bar);

    let media_before = transport
        .requests()
        .iter()
        .filter(|u| u.contains("/m/"))
        .count();
    assert_eq!(media_before, 0);
    assert!(mp.fetch_media(&transport, &icon_url, false).is_ok());

    let native_listing = mp.localized_listing("com.example.native").unwrap();
    let native_v1 = &native_listing.versions[0];
    flow.begin_listed_install(
        &native_listing,
        native_v1,
        listed_pkg_files(
            &native_listing,
            "Native Tools",
            "1.0.0",
            r#","tier":"unrestricted""#,
        ),
        true,
        &i18n,
    );
    let prompt = flow.active_prompt().unwrap();
    assert_eq!(prompt.text, "Install “Native Tools” 1.0.0?");
    assert!(prompt.detail.starts_with(
        "Install it only if you trust Ana Fansubs. It gets full access to your computer."
    ));
    flow.answer_prompt(false, false).unwrap();
    assert_eq!(flow.manager_mut().registry().unwrap().len(), 1);
}

// parity: ShellTest::marketplacePluginsRollBackHoldAndRevoke
#[test]
fn marketplace_plugins_roll_back_hold_and_revoke() {
    let i18n = I18n::bundled();
    let root = TempDir::new("shell_mp_rb");
    let market = TestSigner::numbered(9);
    let author = TestSigner::numbered(7);
    let transport = StubTransport::default();
    let _ = mount_marketplace(&transport, &market, &author);

    let mut flow = PluginManagerShellFlow::new(Some(root.path.clone()), 1);
    let extra_a = format!(r#","publicKey":"{}""#, author.public_key_line());
    let files_v1 = pkg_files("com.example.hello", "Hello", "1.0.0", 1, &extra_a);
    let sig_v1 = author.sign(SAMPLE_PKG, "v1");
    flow.review_file(SAMPLE_PKG, files_v1, Some(&sig_v1), &i18n);
    flow.answer_prompt(true, false).unwrap();

    let mut mp = MarketplaceController::new(
        Some(BASE_URL.to_owned()),
        market.public,
        Some(root.path.join("serial.txt")),
        1,
        "1.0.0",
    );
    mp.refresh(&transport).unwrap();
    let before = flow
        .row_actions("com.example.hello", Some(&mp), &i18n)
        .unwrap();
    assert!(!before.show_rollback);
    assert!(!before.show_auto_update);

    let listing = mp.localized_listing("com.example.hello").unwrap();
    let v11 = listing
        .versions
        .iter()
        .find(|v| v.version == "1.1.0")
        .unwrap();
    flow.begin_listed_install(
        &listing,
        v11,
        listed_pkg_files(&listing, "Hello", "1.1.0", ""),
        true,
        &i18n,
    );
    flow.answer_prompt(true, false).unwrap();

    let after_move = flow
        .row_actions("com.example.hello", Some(&mp), &i18n)
        .unwrap();
    assert!(after_move.show_rollback);
    assert!(after_move.show_auto_update);
    assert_eq!(
        after_move.rollback_label.as_deref(),
        Some("Roll back to 1.0.0")
    );

    flow.clear_toasts();
    let rb_toast = flow
        .rollback_with_toast("com.example.hello", "Hello", &mut mp, &i18n)
        .unwrap();
    assert_eq!(rb_toast.title, "Hello rolled back to 1.0.0");
    assert_eq!(
        rb_toast.body,
        "Automatic updates skip the version you left."
    );
    assert_eq!(
        flow.manager_mut().registry().unwrap()["com.example.hello"].version,
        "1.0.0"
    );

    let restored = flow.undo_rollback("com.example.hello", &mut mp).unwrap();
    assert_eq!(restored, "1.1.0");

    flow.manager()
        .installer()
        .unwrap()
        .edit("com.example.hello", |p| p.held = "1.3.0".to_owned())
        .unwrap();
    let held_view = flow
        .row_actions("com.example.hello", Some(&mp), &i18n)
        .unwrap();
    assert!(held_view.show_held_bar);
    assert_eq!(held_view.state_label, "1.3.0 waits for you");

    let rev_toast = flow
        .apply_revocation_with_toast(
            "com.example.hello",
            "Hello",
            "1.1.0",
            "Leaked a token",
            "1.0.0",
            &i18n,
        )
        .unwrap();
    assert_eq!(
        rev_toast.body,
        "The marketplace revoked version 1.1.0: Leaked a token."
    );
    let rev_view = flow
        .row_actions("com.example.hello", Some(&mp), &i18n)
        .unwrap();
    assert!(rev_view.show_revoked_bar);
    assert!(!rev_view.show_held_bar);
    assert!(!rev_view.show_rollback);
    assert!(!rev_view.enabled_interactive);
    assert_eq!(
        rev_view.install_last_good_label.as_deref(),
        Some("Install 1.0.0")
    );
    assert_eq!(rev_view.state_label, "Revoked");
}

// parity: ShellTest::aPluginsFolderQuestionOffersToRememberIt
#[test]
fn a_plugins_folder_question_offers_to_remember_it() {
    let i18n = I18n::bundled();
    let mut prompts = PluginFilePromptState::default();
    let q = prompts.ask_folder(
        "com.example.glossary",
        "Glossary",
        "Glossary folder",
        false,
        &i18n,
    );
    assert_eq!(q.title, "Glossary");
    assert_eq!(
        q.text,
        "Glossary asks for a folder to read: Glossary folder"
    );
    assert!(q.remember_checked);
    assert_eq!(q.remember_label, "Remember this folder for Glossary");
    assert!(prompts.has_pending_request());

    prompts.cancel();
    assert!(!prompts.has_pending_request());
}

// parity: ShellTest::aPluginSaveShowsTheSuggestedName
#[test]
fn a_plugin_save_shows_the_suggested_name() {
    let dir = TempDir::new("shell_save_suggested");
    let mut prompts = PluginFilePromptState::default();
    let save = prompts.ask_save(
        "com.example.keyframes",
        "Save keyframes",
        dir.path.clone(),
        "keyframes.txt",
        vec!["Keyframes (*.txt)".to_owned()],
    );
    assert_eq!(save.input_text, "keyframes.txt");
    assert!(matches!(prompts.active(), Some(ActiveFilePrompt::Save(_))));

    let chosen = prompts.accept_save().unwrap();
    assert_eq!(
        chosen.file_name().and_then(|s| s.to_str()),
        Some("keyframes.txt")
    );
    assert_eq!(chosen, dir.path.join("keyframes.txt"));
    assert!(!prompts.has_pending_request());
}

// parity: ShellTest::aPluginSaveTakesATypedAbsolutePathAsIs
#[test]
fn a_plugin_save_takes_a_typed_absolute_path_as_is() {
    let dir = TempDir::new("shell_save_base");
    let elsewhere = TempDir::new("shell_save_elsewhere");
    let typed = elsewhere.path.join("cuts.txt");
    let typed_str = typed.to_string_lossy().into_owned();

    let mut prompts = PluginFilePromptState::default();
    let save = prompts.ask_save(
        "com.example.keyframes",
        "Save keyframes",
        dir.path.clone(),
        "keyframes.txt",
        vec!["Keyframes (*.txt)".to_owned()],
    );
    assert_eq!(save.input_text, "keyframes.txt");
    assert!(prompts.set_save_input(&typed_str));

    let chosen = prompts.accept_save().unwrap();
    assert_eq!(chosen, typed);
    assert!(!prompts.has_pending_request());

    assert_eq!(
        resolve_save_target(&dir.path, "../escape.txt"),
        Err("invalid_relative_path")
    );
    assert_eq!(resolve_save_target(&dir.path, "   "), Err("invalid_path"));

    #[cfg(unix)]
    {
        let real = elsewhere.path.join("real.txt");
        std::fs::write(&real, b"data").unwrap();
        let link = elsewhere.path.join("link.txt");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert_eq!(
            resolve_save_target(&dir.path, link.to_str().unwrap()),
            Err("symlink_target_refused")
        );
    }
}
