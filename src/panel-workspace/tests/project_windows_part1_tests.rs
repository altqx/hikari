use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use hikari_i18n::I18n;
use hikari_panel_workspace::{
    ExportStepConfig, ProjectSessionFile, ProjectSessionWindow, ProjectWindowsCoordinator,
    ShellWindowId, SkillProblem, builtin_skills, canonical_existing_dir, check_skill,
    read_project_session_json, write_project_session_json,
};
use hikari_settings::{SettingValue, WindowId, ids};
use hikari_shell::WindowRequest;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(1);

struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn new(prefix: &str) -> Self {
        let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let path = std::env::temp_dir().join(format!("hikari-proj1-{prefix}-{pid}-{seq}"));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn file(&self, rel: &str) -> PathBuf {
        self.path.join(rel)
    }

    fn folder(&self, name: &str, with_hikari: bool) -> PathBuf {
        let p = self.path.join(name);
        fs::create_dir_all(&p).expect("create folder");
        if with_hikari {
            fs::create_dir_all(p.join(".hikari")).expect("create .hikari");
        }
        p
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn write_all(path: &Path, content: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent");
    }
    let mut f = File::create(path).expect("create file");
    f.write_all(content.as_bytes()).expect("write file");
}

fn write_ass(path: &Path, text: &str) -> PathBuf {
    let content = format!(
        "[Script Info]\nScriptType: v4.00+\n\n\
         [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{text}\n"
    );
    write_all(path, &content);
    path.to_path_buf()
}

fn canonical(path: &Path) -> PathBuf {
    canonical_existing_dir(path).expect("canonical dir")
}

fn skill_md(desc: &str) -> String {
    format!("---\ndescription: {desc}\n---\n\nBody.\n")
}

// parity: ProjectWindowsTests::theSkillsListIsTheWindowsProjectOverMineOverBuiltIn
#[test]
fn the_skills_list_is_the_windows_project_over_mine_over_built_in() {
    let dir = TempDirGuard::new("skills-precedence");
    let user_folder = dir.file("user");
    fs::create_dir_all(&user_folder).expect("create user dir");
    let mine = user_folder.join("ai/skills");
    write_all(&mine.join("signs/SKILL.md"), &skill_md("Mine."));
    write_all(&mine.join("typesetting/SKILL.md"), &skill_md("Our way."));
    write_all(&mine.join("notes/SKILL.md"), "no frontmatter");

    let show = dir.folder("Show S02", true);
    write_all(
        &show.join(".hikari/skills/signs/SKILL.md"),
        &skill_md("The show's signs."),
    );
    write_all(
        &show.join(".hikari/skills/honorifics/SKILL.md"),
        &skill_md("Honorifics."),
    );

    let mut coord =
        ProjectWindowsCoordinator::new(&user_folder, dir.file("Dictionary"), I18n::bundled());
    assert_eq!(coord.user_folder(), user_folder.as_path());

    let groups = coord.skills_groups(ShellWindowId(0));
    assert_eq!(groups.len(), 2);
    let summary = |g: &str| -> Vec<String> {
        groups
            .iter()
            .find(|grp| grp.group == g)
            .unwrap()
            .rows
            .iter()
            .map(|r| format!("{}:{}", r.name, r.status.as_str()))
            .collect()
    };
    assert_eq!(
        summary("mine"),
        vec!["notes:broken", "signs:offered", "typesetting:offered"]
    );
    assert_eq!(
        summary("builtin"),
        vec![
            "karaoke-templater:offered",
            "translation:offered",
            "typesetting:hidden"
        ]
    );
    let notes_problem = &groups.iter().find(|g| g.group == "mine").unwrap().rows[0].problem;
    assert_eq!(
        notes_problem,
        "SKILL.md doesn’t start with frontmatter (---)."
    );

    assert!(coord.open_folder(&show, ShellWindowId(0)).ok);
    let groups = coord.skills_groups(ShellWindowId(0));
    assert_eq!(groups.len(), 3);
    assert_eq!(groups[0].group, "project");
    assert_eq!(
        groups[0].folder,
        PathBuf::from("Show S02")
            .join(".hikari")
            .join("skills")
            .to_string_lossy()
    );
    let summary2 = |g: &str| -> Vec<String> {
        groups
            .iter()
            .find(|grp| grp.group == g)
            .unwrap()
            .rows
            .iter()
            .map(|r| format!("{}:{}", r.name, r.status.as_str()))
            .collect()
    };
    assert_eq!(
        summary2("project"),
        vec!["honorifics:offered", "signs:offered"]
    );
    assert_eq!(
        summary2("mine"),
        vec!["notes:broken", "signs:hidden", "typesetting:offered"]
    );
}

// parity: ProjectWindowsTests::theBuiltInSkillsAreTheSidecarsOwn
#[test]
fn the_built_in_skills_are_the_sidecars_own() {
    let i18n = I18n::bundled();
    let skills_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../ai-sidecar/skills");
    let mut dirs: Vec<String> = fs::read_dir(&skills_root)
        .expect("read sidecar skills dir")
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| e.file_name().to_str().map(str::to_owned))
        .collect();
    dirs.sort();
    let mut source = Vec::new();
    for name in dirs {
        let bytes = fs::read(skills_root.join(&name).join("SKILL.md")).expect("read SKILL.md");
        let checked = check_skill(&name, &bytes, &i18n);
        assert_eq!(checked.problem, SkillProblem::None);
        source.push(format!("{}={}", checked.name, checked.description));
    }
    let compiled: Vec<String> = builtin_skills(&i18n)
        .into_iter()
        .map(|s| format!("{}={}", s.name, s.description))
        .collect();
    assert!(!source.is_empty());
    assert_eq!(compiled, source);
}

