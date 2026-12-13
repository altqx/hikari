#![forbid(unsafe_code)]
#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use gpui::{App, AppContext as _, Entity};
use hikari_ass::load_ass;
use hikari_document::{DocumentId, StagedOpen};
use hikari_seams::{
    CompiledRegex, FontFaceInfo, FontQuery, FontResolver, RegexCompileError, RegexEngine,
    RegexFlags, RegexMatch, RegexMatchError, ServiceRegistry,
};
use hikari_settings::Defaults;
use hikari_shell::{
    EditorFocusEntity, EditorFocusHandle, I18nEntity, I18nHandle, MediaSessionEntity,
    MediaSessionHandle, ProblemsEntity, ProblemsHandle, ServiceRegistryGlobal, SettingsEntity,
    SettingsHandle, ToastHandle, ToastHost, WorkspaceEntity, WorkspaceHandle,
    install_shell_globals,
};
use hikari_subtitle::SubtitleFormat;
use hikari_tools_ui::register_tools_ui;
use regex::{Regex, RegexBuilder};

static TEMP_COUNTER: AtomicUsize = AtomicUsize::new(0);

pub fn temp_dir(tag: &str) -> PathBuf {
    let n = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let path =
        std::env::temp_dir().join(format!("hikari-tools-ui-{}-{tag}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).expect("create temp dir");
    path
}

pub struct TestRegexEngine;

impl TestRegexEngine {
    pub fn arc() -> Arc<dyn RegexEngine> {
        Arc::new(Self)
    }
}

struct TestCompiledRegex(Regex);

fn match_from_captures(caps: &regex::Captures<'_>, offset: usize) -> RegexMatch {
    let whole = caps.get(0).unwrap();
    let mut groups = Vec::with_capacity(caps.len());
    for i in 0..caps.len() {
        groups.push(
            caps.get(i)
                .map(|m| (m.start() + offset)..(m.end() + offset)),
        );
    }
    RegexMatch {
        range: (whole.start() + offset)..(whole.end() + offset),
        groups,
    }
}

impl RegexEngine for TestRegexEngine {
    fn compile(
        &self,
        pattern: &str,
        flags: RegexFlags,
    ) -> Result<Box<dyn CompiledRegex>, RegexCompileError> {
        let re = RegexBuilder::new(pattern)
            .case_insensitive(flags.case_insensitive)
            .multi_line(flags.multiline)
            .dot_matches_new_line(flags.dot_all)
            .unicode(flags.unicode)
            .build()
            .map_err(|e| {
                let raw = e.to_string();
                let msg = if raw.contains("unclosed group") {
                    "Missing closing parenthesis".to_owned()
                } else {
                    raw
                };
                RegexCompileError::new(msg, None)
            })?;
        Ok(Box::new(TestCompiledRegex(re)))
    }
}

impl CompiledRegex for TestCompiledRegex {
    fn find_at(&self, text: &str, start: usize) -> Result<Option<RegexMatch>, RegexMatchError> {
        if start > text.len() {
            return Ok(None);
        }
        Ok(self
            .0
            .captures(&text[start..])
            .map(|caps| match_from_captures(&caps, start)))
    }

    fn find_all(&self, text: &str, out: &mut Vec<RegexMatch>) -> Result<(), RegexMatchError> {
        for caps in self.0.captures_iter(text) {
            out.push(match_from_captures(&caps, 0));
        }
        Ok(())
    }

    fn replace_all(&self, text: &str, replacement: &str) -> Result<String, RegexMatchError> {
        Ok(self.0.replace_all(text, replacement).into_owned())
    }
}

pub struct StaticFontResolver(pub Vec<String>);

impl FontResolver for StaticFontResolver {
    fn list_faces(&self) -> Vec<FontFaceInfo> {
        self.0
            .iter()
            .map(|f| FontFaceInfo {
                family: f.clone(),
                style: "Regular".to_owned(),
                weight: 400,
                italic: false,
                path: None,
                face_index: 0,
            })
            .collect()
    }

    fn resolve(&self, query: &FontQuery) -> Option<FontFaceInfo> {
        self.list_faces()
            .into_iter()
            .find(|f| f.family.eq_ignore_ascii_case(&query.family))
    }
}

pub struct TestEnv {
    pub workspace: Entity<WorkspaceEntity>,
    pub settings: Entity<SettingsEntity>,
    pub i18n: Entity<I18nEntity>,
    pub problems: Entity<ProblemsEntity>,
    pub editor_focus: Entity<EditorFocusEntity>,
    pub media: Entity<MediaSessionEntity>,
    pub toasts: Entity<ToastHost>,
}

pub fn setup_env(cx: &mut App, style_dir: PathBuf) -> TestEnv {
    setup_env_with_settings(
        cx,
        SettingsEntity::in_memory(Defaults::default()),
        style_dir,
    )
}

pub fn setup_env_with_settings(
    cx: &mut App,
    settings_entity: SettingsEntity,
    style_dir: PathBuf,
) -> TestEnv {
    install_shell_globals(cx);
    let mut services = ServiceRegistry::default();
    services.set_regex_engine(TestRegexEngine::arc());
    services.set_font_resolver(Arc::new(StaticFontResolver(vec![
        "Arial".to_owned(),
        "Comic Sans MS".to_owned(),
        "Impact".to_owned(),
        "Tahoma".to_owned(),
        "Verdana".to_owned(),
    ])));
    cx.set_global(ServiceRegistryGlobal::new(services));

    let workspace = cx.new(|_| WorkspaceEntity::new());
    let settings = cx.new(|_| settings_entity);
    let i18n = cx.new(|_| I18nEntity::bundled());
    let problems = cx.new(|_| ProblemsEntity::new());
    let editor_focus = cx.new(|_| EditorFocusEntity::new());
    let media = cx.new(|_| MediaSessionEntity::new());
    let toasts = cx.new(|_| ToastHost::new(i18n.clone()));

    cx.set_global(WorkspaceHandle(workspace.clone()));
    cx.set_global(SettingsHandle(settings.clone()));
    cx.set_global(I18nHandle(i18n.clone()));
    cx.set_global(ProblemsHandle(problems.clone()));
    cx.set_global(EditorFocusHandle(editor_focus.clone()));
    cx.set_global(MediaSessionHandle(media.clone()));
    cx.set_global(ToastHandle(toasts.clone()));

    register_tools_ui(cx, style_dir);

    TestEnv {
        workspace,
        settings,
        i18n,
        problems,
        editor_focus,
        media,
        toasts,
    }
}

pub fn open_ass_in_workspace(
    workspace: &Entity<WorkspaceEntity>,
    dir: &Path,
    name: &str,
    content: &str,
    cx: &mut App,
) -> (DocumentId, PathBuf) {
    let path = dir.join(name);
    fs::write(&path, content).expect("write ass file");
    let bytes = content.as_bytes().to_vec();
    let loaded = load_ass(&bytes);
    let staged = StagedOpen {
        path: path.clone(),
        loaded,
        file_bytes: bytes,
        replaces: None,
    };
    let id = workspace
        .update(cx, |ws, cx| ws.activate_staged(staged, cx))
        .expect("activate staged ass");
    (id, path)
}

pub fn open_srt_in_workspace(
    workspace: &Entity<WorkspaceEntity>,
    dir: &Path,
    name: &str,
    text_lines: &[&str],
    cx: &mut App,
) -> (DocumentId, PathBuf) {
    let path = dir.join(name);
    let mut ass = String::from(
        "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    );
    for (idx, &text) in text_lines.iter().enumerate() {
        let s = idx * 2 + 1;
        let e = s + 1;
        ass.push_str(&format!(
            "Dialogue: 0,0:00:{s:02}.00,0:00:{e:02}.00,Default,,0,0,0,,{text}\n"
        ));
    }
    fs::write(&path, &ass).expect("write srt file");
    let bytes = ass.into_bytes();
    let mut loaded = load_ass(&bytes);
    loaded.document.format = SubtitleFormat::Srt;
    let staged = StagedOpen {
        path: path.clone(),
        loaded,
        file_bytes: bytes,
        replaces: None,
    };
    let id = workspace
        .update(cx, |ws, cx| ws.activate_staged(staged, cx))
        .expect("activate staged srt");
    (id, path)
}