// parity: ProjectWindowsTests::openProjectFolderMakesTheProjectsSkillsFolder
#[test]
fn open_project_folder_makes_the_projects_skills_folder() {
    let dir = TempDirGuard::new("skills-open-dir");
    let mut coord =
        ProjectWindowsCoordinator::new(dir.file("user"), dir.file("Dictionary"), I18n::bundled());
    assert!(!coord.open_project_skills_folder(ShellWindowId(0)));

    let show = dir.folder("Show S03", true);
    assert!(coord.open_folder(&show, ShellWindowId(0)).ok);
    assert!(coord.open_project_skills_folder(ShellWindowId(0)));
    let expected = canonical(&show).join(".hikari").join("skills");
    assert!(expected.is_dir());
    assert_eq!(coord.opened_external_urls(), &[expected]);
}

// parity: ProjectWindowsTests::aWindowRowKeepsItsProject
#[test]
fn a_window_row_keeps_its_project() {
    let i18n = I18n::bundled();
    let session = ProjectSessionFile {
        version: 1,
        program: "HikariSub".to_owned(),
        closed: true,
        windows: vec![
            ProjectSessionWindow { project: None },
            ProjectSessionWindow {
                project: Some("/subs/Show S01".to_owned()),
            },
        ],
        tabs: Vec::new(),
    };
    let bytes = write_project_session_json(&session);
    let val: serde_json::Value = serde_json::from_slice(&bytes).expect("json");
    assert!(val.get("project").is_none());
    let rows = val.get("windows").and_then(|v| v.as_array()).unwrap();
    assert_eq!(rows.len(), 2);
    assert!(rows[0].get("project").is_none());
    assert_eq!(
        rows[1].get("project").and_then(|v| v.as_str()),
        Some("/subs/Show S01")
    );
    let parsed = read_project_session_json(&bytes, &i18n).expect("round-trip");
    assert_eq!(parsed.windows, session.windows);

    let err = read_project_session_json(
        br#"{"version":1,"program":"HikariSub","windows":[{"project":5}],"tabs":[]}"#,
        &i18n,
    )
    .expect_err("wrong type must fail");
    assert_eq!(err.message, "Window 1: “project” has the wrong type.");
}

// parity: ProjectWindowsTests::aSessionGivesEachWindowItsProjectBack
#[test]
fn a_session_gives_each_window_its_project_back() {
    let dir = TempDirGuard::new("session-project-back");
    let mut coord =
        ProjectWindowsCoordinator::new(dir.file("user"), dir.file("Dictionary"), I18n::bundled());
    let show = dir.folder("show", false);
    assert!(coord.open_folder(&show, ShellWindowId(0)).ok);
    coord
        .open_file(write_ass(&show.join("ep01.ass"), "one"))
        .expect("open");

    let saved = dir.file("projects.hksession");
    let session = coord.save_project_session(&saved).expect("save session");
    assert_eq!(session.windows.len(), 1);
    assert_eq!(
        session.windows[0].project.as_deref(),
        Some(canonical(&show).to_string_lossy().as_ref())
    );

    assert!(coord.review_close_project(ShellWindowId(0)).is_empty());
    assert!(coord.finish_close_project(ShellWindowId(0)));
    assert!(coord.window_tab_titles(ShellWindowId(0)).is_empty());
    assert!(coord.project_root(ShellWindowId(0)).is_none());

    coord.load_project_session(&saved).expect("load session");
    assert_eq!(coord.window_tab_titles(ShellWindowId(0)), vec!["ep01.ass"]);
    assert_eq!(
        coord.project_root(ShellWindowId(0)),
        Some(canonical(&show).as_path())
    );

    let gone_session = dir.file("gone.hksession");
    let gone_dir = dir.file("gone");
    write_all(
        &gone_session,
        &serde_json::json!({
            "version": 1,
            "windows": [{ "project": gone_dir.to_string_lossy() }],
            "tabs": []
        })
        .to_string(),
    );
    coord
        .load_project_session(&gone_session)
        .expect("load gone");
    assert!(coord.project_root(ShellWindowId(0)).is_none());
}

// parity: ProjectWindowsTests::anEmptyWindowTakesTheFolder
#[test]
fn an_empty_window_takes_the_folder() {
    let dir = TempDirGuard::new("empty-takes-folder");
    let mut coord =
        ProjectWindowsCoordinator::new(dir.file("user"), dir.file("Dictionary"), I18n::bundled());
    let show = dir.folder("Show S01", false);

    let opened = coord.open_folder(&show, ShellWindowId(0));
    assert!(opened.ok);
    assert_eq!(opened.window, ShellWindowId(0));
    assert_eq!(
        coord.project_root(ShellWindowId(0)),
        Some(canonical(&show).as_path())
    );
    assert_eq!(coord.window_title(ShellWindowId(0)), "Show S01 - HikariSub");
    assert!(
        coord
            .window(ShellWindowId(0))
            .unwrap()
            .close_project_enabled()
    );
    let recent = coord.recent_projects();
    assert_eq!(recent.len(), 1);
    assert_eq!(recent[0].path, canonical(&show));

    coord
        .open_file(write_ass(&show.join("ep01.ass"), "one"))
        .expect("open");
    assert_eq!(
        coord.window_title(ShellWindowId(0)),
        "ep01.ass - Show S01 - HikariSub"
    );
}

// parity: ProjectWindowsTests::anOpenProjectComesToTheFrontAndABusyWindowOpensANewOne
#[test]
fn an_open_project_comes_to_the_front_and_a_busy_window_opens_a_new_one() {
    let dir = TempDirGuard::new("open-front-busy-new");
    let mut coord =
        ProjectWindowsCoordinator::new(dir.file("user"), dir.file("Dictionary"), I18n::bundled());
    coord
        .open_file(write_ass(&dir.file("loose.ass"), "loose"))
        .expect("open loose");

    let show = dir.folder("show", false);
    let opened = coord.open_folder(&show, ShellWindowId(0));
    assert!(opened.ok);
    assert_ne!(opened.window, ShellWindowId(0));
    assert!(!opened.brought_to_front);
    assert_eq!(
        coord.project_root(opened.window),
        Some(canonical(&show).as_path())
    );
    assert!(coord.project_root(ShellWindowId(0)).is_none());

    assert!(coord.activate_window(ShellWindowId(0)));
    let again = coord.open_folder(&show, ShellWindowId(0));
    assert!(again.ok);
    assert_eq!(again.window, opened.window);
    assert!(again.brought_to_front);
    assert_eq!(coord.active_window(), opened.window);
}

// parity: ProjectWindowsTests::aTabMovedIntoAProjectWindowNamesTheProject
#[test]
fn a_tab_moved_into_a_project_window_names_the_project() {
    let dir = TempDirGuard::new("move-tab-project");
    let mut coord =
        ProjectWindowsCoordinator::new(dir.file("user"), dir.file("Dictionary"), I18n::bundled());
    let loose = coord
        .open_file(write_ass(&dir.file("loose.ass"), "loose"))
        .expect("open");
    coord
        .open_file(write_ass(&dir.file("kept.ass"), "kept"))
        .expect("open");

    let other = coord
        .open_folder(&dir.folder("Show S01", false), ShellWindowId(0))
        .window;
    assert_ne!(other, ShellWindowId(0));
    assert!(coord.move_tab(loose, other));
    assert_eq!(coord.tab_joined_events().len(), 1);
    assert_eq!(coord.tab_joined_events()[0].0, other);
    assert!(
        coord
            .window(other)
            .unwrap()
            .toasts
            .contains(&"This tab now uses the project Show S01.".to_owned())
    );

    assert!(coord.move_tab(loose, ShellWindowId(0)));
    let third = coord.move_tab_to_new_window(loose).expect("new window");
    assert_ne!(third, ShellWindowId(0));
    assert_eq!(coord.tab_joined_events().len(), 1);
}

// parity: ProjectWindowsTests::mediaSettingsReachEveryWindowNotOnlyTheActiveOne
#[test]
fn media_settings_reach_every_window_not_only_the_active_one() {
    let dir = TempDirGuard::new("media-settings-all");
    let mut coord =
        ProjectWindowsCoordinator::new(dir.file("user"), dir.file("Dictionary"), I18n::bundled());
    coord
        .open_file(write_ass(&dir.file("loose.ass"), "loose"))
        .expect("open");
    let other = coord
        .open_folder(&dir.folder("Show S01", false), ShellWindowId(0))
        .window;

    assert!(coord.activate_window(ShellWindowId(0)));
    assert!(coord.set_setting(ids::AUDIO_PLAY_MONO, true));
    assert!(coord.set_setting(ids::VIDEO_PREVIEW_SUBTITLES_AT, 1_i64));
    assert!(coord.audio_play_mono(ShellWindowId(0)));
    assert!(coord.video_subtitles_at_screen_size(ShellWindowId(0)));

    assert!(coord.activate_window(other));
    assert!(coord.audio_play_mono(other));
    assert!(coord.video_subtitles_at_screen_size(other));

    assert!(coord.activate_window(ShellWindowId(0)));
    let third = coord
        .open_folder(&dir.folder("Show S02", false), ShellWindowId(0))
        .window;
    assert_ne!(third, other);
    assert!(coord.audio_play_mono(third));
    assert!(coord.video_subtitles_at_screen_size(third));

    coord.reset_setting(ids::AUDIO_PLAY_MONO);
    coord.reset_setting(ids::VIDEO_PREVIEW_SUBTITLES_AT);
    for w in [ShellWindowId(0), other, third] {
        assert!(!coord.audio_play_mono(w));
        assert!(!coord.video_subtitles_at_screen_size(w));
    }
}

// parity: ProjectWindowsTests::aFileOrAMissingFolderIsNoProject
#[test]
fn a_file_or_a_missing_folder_is_no_project() {
    let dir = TempDirGuard::new("invalid-project");
    let mut coord =
        ProjectWindowsCoordinator::new(dir.file("user"), dir.file("Dictionary"), I18n::bundled());
    let file = write_ass(&dir.file("a.ass"), "a");
    assert!(!coord.open_folder(&file, ShellWindowId(0)).ok);
    assert!(!coord.open_folder(&dir.file("gone"), ShellWindowId(0)).ok);
    assert_eq!(coord.projects_changed_count(), 0);
    assert!(coord.recent_projects().is_empty());
}

// parity: ProjectWindowsTests::aFileInAProjectOffersIt
#[test]
fn a_file_in_a_project_offers_it() {
    let dir = TempDirGuard::new("file-offers-project");
    let mut coord =
        ProjectWindowsCoordinator::new(dir.file("user"), dir.file("Dictionary"), I18n::bundled());
    let show = dir.folder("show", true);

    coord
        .open_file(write_ass(&show.join("sub/ep01.ass"), "one"))
        .expect("open");
    assert_eq!(coord.project_offered_events().len(), 1);
    assert_eq!(coord.project_offered_events()[0].0, ShellWindowId(0));
    assert_eq!(coord.project_offered_events()[0].1, canonical(&show));
    assert_eq!(coord.project_offered_events()[0].2, "show");
    assert!(coord.project_root(ShellWindowId(0)).is_none());

    let bar = coord
        .window(ShellWindowId(0))
        .unwrap()
        .offer_bar
        .as_ref()
        .unwrap();
    assert!(bar.visible);
    assert_eq!(bar.text, "This file is in the project show.");

    assert!(coord.accept_project_offer(ShellWindowId(0)));
    assert_eq!(
        coord.project_root(ShellWindowId(0)),
        Some(canonical(&show).as_path())
    );
    assert!(coord.window(ShellWindowId(0)).unwrap().offer_bar.is_none());
    assert_eq!(coord.window_tab_titles(ShellWindowId(0)), vec!["ep01.ass"]);

    coord
        .open_file(write_ass(&show.join("ep02.ass"), "two"))
        .expect("open");
    assert_eq!(coord.project_offered_events().len(), 1);
}

// parity: ProjectWindowsTests::hidingTheProjectFromDiscordAppliesAtOnce
#[test]
fn hiding_the_project_from_discord_applies_at_once() {
    let dir = TempDirGuard::new("discord-hide-project");
    let mut coord =
        ProjectWindowsCoordinator::new(dir.file("user"), dir.file("Dictionary"), I18n::bundled());
    coord.set_presence_enabled(true);
    let show = dir.folder("show", true);
    assert!(coord.open_folder(&show, ShellWindowId(0)).ok);
    coord
        .open_file(write_ass(&show.join("ep01.ass"), "one"))
        .expect("open");
    assert!(coord.set_setting(ids::PRIVACY_DISCORD_PRESENCE, true));
    assert!(!coord.discord_activity().is_empty());

    assert!(coord.apply_project_settings(
        ShellWindowId(0),
        &[(
            ids::PRIVACY_DISCORD_PROJECT,
            SettingValue::Text("hide".to_owned())
        )],
        &[],
    ));
    assert!(coord.discord_activity().is_empty());

    assert!(coord.apply_project_settings(ShellWindowId(0), &[], &[ids::PRIVACY_DISCORD_PROJECT]));
    assert!(!coord.discord_activity().is_empty());
}

// parity: ProjectWindowsTests::myChoiceToHideProjectsReachesDiscordAtOnce
#[test]
fn my_choice_to_hide_projects_reaches_discord_at_once() {
    let dir = TempDirGuard::new("discord-hide-user");
    let mut coord =
        ProjectWindowsCoordinator::new(dir.file("user"), dir.file("Dictionary"), I18n::bundled());
    coord.set_presence_enabled(true);
    let show = dir.folder("show", true);
    assert!(coord.open_folder(&show, ShellWindowId(0)).ok);
    coord
        .open_file(write_ass(&show.join("ep01.ass"), "one"))
        .expect("open");
    assert!(coord.set_setting(ids::PRIVACY_DISCORD_PRESENCE, true));
    assert!(!coord.discord_activity().is_empty());

    assert!(coord.set_setting(ids::PRIVACY_DISCORD_PROJECT, "hide"));
    assert!(coord.discord_activity().is_empty());
}

// parity: ProjectWindowsTests::aTrustedFolderTakesItsProjectWithoutAsking
#[test]
fn a_trusted_folder_takes_its_project_without_asking() {
    let dir = TempDirGuard::new("trusted-no-ask");
    let mut coord =
        ProjectWindowsCoordinator::new(dir.file("user"), dir.file("Dictionary"), I18n::bundled());
    let show = dir.folder("show", true);
    assert!(coord.set_setting(
        ids::TRUST_FOLDERS,
        vec![canonical(dir.path()).to_string_lossy().into_owned()],
    ));
    coord
        .open_file(write_ass(&show.join("ep01.ass"), "one"))
        .expect("open");
    assert_eq!(
        coord.project_root(ShellWindowId(0)),
        Some(canonical(&show).as_path())
    );
    assert_eq!(coord.project_offered_events().len(), 0);
}

// parity: ProjectWindowsTests::closeProjectReviewsClosesAndKeepsTheTabs
#[test]
fn close_project_reviews_closes_and_keeps_the_tabs() {
    let dir = TempDirGuard::new("close-project-review");
    let mut coord =
        ProjectWindowsCoordinator::new(dir.file("user"), dir.file("Dictionary"), I18n::bundled());
    let show = dir.folder("show", false);
    assert!(coord.open_folder(&show, ShellWindowId(0)).ok);
    let doc = coord
        .open_file(write_ass(&show.join("ep01.ass"), "one"))
        .expect("open");
    assert!(coord.edit_first_line(doc, "changed"));

    let rows = coord.review_close_project(ShellWindowId(0));
    assert_eq!(rows.len(), 1);
    coord.cancel_close_project(ShellWindowId(0));
    assert_eq!(
        coord.project_root(ShellWindowId(0)),
        Some(canonical(&show).as_path())
    );
    assert_eq!(coord.window_tab_titles(ShellWindowId(0)), vec!["ep01.ass"]);

    let rows = coord.review_close_project(ShellWindowId(0));
    assert_eq!(rows.len(), 1);
    assert!(coord.finish_close_project(ShellWindowId(0)));
    assert!(coord.window_tab_titles(ShellWindowId(0)).is_empty());
    assert!(coord.project_root(ShellWindowId(0)).is_none());
    assert!(coord.window(ShellWindowId(0)).unwrap().home());
    assert_eq!(coord.window_title(ShellWindowId(0)), "HikariSub");
    assert!(
        !coord
            .window(ShellWindowId(0))
            .unwrap()
            .close_project_enabled()
    );
    assert_eq!(coord.project_last_tabs(ShellWindowId(0)).count, 0);

    assert!(coord.open_folder(&show, ShellWindowId(0)).ok);
    let last = coord.project_last_tabs(ShellWindowId(0));
    assert_eq!(last.count, 1);
    assert_eq!(last.names, vec!["ep01.ass"]);
    assert_eq!(last.reopen_button_text, "Reopen last tabs (1)");
    assert_eq!(coord.reopen_project_last_tabs(ShellWindowId(0)), 1);
    assert_eq!(coord.window_tab_titles(ShellWindowId(0)), vec!["ep01.ass"]);
    assert_eq!(
        coord.project_root(ShellWindowId(0)),
        Some(canonical(&show).as_path())
    );
}

// parity: ProjectWindowsTests::closeProjectWithNothingToSaveNeedsNoReview
#[test]
fn close_project_with_nothing_to_save_needs_no_review() {
    let dir = TempDirGuard::new("close-project-clean");
    let mut coord =
        ProjectWindowsCoordinator::new(dir.file("user"), dir.file("Dictionary"), I18n::bundled());
    let show = dir.folder("show", false);
    assert!(coord.open_folder(&show, ShellWindowId(0)).ok);
    coord
        .open_file(write_ass(&show.join("ep01.ass"), "one"))
        .expect("open");

    assert!(coord.review_close_project(ShellWindowId(0)).is_empty());
    assert!(coord.finish_close_project(ShellWindowId(0)));
    assert!(coord.window_tab_titles(ShellWindowId(0)).is_empty());
    assert!(coord.project_root(ShellWindowId(0)).is_none());

    assert!(coord.open_folder(&show, ShellWindowId(0)).ok);
    assert!(coord.review_close_project(ShellWindowId(0)).is_empty());
    assert!(coord.finish_close_project(ShellWindowId(0)));
    assert!(coord.open_folder(&show, ShellWindowId(0)).ok);
    assert_eq!(coord.project_last_tabs(ShellWindowId(0)).count, 1);
}

// parity: ProjectWindowsTests::aFileForwardedIntoANewWindowIsNotEditedWhileTheWindowIsBuilt
#[test]
fn a_file_forwarded_into_a_new_window_is_not_edited_while_the_window_is_built() {
    let dir = TempDirGuard::new("forward-no-edit");
    let mut coord =
        ProjectWindowsCoordinator::new(dir.file("user"), dir.file("Dictionary"), I18n::bundled());
    let show = dir.folder("show", false);
    coord.forward_launch(std::slice::from_ref(&show), WindowRequest::Default);
    assert_eq!(
        coord.project_root(ShellWindowId(0)),
        Some(canonical(&show).as_path())
    );

    let loose = write_ass(
        &dir.file("loose.ass"),
        "loose\nDialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,next",
    );
    let win1 = coord.forward_launch(&[loose], WindowRequest::New);
    assert_eq!(win1, ShellWindowId(1));
    let tabs = &coord.window(win1).unwrap().tabs;
    assert_eq!(tabs.len(), 1);
    let doc = tabs[0];
    let second_line_id = {
        let session = coord.store().session(doc).unwrap();
        assert_eq!(session.document().lines().count(), 2);
        assert!(session.draft_line().is_none());
        assert!(!session.is_dirty());
        session.document().lines().nth(1).unwrap().id
    };
    assert!(
        coord
            .store_mut()
            .session_mut(doc)
            .unwrap()
            .navigate_to(second_line_id)
    );
    let session = coord.store().session(doc).unwrap();
    assert_eq!(session.document().lines().next().unwrap().text, b"loose");
    assert!(!session.is_dirty());
}

// parity: ProjectWindowsTests::aForwardedFolderOpensAsAProject
#[test]
fn a_forwarded_folder_opens_as_a_project() {
    let dir = TempDirGuard::new("forward-folder");
    let mut coord =
        ProjectWindowsCoordinator::new(dir.file("user"), dir.file("Dictionary"), I18n::bundled());
    let show = dir.folder("show", false);
    coord.forward_launch(std::slice::from_ref(&show), WindowRequest::Default);
    assert_eq!(
        coord.project_root(ShellWindowId(0)),
        Some(canonical(&show).as_path())
    );
    assert!(coord.window_tab_titles(ShellWindowId(0)).is_empty());

    let loose = write_ass(&dir.file("loose.ass"), "loose");
    let w1 = coord.forward_launch(&[loose], WindowRequest::New);
    assert_eq!(w1, ShellWindowId(1));
    assert_eq!(coord.window_tab_titles(w1), vec!["loose.ass"]);
    assert!(coord.window_tab_titles(ShellWindowId(0)).is_empty());

    let extras = dir.folder("extras", false);
    let ncop = write_ass(&extras.join("ncop.ass"), "ncop");
    let w2 = coord.forward_launch(&[extras.clone(), ncop], WindowRequest::Default);
    assert_eq!(w2, ShellWindowId(2));
    assert_eq!(coord.window_tab_titles(w2), vec!["ncop.ass"]);
    assert_eq!(coord.project_root(w2), Some(canonical(&extras).as_path()));
    assert_eq!(coord.window_tab_titles(w1), vec!["loose.ass"]);
}

// parity: ProjectWindowsTests::eachWindowSpellsWithItsProjectsDictionary
#[test]
fn each_window_spells_with_its_projects_dictionary() {
    let dir = TempDirGuard::new("spell-per-window");
    write_all(&dir.file("Dictionary/en_US.aff"), "");
    write_all(&dir.file("Dictionary/en_US.dic"), "2\nHello\ncolor\n");
    write_all(&dir.file("Dictionary/en_GB.aff"), "");
    write_all(&dir.file("Dictionary/en_GB.dic"), "2\nHello\ncolour\n");

    let mut coord =
        ProjectWindowsCoordinator::new(dir.file("user"), dir.file("Dictionary"), I18n::bundled());
    let american = dir.folder("american", false);
    let british = dir.folder("british", true);
    write_all(
        &british.join(".hikari/project.toml"),
        "version = 1\n[editor]\ndictionaryLanguage = \"en_GB\"\n",
    );

    assert_eq!(
        coord.open_folder(&american, ShellWindowId(0)).window,
        ShellWindowId(0)
    );
    coord
        .open_file(write_ass(&american.join("us.ass"), "Hello colr"))
        .expect("open us");
    let other = coord.open_folder(&british, ShellWindowId(0)).window;
    assert_ne!(other, ShellWindowId(0));
    assert!(coord.activate_window(other));
    coord
        .open_file(write_ass(&british.join("gb.ass"), "Hello colr"))
        .expect("open gb");

    assert_eq!(coord.dictionary_language(other), "en_GB");
    assert_eq!(coord.dictionary_language(ShellWindowId(0)), "en_US");
    let marks_gb = coord.misspellings_in(other);
    let marks_us = coord.misspellings_in(ShellWindowId(0));
    assert_eq!(marks_gb.len(), 1);
    assert_eq!(marks_us.len(), 1);
    assert_eq!(
        marks_gb[0].suggestions.first().map(String::as_str),
        Some("colour")
    );
    assert_eq!(
        marks_us[0].suggestions.first().map(String::as_str),
        Some("color")
    );
}

// parity: ProjectWindowsTests::aProjectsWordsSpellOnlyInItsWindowsAndAddToDictionaryGoesThere
#[test]
fn a_projects_words_spell_only_in_its_windows_and_add_to_dictionary_goes_there() {
    let dir = TempDirGuard::new("project-words");
    write_all(&dir.file("Dictionary/en_US.aff"), "");
    write_all(&dir.file("Dictionary/en_US.dic"), "1\nHello\n");

    let mut coord =
        ProjectWindowsCoordinator::new(dir.file("user"), dir.file("Dictionary"), I18n::bundled());
    let plain = dir.folder("plain", false);
    let show = dir.folder("show", true);
    let words = show.join(".hikari/dictionary.txt");
    write_all(&words, "Haruhi\n");

    assert_eq!(
        coord.open_folder(&plain, ShellWindowId(0)).window,
        ShellWindowId(0)
    );
    coord
        .open_file(write_ass(&plain.join("mine.ass"), "Hello Haruhi Kyon"))
        .expect("open");
    assert_eq!(coord.misspellings_in(ShellWindowId(0)).len(), 2);

    let w = coord.open_folder(&show, ShellWindowId(0)).window;
    assert_ne!(w, ShellWindowId(0));
    coord
        .open_file(write_ass(&show.join("ep01.ass"), "Hello Haruhi Kyon"))
        .expect("open");
    assert_eq!(coord.misspellings_in(w).len(), 1);

    assert!(coord.add_editor_word(w, "Kyon", true));
    assert_eq!(fs::read_to_string(&words).unwrap(), "Haruhi\nKyon\n");
    assert!(!coord.user_added_words().contains("Kyon"));
    assert!(coord.misspellings_in(w).is_empty());
    assert_eq!(coord.misspellings_in(ShellWindowId(0)).len(), 2);
    assert_eq!(coord.save_tier("dictionary"), "project");

    assert!(coord.add_editor_word(w, "Itsuki", false));
    assert!(coord.user_added_words().contains("Itsuki"));
    assert!(!fs::read_to_string(&words).unwrap().contains("Itsuki"));
    assert!(
        coord
            .settings()
            .list(ids::WORKSPACE_SAVE_TIERS, WindowId(0))
            .contains(&"dictionary\tmine".to_owned())
    );
    assert_eq!(coord.save_tier("dictionary"), "mine");
}

// parity: ProjectWindowsTests::theExportDefaultComesAfterTheFilesOwnChoiceAndBeforeTheLastExport
#[test]
fn the_export_default_comes_after_the_files_own_choice_and_before_the_last_export() {
    let dir = TempDirGuard::new("export-precedence");
    let mut coord =
        ProjectWindowsCoordinator::new(dir.file("user"), dir.file("Dictionary"), I18n::bundled());
    let plain = dir.folder("plain", false);
    let show = dir.folder("show", true);
    write_all(
        &show.join(".hikari/project.toml"),
        "version = 1\n[export]\nformat = \"vtt\"\nmergeOverlaps = true\n",
    );
    let exported = write_ass(&show.join("done.ass"), "one");
    assert!(coord.set_setting(
        ids::EXPORT_CHOICES,
        vec![
            format!(
                "{}\t{{\"format\":\"microdvd\",\"fps\":25}}",
                exported.display()
            ),
            "\t{\"format\":\"sbv\",\"lines\":\"selected\"}".to_owned(),
        ],
    ));

    assert_eq!(
        coord.open_folder(&plain, ShellWindowId(0)).window,
        ShellWindowId(0)
    );
    coord
        .open_file(write_ass(&plain.join("plain.ass"), "one"))
        .expect("open");
    assert_eq!(coord.export_setup(ShellWindowId(0)).format, "sbv");

    let w = coord.open_folder(&show, ShellWindowId(0)).window;
    coord
        .open_file(write_ass(&show.join("new.ass"), "one"))
        .expect("open");
    let setup = coord.export_setup(w);
    assert_eq!(setup.format, "vtt");
    assert!(setup.merge_overlaps);

    coord.open_file(&exported).expect("open done");
    let setup = coord.export_setup(w);
    assert_eq!(setup.name, "done");
    assert_eq!(setup.format, "microdvd");
    assert_eq!(setup.fps, Some(25.0));
    assert!(
        !fs::read_to_string(show.join(".hikari/project.toml"))
            .unwrap()
            .contains("microdvd")
    );
}

// parity: ProjectWindowsTests::myExportFormatIsForFilesWithoutTheirOwnOrTheProjectsChoice
#[test]
fn my_export_format_is_for_files_without_their_own_or_the_projects_choice() {
    let dir = TempDirGuard::new("export-user-default");
    let mut coord =
        ProjectWindowsCoordinator::new(dir.file("user"), dir.file("Dictionary"), I18n::bundled());
    let plain = dir.folder("plain", false);
    let show = dir.folder("show", true);
    write_all(
        &show.join(".hikari/project.toml"),
        "version = 1\n[export]\nformat = \"ttml\"\n",
    );
    let exported = write_ass(&plain.join("done.ass"), "one");

    assert!(coord.set_setting(ids::EXPORT_FORMAT, "vtt"));
    assert_eq!(
        coord.open_folder(&plain, ShellWindowId(0)).window,
        ShellWindowId(0)
    );
    coord
        .open_file(write_ass(&plain.join("new.ass"), "one"))
        .expect("open");
    assert_eq!(coord.export_setup(ShellWindowId(0)).format, "vtt");

    assert!(coord.set_setting(
        ids::EXPORT_CHOICES,
        vec![
            format!("{}\t{{\"format\":\"microdvd\"}}", exported.display()),
            "\t{\"format\":\"sbv\"}".to_owned(),
        ],
    ));
    assert_eq!(coord.export_setup(ShellWindowId(0)).format, "vtt");
    assert!(coord.set_setting(ids::EXPORT_FORMAT, "mpl2"));
    assert_eq!(coord.export_setup(ShellWindowId(0)).format, "mpl2");
    coord.reset_setting(ids::EXPORT_FORMAT);
    assert_eq!(coord.export_setup(ShellWindowId(0)).format, "sbv");
    assert!(coord.set_setting(ids::EXPORT_FORMAT, "vtt"));

    coord.open_file(&exported).expect("open done");
    assert_eq!(coord.export_setup(ShellWindowId(0)).name, "done");
    assert_eq!(coord.export_setup(ShellWindowId(0)).format, "microdvd");

    let w = coord.open_folder(&show, ShellWindowId(0)).window;
    coord
        .open_file(write_ass(&show.join("ep01.ass"), "one"))
        .expect("open");
    assert_eq!(coord.export_setup(w).format, "ttml");
}

// parity: ProjectWindowsTests::beta4ExportChoicesKeepTheirFormat
#[test]
fn beta4_export_choices_keep_their_format() {
    for (old, current) in [("txt", "text"), ("mdvd", "microdvd"), ("tmp", "tmplayer")] {
        let dir = TempDirGuard::new(&format!("beta4-{old}"));
        let mut coord = ProjectWindowsCoordinator::new(
            dir.file("user"),
            dir.file("Dictionary"),
            I18n::bundled(),
        );
        let plain = dir.folder("plain", false);
        let episode = write_ass(&plain.join("ep01.ass"), "one");
        let other = plain.join("ep02.ass");
        let row = format!("\t{{\"format\":\"{old}\",\"fps\":25}}");
        assert!(coord.set_setting(
            ids::EXPORT_CHOICES,
            vec![
                format!("{}{row}", episode.display()),
                format!("{}{row}", other.display()),
                row,
            ],
        ));
        coord.open_folder(&plain, ShellWindowId(0));
        coord.open_file(&episode).expect("open");
        let setup = coord.export_setup(ShellWindowId(0));
        assert_eq!(setup.format, current);

        let out = plain.join(format!("ep01.{}", setup.extension));
        let res = coord.export_to(ShellWindowId(0), &out, current, &[]);
        assert!(res.ok);
        let saved = coord.settings().list(ids::EXPORT_CHOICES, WindowId(0));
        assert_eq!(saved.len(), 3);
        for entry in &saved {
            assert!(
                entry.contains(&format!("\"format\":\"{current}\"")),
                "{entry}"
            );
            assert!(!entry.contains(&format!("\"format\":\"{old}\"")), "{entry}");
        }
    }
}

// parity: ProjectWindowsTests::beforeExportStepsChangeOnlyTheCopyAndTheNextSaveNamesThem
#[test]
fn before_export_steps_change_only_the_copy_and_the_next_save_names_them() {
    let dir = TempDirGuard::new("before-export-steps");
    let mut coord =
        ProjectWindowsCoordinator::new(dir.file("user"), dir.file("Dictionary"), I18n::bundled());
    let plain = dir.folder("plain", false);
    let episode = write_ass(&plain.join("ep01.ass"), "hi");
    let doc = coord.open_file(&episode).expect("open");
    assert!(
        coord
            .export_setup(ShellWindowId(0))
            .from_file_steps
            .is_empty()
    );

    let out = plain.join("ep01.srt");
    let steps = vec![ExportStepConfig {
        id: "transform-frame-rate".to_owned(),
        on: true,
        input_fps: 25.0,
        output_fps: 50.0,
    }];
    let res = coord.export_to(ShellWindowId(0), &out, "srt", &steps);
    assert!(res.ok);
    assert_eq!(res.steps[0].id, "transform-frame-rate");
    assert_eq!(res.steps[0].state, "done");
    assert!(!fs::read_to_string(&out).unwrap().contains("00:00:01,000"));

    assert!(coord.export_to(ShellWindowId(0), &out, "srt", &[]).ok);
    assert!(
        fs::read_to_string(&out)
            .unwrap()
            .contains("00:00:00,000 --> 00:00:01,000")
    );

    assert_eq!(
        coord.export_setup(ShellWindowId(0)).from_file_steps,
        vec!["transform-frame-rate"]
    );
    assert!(coord.save_document(doc));
    let saved_ass = fs::read_to_string(&episode).unwrap();
    assert!(
        saved_ass.contains("Export Filters: Transform Framerate"),
        "{saved_ass}"
    );
    assert!(saved_ass.contains("0:00:00.00,0:00:01.00"), "{saved_ass}");
}

// parity: ProjectWindowsTests::aFailingBeforeExportStepWritesNothing
#[test]
fn a_failing_before_export_step_writes_nothing() {
    let dir = TempDirGuard::new("failing-export-step");
    let mut coord =
        ProjectWindowsCoordinator::new(dir.file("user"), dir.file("Dictionary"), I18n::bundled());
    let plain = dir.folder("plain", false);
    let episode = write_ass(&plain.join("ep01.ass"), "hi");
    coord.open_file(&episode).expect("open");

    let steps = vec![
        ExportStepConfig {
            id: "fix-styles".to_owned(),
            on: true,
            input_fps: 25.0,
            output_fps: 25.0,
        },
        ExportStepConfig {
            id: "transform-frame-rate".to_owned(),
            on: true,
            input_fps: 25.0,
            output_fps: 0.0,
        },
        ExportStepConfig {
            id: "remove-tags".to_owned(),
            on: true,
            input_fps: 25.0,
            output_fps: 25.0,
        },
    ];
    let out = plain.join("ep01.srt");
    let res = coord.export_to(ShellWindowId(0), &out, "srt", &steps);
    assert!(!res.ok);
    assert!(res.steps_failed);
    let states: Vec<String> = res
        .steps
        .iter()
        .map(|s| format!("{}/{}", s.state, s.problem))
        .collect();
    assert_eq!(states, vec!["done/", "failed/badFrameRate", "notRun/"]);
    assert!(!out.exists());
    assert!(
        coord
            .export_setup(ShellWindowId(0))
            .from_file_steps
            .is_empty()
    );
}

// parity: ProjectWindowsTests::theProjectsTargetLanguageIsInlineTranslatesDefault
#[test]
fn the_projects_target_language_is_inline_translates_default() {
    let dir = TempDirGuard::new("inline-translate-default");
    let mut coord =
        ProjectWindowsCoordinator::new(dir.file("user"), dir.file("Dictionary"), I18n::bundled());
    assert!(coord.set_setting(ids::AI_INLINE_TRANSLATE_TO, "German"));
    let show = dir.folder("show", true);
    write_all(
        &show.join(".hikari/project.toml"),
        "version = 1\n[translation]\nsourceLanguage = \"Japanese\"\ntargetLanguage = \"Polish\"\n",
    );
    let plain = dir.folder("plain", false);
    assert_eq!(
        coord.open_folder(&plain, ShellWindowId(0)).window,
        ShellWindowId(0)
    );
    coord
        .open_file(write_ass(&plain.join("mine.ass"), "one"))
        .expect("open");
    assert_eq!(coord.inline_translate_to(ShellWindowId(0)), "German");

    let w = coord.open_folder(&show, ShellWindowId(0)).window;
    assert_ne!(w, ShellWindowId(0));
    assert_eq!(coord.inline_translate_to(w), "Polish");
    assert!(
        coord
            .project_overrides(w)
            .contains(&"translation.sourceLanguage".to_owned())
    );
    assert!(coord.activate_window(ShellWindowId(0)));
    assert_eq!(coord.inline_translate_to(ShellWindowId(0)), "German");
}

// parity: ProjectWindowsTests::aProjectsMissingDictionaryLeavesMySpellingOn
#[test]
fn a_projects_missing_dictionary_leaves_my_spelling_on() {
    let dir = TempDirGuard::new("missing-dict");
    write_all(&dir.file("Dictionary/en_US.aff"), "");
    write_all(&dir.file("Dictionary/en_US.dic"), "1\nHello\n");

    let mut coord =
        ProjectWindowsCoordinator::new(dir.file("user"), dir.file("Dictionary"), I18n::bundled());
    let show = dir.folder("show", true);
    write_all(
        &show.join(".hikari/project.toml"),
        "version = 1\n[editor]\ndictionaryLanguage = \"pl_PL\"\n",
    );
    coord.open_folder(&show, ShellWindowId(0));
    coord
        .open_file(write_ass(&show.join("ep01.ass"), "Hello wrold"))
        .expect("open");
    assert_eq!(coord.dictionary_language(ShellWindowId(0)), "pl_PL");
    assert!(coord.spellchecker_enabled(ShellWindowId(0)));
}

#[test]
fn oversized_skill_is_rejected_without_unbounded_read_and_newlines_in_words_rejected() {
    let dir = TempDirGuard::new("skill-bounds");
    let mut coord =
        ProjectWindowsCoordinator::new(dir.file("user"), dir.file("dict"), I18n::bundled());
    let show = dir.folder("show", true);
    let oversized = format!(
        "---\nname: huge-skill\ndescription: huge\n---\n{}\n",
        "x".repeat(300 * 1024)
    );
    write_all(&show.join(".hikari/skills/huge-skill/SKILL.md"), &oversized);
    coord.open_folder(&show, ShellWindowId(0));

    let rows: Vec<_> = coord
        .skills_groups(ShellWindowId(0))
        .into_iter()
        .flat_map(|g| g.rows)
        .collect();
    let huge = rows
        .iter()
        .find(|r| r.name == "huge-skill")
        .expect("huge-skill row");
    assert_eq!(huge.status, hikari_panel_workspace::SkillRowStatus::Broken);
    assert!(!coord.add_editor_word(ShellWindowId(0), "bad\nword", true));
    assert!(!coord.add_editor_word(ShellWindowId(0), "bad\rword", false));
}

#[cfg(unix)]
#[test]
fn symlinked_skill_folder_and_file_are_rejected() {
    let dir = TempDirGuard::new("skill-symlink");
    let mut coord =
        ProjectWindowsCoordinator::new(dir.file("user"), dir.file("dict"), I18n::bundled());
    let show = dir.folder("show", true);
    let outside = dir.file("outside-skill/SKILL.md");
    write_all(
        &outside,
        "---\nname: escaped-skill\ndescription: escaped\n---\nbody\n",
    );
    let skills_root = show.join(".hikari/skills");
    fs::create_dir_all(&skills_root).expect("create skills dir");
    std::os::unix::fs::symlink(dir.file("outside-skill"), skills_root.join("escaped-skill"))
        .expect("symlink skill dir");
    let file_link_dir = skills_root.join("linked-file");
    fs::create_dir_all(&file_link_dir).expect("create linked-file dir");
    std::os::unix::fs::symlink(&outside, file_link_dir.join("SKILL.md")).expect("symlink SKILL.md");

    coord.open_folder(&show, ShellWindowId(0));
    let rows: Vec<_> = coord
        .skills_groups(ShellWindowId(0))
        .into_iter()
        .flat_map(|g| g.rows)
        .collect();
    assert!(rows.iter().all(|r| r.name != "escaped-skill"));
    let linked = rows
        .iter()
        .find(|r| r.name == "linked-file")
        .expect("linked-file row");
    assert_eq!(
        linked.status,
        hikari_panel_workspace::SkillRowStatus::Broken
    );
}
