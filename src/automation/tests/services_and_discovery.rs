use hikari_ass::{SaveOptions, encode_ass, load_ass};
use hikari_automation::*;
use hikari_document::{DocumentSession, SubtitleDocument};
use hikari_lua_protocol::{
    HostService, HostServiceReply, HostServiceRequest, HostServiceStatus, MacroInfoLine,
    ScriptMacro, ScriptState, ScriptStatus,
};
use std::cell::RefCell;
use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

fn linux_context() -> AutomationPathContext {
    AutomationPathContext {
        audio_path: "/media/show/ep1.wav".into(),
        subtitle_path: "/subs/show/ep1.ass".into(),
        video_path: "/media/show/ep1.mkv".into(),
        automation_dir: "/opt/hikari/Automation".into(),
        dictionary_dir: "/opt/hikari/Dictionary".into(),
        windows: false,
        user_automation_dir: String::new(),
    }
}

fn load_doc(text: &str) -> SubtitleDocument {
    SubtitleDocument::new(load_ass(text.as_bytes()).document)
}

fn save_doc(doc: &SubtitleDocument) -> String {
    let bytes = encode_ass(doc.parts(), SaveOptions::default());
    String::from_utf8(bytes).expect("utf-8 ASS")
}

// parity: DecodePath.PrefixesBecomeTheLegacyDirectories
#[test]
fn decode_path_prefixes_become_the_legacy_directories() {
    let c = linux_context();
    assert_eq!(
        decode_automation_path("?audio/x.wav", &c),
        "/media/show/x.wav"
    );
    assert_eq!(
        decode_automation_path("?data/a.lua", &c),
        "/opt/hikari/Automation/a.lua"
    );
    assert_eq!(
        decode_automation_path("?dictionary/en.dic", &c),
        "/opt/hikari/Dictionary/en.dic"
    );
    assert_eq!(
        decode_automation_path("?local/cfg", &c),
        "/opt/hikari/Automation/cfg"
    );
    assert_eq!(
        decode_automation_path("?script/out.ass", &c),
        "/subs/show/out.ass"
    );
    assert_eq!(
        decode_automation_path("?temp/t", &c),
        "/opt/hikari/Automation/temp/t"
    );
    assert_eq!(
        decode_automation_path("?user/config", &c),
        "/opt/hikari/Automation/config"
    );
    assert_eq!(decode_automation_path("?video", &c), "/media/show");
}

// parity: DecodePath.LegacyQuirksArePinned
#[test]
fn decode_path_legacy_quirks_are_pinned() {
    let c = linux_context();
    assert_eq!(decode_automation_path("?axxix/f", &c), "/media/show/f");
    assert_eq!(decode_automation_path("?other/f", &c), "?other/f");
    assert_eq!(decode_automation_path("?a", &c), "?a");
    assert_eq!(decode_automation_path("C:\\x\\y", &c), "C:/x/y");
    let mut none = c;
    none.subtitle_path.clear();
    assert_eq!(decode_automation_path("?script/out.ass", &none), "/out.ass");
}

// parity: DecodePath.WindowsSeparators
#[test]
fn decode_path_windows_separators() {
    let c = AutomationPathContext {
        audio_path: "D:\\media\\ep1.wav".into(),
        subtitle_path: "D:\\subs\\ep1.ass".into(),
        video_path: "D:\\media\\ep1.mkv".into(),
        automation_dir: "C:\\Hikari\\Automation".into(),
        dictionary_dir: "C:\\Hikari\\Dictionary".into(),
        windows: true,
        user_automation_dir: String::new(),
    };
    assert_eq!(
        decode_automation_path("?script/out.ass", &c),
        "D:\\subs\\out.ass"
    );
    assert_eq!(
        decode_automation_path("?temp/x", &c),
        "C:\\Hikari\\Automation\\temp\\x"
    );
}

// parity: DecodePath.InstalledCopyWritesToTheUsersFolder
#[test]
fn decode_path_installed_copy_writes_to_the_users_folder() {
    let mut c = linux_context();
    c.user_automation_dir = "/home/a/.local/share/HikariSub/HikariSub/Automation".into();
    assert_eq!(
        decode_automation_path("?data/a.lua", &c),
        "/opt/hikari/Automation/a.lua"
    );
    assert_eq!(
        decode_automation_path("?user/config", &c),
        "/home/a/.local/share/HikariSub/HikariSub/Automation/config"
    );
    assert_eq!(
        decode_automation_path("?local/cfg", &c),
        "/home/a/.local/share/HikariSub/HikariSub/Automation/cfg"
    );
    assert_eq!(
        decode_automation_path("?temp/t", &c),
        "/home/a/.local/share/HikariSub/HikariSub/Automation/temp/t"
    );
    assert_eq!(
        decode_automation_path("?dictionary/en.dic", &c),
        "/opt/hikari/Dictionary/en.dic"
    );

    let w = AutomationPathContext {
        automation_dir: "C:\\Program Files\\HikariSub\\Automation".into(),
        dictionary_dir: "C:\\Program Files\\HikariSub\\Dictionary".into(),
        windows: true,
        user_automation_dir: "C:\\Users\\a\\AppData\\Roaming\\HikariSub\\HikariSub\\Automation"
            .into(),
        ..AutomationPathContext::default()
    };
    assert_eq!(
        decode_automation_path("?temp/x", &w),
        "C:\\Users\\a\\AppData\\Roaming\\HikariSub\\HikariSub\\Automation\\temp\\x"
    );
    assert_eq!(
        decode_automation_path("?data/x", &w),
        "C:\\Program Files\\HikariSub\\Automation\\x"
    );
}

// parity: AutomationFolders.PortableCopyHasTheShippedFolderOnly
#[test]
fn automation_folders_portable_copy_has_the_shipped_folder_only() {
    let autoload = vec!["/apps/hikari/Automation/automation/Autoload".to_owned()];
    let include = vec!["/apps/hikari/Automation/automation/Include".to_owned()];
    for user in ["", "/apps/hikari/Automation"] {
        let f = automation_folders("/apps/hikari/Automation", user, false);
        assert_eq!(f.autoload, autoload);
        assert_eq!(f.include, include);
        assert!(f.made.is_empty());
    }
    let w = automation_folders("C:\\Hikari\\Automation", "c:\\hikari\\automation", true);
    assert_eq!(w.autoload.len(), 1);
    assert!(w.made.is_empty());
}

// parity: AutomationFolders.InstalledCopyAddsTheUsersFolders
#[test]
fn automation_folders_installed_copy_adds_the_users_folders() {
    let u = "/home/a/.config/hikarisub";
    let f = automation_folders("/opt/hikarisub/Automation", u, false);
    assert_eq!(
        f.autoload,
        vec![
            "/opt/hikarisub/Automation/automation/Autoload",
            "/home/a/.config/hikarisub/automation/Autoload",
            "/home/a/.config/hikarisub/automation/autoload",
        ]
    );
    assert_eq!(
        f.include,
        vec![
            "/home/a/.config/hikarisub/automation/Include",
            "/home/a/.config/hikarisub/automation/include",
            "/opt/hikarisub/Automation/automation/Include",
        ]
    );
    assert_eq!(
        f.made,
        vec![
            "/home/a/.config/hikarisub/log",
            "/home/a/.config/hikarisub/temp",
            "/home/a/.config/hikarisub/autosave",
            "/home/a/.config/hikarisub/automation/autoload",
            "/home/a/.config/hikarisub/automation/include",
        ]
    );

    let w = automation_folders(
        "C:\\Program Files\\HikariSub\\Automation",
        "C:\\Users\\a\\Automation\\",
        true,
    );
    assert_eq!(
        w.autoload,
        vec![
            "C:\\Program Files\\HikariSub\\Automation\\automation\\Autoload",
            "C:\\Users\\a\\Automation\\automation\\Autoload",
        ]
    );
    assert_eq!(
        w.include,
        vec![
            "C:\\Users\\a\\Automation\\automation\\Include",
            "C:\\Program Files\\HikariSub\\Automation\\automation\\Include",
        ]
    );
}

// parity: AutomationFolders.AScriptIsInAFolderOrBelowIt
#[test]
fn automation_folders_a_script_is_in_a_folder_or_below_it() {
    assert!(script_in_folder(
        "/home/a/subs/fx.lua",
        "/home/a/subs",
        false
    ));
    assert!(script_in_folder(
        "/home/a/subs/fx.lua",
        "/home/a/subs/",
        false
    ));
    assert!(script_in_folder(
        "/home/a/subs/kfx/deep/fx.moon",
        "/home/a/subs",
        false
    ));
    assert!(!script_in_folder("/home/a/subs", "/home/a/subs", false));
    assert!(!script_in_folder("/home/a/subs/", "/home/a/subs", false));
    assert!(!script_in_folder(
        "/home/a/subsidiary/fx.lua",
        "/home/a/subs",
        false
    ));
    assert!(!script_in_folder(
        "/home/a/Subs/fx.lua",
        "/home/a/subs",
        false
    ));
    assert!(!script_in_folder(
        "/home/a/subs/../evil/fx.lua",
        "/home/a/subs",
        false
    ));
    assert!(!script_in_folder(
        "/home/a/subs/./fx.lua",
        "/home/a/subs",
        false
    ));
    assert!(!script_in_folder("/home/a/subs/fx.lua", "", false));
    assert!(!script_in_folder(
        "/home/a/subs\\fx.lua",
        "/home/a/subs",
        false
    ));

    assert!(script_in_folder(
        "C:\\Users\\A\\Subs\\fx.lua",
        "c:\\users\\a\\subs",
        true
    ));
    assert!(script_in_folder(
        "C:\\Users\\A\\Subs/kfx\\fx.lua",
        "c:\\users\\a\\subs\\",
        true
    ));
    assert!(!script_in_folder(
        "C:\\Users\\A\\Subs2\\fx.lua",
        "C:\\Users\\A\\Subs",
        true
    ));
    assert!(!script_in_folder(
        "C:\\Users\\A\\Subs\\..\\fx.lua",
        "C:\\Users\\A\\Subs",
        true
    ));
    assert!(script_in_folder(
        "\\\\Server\\Share\\kfx\\fx.lua",
        "\\\\server\\share",
        true
    ));
    assert!(!script_in_folder(
        "\\\\server\\share2\\fx.lua",
        "\\\\server\\share",
        true
    ));
    assert!(!script_in_folder(
        "\\\\other\\share\\fx.lua",
        "\\\\server\\share",
        true
    ));
    assert!(!script_in_folder(
        "\\\\server\\share\\fx.lua",
        "C:\\server\\share",
        true
    ));
}

// parity: AutomationFolders.AUserScriptReplacesTheShippedOne
#[test]
fn automation_folders_a_user_script_replaces_the_shipped_one() {
    let s = "/opt/hikarisub/Automation/automation/Autoload";
    let u = "/home/a/Automation/automation/Autoload";
    let d = "/home/a/Automation/automation/autoload";
    let chosen = choose_autoload_scripts(
        &[
            (
                s.into(),
                vec![
                    "a.moon".into(),
                    "b.lua".into(),
                    "gradient-factory.lua".into(),
                    "notes.txt".into(),
                ],
            ),
            (
                u.into(),
                vec!["gradient-factory.lua".into(), "mine.LUA".into()],
            ),
            (
                d.into(),
                vec![
                    "Gradient-Factory.lua".into(),
                    "l0.DependencyControl.Toolbox.moon".into(),
                ],
            ),
        ],
        false,
    );
    assert_eq!(
        chosen,
        vec![
            format!("{s}/a.moon"),
            format!("{s}/b.lua"),
            format!("{u}/gradient-factory.lua"),
            format!("{u}/mine.LUA"),
            format!("{d}/Gradient-Factory.lua"),
            format!("{d}/l0.DependencyControl.Toolbox.moon"),
        ]
    );
    let windows = choose_autoload_scripts(
        &[
            (
                "C:\\P\\Autoload".into(),
                vec!["gradient-factory.lua".into(), "b.lua".into()],
            ),
            (
                "C:\\U\\Autoload".into(),
                vec!["Gradient-Factory.lua".into()],
            ),
        ],
        true,
    );
    assert_eq!(
        windows,
        vec![
            "C:\\U\\Autoload\\Gradient-Factory.lua",
            "C:\\P\\Autoload\\b.lua",
        ]
    );
}

// parity: AutomationHotkeys.LegacyNamesAreRegistryAliases
#[test]
fn automation_hotkeys_legacy_names_are_registry_aliases() {
    assert_eq!(
        alias_of_legacy_name("Script foo.lua-2"),
        Some("foo.lua:2".into())
    );
    assert_eq!(
        alias_of_legacy_name("Script my-macro.moon-0"),
        Some("my-macro.moon:0".into())
    );
    assert_eq!(alias_of_legacy_name("Script foo.lua"), None);
    assert_eq!(alias_of_legacy_name("Script foo.lua-x"), None);
    assert_eq!(alias_of_legacy_name("GLOBAL_SAVE_SUBS G"), None);
    assert_eq!(legacy_name_of("foo.lua", 2), "Script foo.lua-2");
}

// parity: AutomationHotkeys.WxAcceleratorsBecomePortableSequences
#[test]
fn automation_hotkeys_wx_accelerators_become_portable_sequences() {
    assert_eq!(portable_keys("Ctrl-Shift-A"), "Ctrl+Shift+A");
    assert_eq!(portable_keys("F5"), "F5");
    assert_eq!(portable_keys("Alt--"), "Alt+-");
    assert_eq!(portable_keys("Ctrl-Num 0"), "Ctrl+Num 0");
}

// parity: AutomationHotkeys.OnlyScriptLinesAreRead
#[test]
fn automation_hotkeys_only_script_lines_are_read() {
    let bindings = parse_legacy_script_hotkeys(
        "[HikariSub 0.8.0.1200]\r\n\
         GLOBAL_SAVE_SUBS G=Ctrl-S\r\n\
         Script blur.lua-0=Ctrl-Shift-B\r\n\
         Script broken=Ctrl-X\r\n\
         Script karaoke.moon-3=F9\r\n",
    );
    assert_eq!(bindings.len(), 2);
    assert_eq!(bindings[0].legacy_name, "Script blur.lua-0");
    assert_eq!(bindings[0].keys, "Ctrl+Shift+B");
    assert!(bindings[0].macro_name.is_empty());
    assert_eq!(bindings[1].legacy_name, "Script karaoke.moon-3");
    assert_eq!(bindings[1].keys, "F9");
}

// parity: AutomationRegistry.LegacyAliasesResolveOnlyWhenUnambiguous
#[test]
fn automation_registry_legacy_aliases_resolve_only_when_unambiguous() {
    let mut registry = AutomationRegistry::new();
    registry.set_script(RegisteredScript {
        path: "/a/tools.lua".into(),
        sha256: "h1".into(),
        macros: vec!["First".into(), "Second".into()],
    });
    registry.set_script(RegisteredScript {
        path: "/b/other.lua".into(),
        sha256: "h2".into(),
        macros: vec!["Only".into()],
    });

    let ok = registry.resolve("tools.lua:1", None);
    let id = ok.identity.expect("resolved");
    assert_eq!(id.name, "Second");
    assert_eq!(id.legacy_alias(), "tools.lua:1");
    assert_eq!(
        registry.resolve("missing.lua:0", None).problem,
        Some(AliasProblem::MissingScript)
    );
    assert_eq!(
        registry.resolve("tools.lua:2", None).problem,
        Some(AliasProblem::OrdinalOutOfRange)
    );
    assert_eq!(
        registry.resolve("tools.lua", None).problem,
        Some(AliasProblem::MalformedAlias)
    );
    assert_eq!(
        registry.resolve("tools.lua:x", None).problem,
        Some(AliasProblem::MalformedAlias)
    );

    registry.set_script(RegisteredScript {
        path: "/c/tools.lua".into(),
        sha256: "h3".into(),
        macros: vec!["Elsewhere".into()],
    });
    let collision = registry.resolve("tools.lua:0", None);
    assert_eq!(collision.problem, Some(AliasProblem::BasenameCollision));
    assert_eq!(collision.candidates.len(), 2);
    registry.remove_script("/c/tools.lua");

    let recorded = MacroIdentity {
        script_path: "/a/tools.lua".into(),
        script_sha256: "h1".into(),
        ordinal: 1,
        name: "Second".into(),
    };
    assert!(
        registry
            .resolve("tools.lua:1", Some(&recorded))
            .identity
            .is_some()
    );
    registry.set_script(RegisteredScript {
        path: "/a/tools.lua".into(),
        sha256: "h1".into(),
        macros: vec!["Second".into(), "First".into()],
    });
    assert_eq!(
        registry.resolve("tools.lua:1", Some(&recorded)).problem,
        Some(AliasProblem::RegistrationChanged)
    );
    registry.set_script(RegisteredScript {
        path: "/a/tools.lua".into(),
        sha256: "h9".into(),
        macros: vec!["First".into(), "Second".into()],
    });
    assert_eq!(
        registry.resolve("tools.lua:1", Some(&recorded)).problem,
        Some(AliasProblem::RegistrationChanged)
    );
}

// parity: AutomationRegistry.TheBuiltinTemplaterKeepsKaraTemplaterLuasAliases
#[test]
fn automation_registry_the_builtin_templater_keeps_kara_templater_luas_aliases() {
    assert!(is_builtin_script(BUILTIN_KARAOKE_TEMPLATER));
    assert!(!is_builtin_script("/a/kara-templater.lua"));
    assert_eq!(
        script_file_name(BUILTIN_KARAOKE_TEMPLATER),
        "kara-templater.lua"
    );
    assert_eq!(script_file_name("/a/b/tools.lua"), "tools.lua");

    let mut registry = AutomationRegistry::new();
    registry.set_script(RegisteredScript {
        path: BUILTIN_KARAOKE_TEMPLATER.into(),
        sha256: String::new(),
        macros: vec![
            "Apply karaoke template".into(),
            "Apply karaoke template to selected lines".into(),
        ],
    });
    let selected = registry.resolve("kara-templater.lua:1", None);
    let id = selected.identity.expect("resolved builtin");
    assert_eq!(id.script_path, BUILTIN_KARAOKE_TEMPLATER);
    assert_eq!(id.legacy_alias(), "kara-templater.lua:1");
}

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(prefix: &str) -> Self {
        static SEQ: AtomicU64 = AtomicU64::new(1);
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("{prefix}-{}-{id}", std::process::id()));
        Self(dir)
    }

    fn entries(&self) -> usize {
        fs::read_dir(&self.0).map_or(0, Iterator::count)
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn sample_compiled() -> CompiledSource {
    CompiledSource {
        code: "return 1\nerror 'x'\n".into(),
        lines: vec![(1.0, 0.0), (2.0, 14.5)],
    }
}

// parity: CompileCacheTest.AnEntryAnswersForItsOwnSourceAndCompiler
#[test]
fn compile_cache_an_entry_answers_for_its_own_source_and_compiler() {
    let dir = TempDirGuard::new("hikari-compile-cache");
    let compiled = sample_compiled();
    let cache = CompileCache::new(&dir.0, CompileCache::compiler_id("compiler 1"));
    assert!(cache.find("a.moon", "x = 1").is_none());
    cache.store("a.moon", "x = 1", &compiled);
    assert_eq!(cache.find("a.moon", "x = 1"), Some(compiled));
    assert!(cache.find("a.moon", "x = 2").is_none());
    assert!(cache.find("b.moon", "x = 1").is_none());
    let other = CompileCache::new(&dir.0, CompileCache::compiler_id("compiler 2"));
    assert!(other.find("a.moon", "x = 1").is_none());
    assert_eq!(dir.entries(), 1);
}

// parity: CompileCacheTest.ACompilerIsKnownByItsWholeText
#[test]
fn compile_cache_a_compiler_is_known_by_its_whole_text() {
    assert_eq!(
        CompileCache::compiler_id("abc"),
        CompileCache::compiler_id("abc")
    );
    assert_ne!(
        CompileCache::compiler_id("abc"),
        CompileCache::compiler_id("abd")
    );
    assert_ne!(
        CompileCache::compiler_id("abc"),
        CompileCache::compiler_id("abc ")
    );
}

// parity: CompileCacheTest.ARecompiledFileReplacesItsEntry
#[test]
fn compile_cache_a_recompiled_file_replaces_its_entry() {
    let dir = TempDirGuard::new("hikari-compile-cache");
    let cache = CompileCache::new(&dir.0, CompileCache::compiler_id("compiler"));
    cache.store("a.moon", "x = 1", &sample_compiled());
    let again = CompiledSource {
        code: "return 2\n".into(),
        lines: vec![(1.0, 0.0)],
    };
    cache.store("a.moon", "x = 2", &again);
    assert_eq!(cache.find("a.moon", "x = 2"), Some(again));
    assert!(cache.find("a.moon", "x = 1").is_none());
    assert_eq!(dir.entries(), 1);
}

// parity: CompileCacheTest.ADamagedEntryMisses
#[test]
fn compile_cache_a_damaged_entry_misses() {
    let dir = TempDirGuard::new("hikari-compile-cache");
    let cache = CompileCache::new(&dir.0, CompileCache::compiler_id("compiler"));
    cache.store("a.moon", "x = 1", &sample_compiled());
    assert_eq!(dir.entries(), 1);
    let file = fs::read_dir(&dir.0)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let bytes = fs::read(&file).unwrap();
    for keep in [bytes.len() - 1, bytes.len() / 2, 3] {
        fs::write(&file, &bytes[..keep]).unwrap();
        assert!(cache.find("a.moon", "x = 1").is_none());
    }
    let mut extra = bytes;
    extra.extend_from_slice(b"extra");
    fs::write(&file, &extra).unwrap();
    assert!(cache.find("a.moon", "x = 1").is_none());
}

// parity: CompileCacheTest.AFolderThatCantBeWrittenLeavesNothingBehind
#[test]
fn compile_cache_a_folder_that_cant_be_written_leaves_nothing_behind() {
    let dir = TempDirGuard::new("hikari-compile-cache");
    fs::create_dir_all(&dir.0).unwrap();
    fs::write(dir.0.join("blocked"), b"a file, not a folder").unwrap();
    let cache = CompileCache::new(dir.0.join("blocked"), CompileCache::compiler_id("compiler"));
    cache.store("a.moon", "x = 1", &sample_compiled());
    assert!(cache.find("a.moon", "x = 1").is_none());
    assert_eq!(dir.entries(), 1);
}

fn need_labels(script: &str) -> Vec<String> {
    dependency_control_needs(script)
        .into_iter()
        .map(|need| {
            if need.version.is_empty() {
                need.module
            } else {
                format!("{} {}", need.module, need.version)
            }
        })
        .collect()
}

// parity: DependencyControlNeeds.ListsEachModuleWithTheVersionItAsksFor
#[test]
fn dependency_control_lists_each_module_with_the_version_it_asks_for() {
    let script = r#"
script_name = "Wobble"
local DepCtrl = require("l0.DependencyControl")
local dep = DepCtrl{
    name = "Wobble", version = "1.0.0", namespace = "ai.Wobble",
    feed = "https://example.org/feed.json",
    {
        {"l0.ASSFoundation", version = "0.5.0", url = "https://github.com/TypesettingTools/ASSFoundation"},
        {"a-mo.LineCollection", version = "1.3.0"},
        "arch.Math",
        -- "commented.Out",
    }
}
local ASS, LineCollection, amath = dep:requireModules()
"#;
    assert_eq!(
        need_labels(script),
        vec![
            "l0.ASSFoundation 0.5.0",
            "a-mo.LineCollection 1.3.0",
            "arch.Math",
        ]
    );
}

// parity: DependencyControlNeeds.AScriptWithoutARecordNeedsNothing
#[test]
fn dependency_control_a_script_without_a_record_needs_nothing() {
    assert!(need_labels("script_name = 'x'\nlocal util = require 'aegisub.util'\n").is_empty());
    assert!(need_labels("local DepCtrl = require 'l0.DependencyControl'\n").is_empty());
}

// parity: DependencyControlNeeds.ReadsTheRequireWithoutParentheses
#[test]
fn dependency_control_reads_the_require_without_parentheses() {
    assert_eq!(
        need_labels("DC = require 'l0.DependencyControl'\nlocal d = DC({ {'l0.Functional'} })\n"),
        vec!["l0.Functional"]
    );
}

// parity: DocumentScripts.ValueSplitsAtEachLegacyDelimiter
#[test]
fn document_scripts_value_splits_at_each_legacy_delimiter() {
    assert_eq!(
        script_info_script_paths("|/a/one.lua| b.lua", ""),
        vec!["", "/a/one.lua", "b.lua"]
    );
    assert_eq!(script_info_script_paths("  c.lua|", ""), vec!["c.lua", ""]);
    assert_eq!(
        script_info_script_paths("~/subs/x.lua$y.moon", ""),
        vec!["", "/subs/x.lua", "y.moon"]
    );
    assert_eq!(script_info_script_paths("d.lua ", ""), vec!["d.lua "]);
}

// parity: DocumentScripts.LoadScriptAppendsWithABar
#[test]
fn document_scripts_load_script_appends_with_a_bar() {
    assert_eq!(script_info_with_script("", "/s/a.lua"), "|/s/a.lua");
    assert_eq!(
        script_info_with_script("|/s/a.lua", "rel.lua"),
        "|/s/a.lua|rel.lua"
    );
}

// parity: DocumentScripts.ExistingFilesAreAddedOnce
#[test]
fn document_scripts_existing_files_are_added_once() {
    let existing: HashSet<&str> = ["/abs/one.lua", "rel.lua"].into_iter().collect();
    let mut scripts = DocumentScripts::new();
    let mut added = Vec::new();
    assert!(!scripts.read_script_info("", |_| false, None, ""));
    assert!(scripts.read_script_info(
        "|/abs/one.lua|missing.lua|rel.lua|/abs/one.lua",
        |p| existing.contains(p),
        Some(&mut added),
        "",
    ));
    assert_eq!(added, vec!["/abs/one.lua", "rel.lua"]);
    assert_eq!(scripts.scripts(), added.as_slice());
    assert!(!scripts.add("rel.lua"));
    assert!(scripts.add("loaded.lua"));
    assert_eq!(
        scripts.scripts().last().map(String::as_str),
        Some("loaded.lua")
    );
}

// parity: DocumentScripts.TheLastValueReadIsNotReadAgain
#[test]
fn document_scripts_the_last_value_read_is_not_read_again() {
    let files: HashSet<&str> = ["a.lua", "b.lua"].into_iter().collect();
    let mut scripts = DocumentScripts::new();
    assert!(scripts.read_script_info("a.lua", |p| files.contains(p), None, ""));
    assert!(!scripts.read_script_info("a.lua", |p| files.contains(p), None, ""));
    let mut added = Vec::new();
    assert!(scripts.read_script_info("b.lua|a.lua", |p| files.contains(p), Some(&mut added), "",));
    assert_eq!(added, vec!["b.lua"]);
    assert_eq!(scripts.scripts(), &["a.lua", "b.lua"]);
    scripts.remove("a.lua");
    scripts.remove("b.lua");
    assert!(scripts.read_script_info("b.lua|a.lua", |p| files.contains(p), Some(&mut added), "",));
    assert_eq!(scripts.scripts(), &["b.lua", "a.lua"]);

    let mut spaced = DocumentScripts::new();
    assert!(spaced.read_script_info(" a.lua", |p| files.contains(p), None, ""));
    assert!(spaced.read_script_info(" a.lua", |p| files.contains(p), None, ""));
    assert!(!spaced.read_script_info("a.lua", |p| files.contains(p), None, ""));
}

// parity: DocumentScripts.TildePathsResolveBesideTheSubtitleFile
#[test]
fn document_scripts_tilde_paths_resolve_beside_the_subtitle_file() {
    assert_eq!(
        script_info_script_paths(
            "|~../.hikari/automation/fx.lua|/abs/b.lua|rel.lua",
            "/show/01"
        ),
        vec![
            "",
            "",
            "/show/.hikari/automation/fx.lua",
            "/abs/b.lua",
            "rel.lua",
        ]
    );
    assert_eq!(
        script_info_script_paths("~/subs/x.lua", "/show/01"),
        vec!["", "/subs/x.lua"]
    );
    let mut scripts = DocumentScripts::new();
    let mut added = Vec::new();
    assert!(scripts.read_script_info(
        "|~../.hikari/automation/fx.lua",
        |p| p == "/show/.hikari/automation/fx.lua",
        Some(&mut added),
        "/show/01",
    ));
    assert_eq!(added, vec!["/show/.hikari/automation/fx.lua"]);
}

// parity: DocumentScripts.ProjectScriptsAreWrittenRelativeWithATilde
#[test]
fn document_scripts_project_scripts_are_written_relative_with_a_tilde() {
    assert_eq!(
        script_info_path_for(
            "/show/.hikari/automation/fx.lua",
            "/show/01",
            "/show",
            false
        ),
        "~../.hikari/automation/fx.lua"
    );
    assert_eq!(
        script_info_path_for(
            "/show/.hikari/automation/sub/fx.lua",
            "/show",
            "/show",
            false
        ),
        "~.hikari/automation/sub/fx.lua"
    );
    assert_eq!(
        script_info_path_for("/home/me/fx.lua", "/show/01", "/show", false),
        "/home/me/fx.lua"
    );
    assert_eq!(
        script_info_path_for("/show/fx.lua", "/show/01", "/show", false),
        "/show/fx.lua"
    );
    assert_eq!(
        script_info_path_for("/show/.hikari/automation/fx.lua", "/show/01", "", false),
        "/show/.hikari/automation/fx.lua"
    );
    let written = script_info_with_script(
        "",
        &script_info_path_for(
            "/show/.hikari/automation/fx.lua",
            "/show/01",
            "/show",
            false,
        ),
    );
    assert_eq!(
        script_info_script_paths(&written, "/show/01")
            .last()
            .map(String::as_str),
        Some("/show/.hikari/automation/fx.lua")
    );
}

fn base_folders() -> Vec<FolderListing> {
    vec![
        (
            "/app/automation/Autoload".into(),
            vec!["a.lua".into(), "fx.lua".into(), "notes.txt".into()],
        ),
        (
            "/me/automation/autoload".into(),
            vec!["fx.lua".into(), "mine.moon".into()],
        ),
    ]
}

// parity: ProjectAutomation.FoldersSitUnderHikariAutomation
#[test]
fn project_automation_folders_sit_under_hikari_automation() {
    assert_eq!(
        project_autoload_folder("/show", false),
        "/show/.hikari/automation/autoload"
    );
    assert_eq!(
        project_include_folder("C:\\show", true),
        "C:\\show\\.hikari\\automation\\include"
    );
}

// parity: ProjectAutomation.LoadOrderIsShippedThenUserThenProject
#[test]
fn project_automation_load_order_is_shipped_then_user_then_project() {
    let plan = plan_autoload(
        &base_folders(),
        &[WindowScripts {
            window: 1,
            project: WindowProject {
                root: "/show".into(),
                trusted: true,
            },
            project_names: vec!["z.lua".into(), "a.lua".into()],
        }],
        false,
    );
    assert_eq!(
        plan.shown[&1],
        vec![
            "/show/.hikari/automation/autoload/a.lua",
            "/me/automation/autoload/fx.lua",
            "/me/automation/autoload/mine.moon",
            "/show/.hikari/automation/autoload/z.lua",
        ]
    );
    assert!(plan.locked.is_empty());
}

// parity: ProjectAutomation.AProjectScriptHidesTheSameNameOnlyInItsWindow
#[test]
fn project_automation_a_project_script_hides_the_same_name_only_in_its_window() {
    let plan = plan_autoload(
        &base_folders(),
        &[
            WindowScripts {
                window: 1,
                project: WindowProject {
                    root: "/show".into(),
                    trusted: true,
                },
                project_names: vec!["fx.lua".into()],
            },
            WindowScripts {
                window: 2,
                project: WindowProject::default(),
                project_names: Vec::new(),
            },
        ],
        false,
    );
    assert!(
        plan.shown[&1]
            .iter()
            .any(|p| p == "/show/.hikari/automation/autoload/fx.lua")
    );
    assert!(
        !plan.shown[&1]
            .iter()
            .any(|p| p == "/me/automation/autoload/fx.lua")
    );
    assert!(
        plan.shown[&2]
            .iter()
            .any(|p| p == "/me/automation/autoload/fx.lua")
    );
    assert!(
        plan.load
            .iter()
            .any(|p| p == "/me/automation/autoload/fx.lua")
    );
    assert!(
        plan.load
            .iter()
            .any(|p| p == "/show/.hikari/automation/autoload/fx.lua")
    );
}

// parity: ProjectAutomation.HidingByNameFoldsCaseOnWindows
#[test]
fn project_automation_hiding_by_name_folds_case_on_windows() {
    let plan = plan_autoload(
        &[("C:\\me\\automation\\autoload".into(), vec!["FX.lua".into()])],
        &[WindowScripts {
            window: 1,
            project: WindowProject {
                root: "C:\\show".into(),
                trusted: true,
            },
            project_names: vec!["fx.LUA".into()],
        }],
        true,
    );
    assert_eq!(
        plan.shown[&1],
        vec!["C:\\show\\.hikari\\automation\\autoload\\fx.LUA"]
    );
}

// parity: ProjectAutomation.AnUntrustedProjectLoadsNoScriptsAndLocksThem
#[test]
fn project_automation_an_untrusted_project_loads_no_scripts_and_locks_them() {
    let plan = plan_autoload(
        &base_folders(),
        &[WindowScripts {
            window: 1,
            project: WindowProject {
                root: "/show".into(),
                trusted: false,
            },
            project_names: vec!["fx.lua".into(), "z.lua".into()],
        }],
        false,
    );
    assert_eq!(
        plan.locked[&1],
        vec![
            "/show/.hikari/automation/autoload/fx.lua",
            "/show/.hikari/automation/autoload/z.lua",
        ]
    );
    assert!(
        plan.shown[&1]
            .iter()
            .any(|p| p == "/me/automation/autoload/fx.lua")
    );
    assert!(plan.load.iter().all(|s| !s.contains("/show/")));
}

// parity: ProjectAutomation.OnlyAProjectsOwnScriptsSearchItsInclude
#[test]
fn project_automation_only_a_projects_own_scripts_search_its_include() {
    let base = vec![
        "/me/automation/include".to_owned(),
        "/app/automation/Include".to_owned(),
    ];
    let roots = vec!["/show".to_owned(), "/other".to_owned()];
    assert_eq!(
        include_folders_for(
            "/show/.hikari/automation/autoload/fx.lua",
            &base,
            &roots,
            false
        ),
        vec![
            "/show/.hikari/automation/include",
            "/me/automation/include",
            "/app/automation/Include",
        ]
    );
    assert_eq!(
        include_folders_for("/show/01/local.lua", &base, &roots, false)[0],
        "/show/.hikari/automation/include"
    );
    assert_eq!(
        include_folders_for("/me/automation/autoload/fx.lua", &base, &roots, false),
        base
    );
    assert_eq!(
        include_folders_for("/showcase/x.lua", &base, &roots, false),
        base
    );
}

fn dep_path(name: &str) -> String {
    std::env::temp_dir()
        .join("hikari-s4-deps")
        .join(name)
        .to_string_lossy()
        .into_owned()
}

fn script_status(
    name: &str,
    validated: &[bool],
    loaded: Vec<String>,
    state: ScriptState,
) -> ScriptStatus {
    let mut status = ScriptStatus {
        path: dep_path(name),
        state,
        ..ScriptStatus::default()
    };
    for (i, &has_validate) in validated.iter().enumerate() {
        status.info.macros.push(ScriptMacro {
            name: format!("{name} {i}"),
            description: String::new(),
            has_validate,
            has_is_active: false,
        });
    }
    status.info.loaded_files = loaded;
    status
}

// parity: MacroValidation.OnlyTheScriptsItLoadedAndTheirValidatedMacros
#[test]
fn macro_validation_only_the_scripts_it_loaded_and_their_validated_macros() {
    let scripts = vec![
        script_status("unrelated.lua", &[true, true], vec![], ScriptState::Ready),
        script_status("dep.lua", &[true, false, true], vec![], ScriptState::Ready),
        script_status(
            "main.lua",
            &[true, true],
            vec![dep_path("dep.lua"), dep_path("module.lua")],
            ScriptState::Ready,
        ),
    ];
    assert_eq!(
        dependency_validations(&scripts, &dep_path("main.lua")),
        vec![
            MacroRef {
                path: dep_path("dep.lua"),
                ordinal: 0,
            },
            MacroRef {
                path: dep_path("dep.lua"),
                ordinal: 2,
            },
        ]
    );
    assert!(dependency_validations(&scripts, &dep_path("dep.lua")).is_empty());
    assert!(dependency_validations(&scripts, &dep_path("unrelated.lua")).is_empty());
    assert!(dependency_validations(&scripts, &dep_path("missing.lua")).is_empty());
}

// parity: MacroValidation.FirstLoadedFirstEachOnceNeverItself
#[test]
fn macro_validation_first_loaded_first_each_once_never_itself() {
    let spelled = dep_path("b.lua");
    let roundabout = format!("{}/../b.lua", dep_path("sub"));
    let scripts = vec![
        script_status("a.lua", &[true], vec![], ScriptState::Ready),
        script_status("b.lua", &[true], vec![], ScriptState::Ready),
        script_status(
            "main.lua",
            &[true],
            vec![dep_path("main.lua"), roundabout, dep_path("a.lua"), spelled],
            ScriptState::Ready,
        ),
    ];
    assert_eq!(
        dependency_validations(&scripts, &dep_path("main.lua")),
        vec![
            MacroRef {
                path: dep_path("b.lua"),
                ordinal: 0,
            },
            MacroRef {
                path: dep_path("a.lua"),
                ordinal: 0,
            },
        ]
    );
}

// parity: MacroValidation.ScriptsThatAreNotReadyAreLeftOut
#[test]
fn macro_validation_scripts_that_are_not_ready_are_left_out() {
    for state in [
        ScriptState::Loading,
        ScriptState::LoadFailed,
        ScriptState::Unavailable,
    ] {
        let scripts = vec![
            script_status("dep.lua", &[true], vec![], state),
            script_status(
                "main.lua",
                &[true],
                vec![dep_path("dep.lua")],
                ScriptState::Ready,
            ),
        ];
        assert!(dependency_validations(&scripts, &dep_path("main.lua")).is_empty());
    }
}

// parity: KaraokeSyllables.SplitsAsTheAutomationHelperDoes
#[test]
fn karaoke_syllables_splits_as_the_automation_helper_does() {
    let syls = karaoke_syllables("{\\k40}ki{\\kf35}ra {\\k0}", 1000, 4000);
    assert_eq!(syls.len(), 4);
    assert_eq!(syls[0].text, "");
    assert_eq!(syls[1].text, "ki");
    assert_eq!(syls[2].tag, "kf");
    assert_eq!(syls[2].stripped, "ra ");
    assert_eq!(syls[2].start, 400);
    assert_eq!(syls[2].end, 750);

    let plain = karaoke_syllables("no tags", 1000, 4000);
    assert_eq!(plain.len(), 2);
    assert_eq!(plain[1].start, 0);
    assert_eq!(plain[1].end, 3000);
    assert_eq!(plain[1].duration, 3000);
}

const SONG_ASS: &str = "\
[Script Info]\nScriptType: v4.00+\n\n[Events]\n\
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
Comment: 0,0:00:00.00,0:00:00.00,Romaji,,0,0,0,template syl,{\\pos($x,$y)}\n\
Comment: 0,0:00:01.00,0:00:03.00,Romaji,,0,0,0,karaoke,{\\k50}ha{\\k50}ru\n\
Dialogue: 0,0:00:01.00,0:00:03.00,Romaji,,0,0,0,fx,ha\n\
Dialogue: 0,0:00:01.00,0:00:03.00,Romaji,,0,0,0,fx,ru\n\
Comment: 0,0:00:01.00,0:00:03.00,Romaji,,0,0,0,fx,a commented one\n\
Dialogue: 0,0:00:04.00,0:00:06.00,Romaji,,0,0,0,,{\\k50}ka{\\k50}ze\n\
Dialogue: 0,0:00:04.00,0:00:06.00,Romaji,,0,0,0,Effector [fx],ka\n\
Dialogue: 0,0:00:07.00,0:00:09.00,Romaji,,0,0,0,FX,not the templater's\n\
Dialogue: 0,0:00:07.00,0:00:09.00,Romaji,,0,0,0,fx2,nor this\n\
Dialogue: 0,0:00:07.00,0:00:09.00,Romaji,,0,0,0,fx,last\n\
Dialogue: 0,0:00:10.00,0:00:12.00,Romaji,,0,0,0,fx Shine,a node effect's\n\
Dialogue: 0,0:00:10.00,0:00:12.00,Romaji,,0,0,0,fx my karaoke,not a graph name\n";

// parity: GeneratedRuns.OnlyTheGeneratedEffectsMarkAGeneratedLine
#[test]
fn generated_runs_only_the_generated_effects_mark_a_generated_line() {
    let doc = load_doc(SONG_ASS);
    let generated: Vec<bool> = doc.lines().map(is_foldable_generated_line).collect();
    assert_eq!(
        generated,
        vec![
            false, false, true, true, false, false, true, false, false, true, true, false,
        ]
    );
}

// parity: GeneratedRuns.ConsecutiveGeneratedLinesMakeOneRun
#[test]
fn generated_runs_consecutive_generated_lines_make_one_run() {
    let doc = load_doc(SONG_ASS);
    assert_eq!(
        generated_runs(doc.lines()),
        vec![
            GeneratedRun { first: 2, count: 2 },
            GeneratedRun { first: 6, count: 1 },
            GeneratedRun { first: 9, count: 2 },
        ]
    );
    assert!(generated_runs(load_doc("").lines()).is_empty());
}

struct CountingMeasure {
    measured: Vec<String>,
    batches: Vec<Vec<String>>,
}

impl CountingMeasure {
    fn new() -> Self {
        Self {
            measured: Vec::new(),
            batches: Vec::new(),
        }
    }
}

impl TextMeasurePort for CountingMeasure {
    fn measure(&mut self, _style: &[String], text: &str) -> Option<TextExtents> {
        self.measured.push(text.to_owned());
        if text == "missing" {
            return None;
        }
        Some(TextExtents {
            width: text.len() as f64,
            height: 2.0,
            descent: 3.0,
            ext_lead: 4.0,
        })
    }

    fn measure_many(&mut self, style: &[String], texts: &[String]) -> Vec<Option<TextExtents>> {
        self.batches.push(texts.to_vec());
        texts.iter().map(|t| self.measure(style, t)).collect()
    }
}

// parity: ExtentsCache.MeasuresEachStyleAndTextOnceAndBatchesTheMisses
#[test]
fn extents_cache_measures_each_style_and_text_once_and_batches_the_misses() {
    let mut inner = CountingMeasure::new();
    let mut cache = ExtentsCache::new(&mut inner);
    let plain = vec!["Default".into(), "Arial".into(), "20".into()];
    let big = vec!["Default".into(), "Arial".into(), "40".into()];

    let first = cache.measure(&plain, "ab");
    assert!(first.measured_now);
    assert_eq!(first.extents.unwrap().width, 2.0);
    assert!(!cache.measure(&plain, "ab").measured_now);
    assert!(cache.measure(&plain, "missing").measured_now);
    assert!(!cache.measure(&plain, "missing").measured_now);

    let many = cache.measure_many(
        &plain,
        &[
            "ab".into(),
            "abc".into(),
            "missing".into(),
            "abc".into(),
            "abcd".into(),
        ],
    );
    assert_eq!(many.len(), 5);
    assert!(!many[0].measured_now);
    assert!(many[1].measured_now);
    assert_eq!(many[1].extents.unwrap().width, 3.0);
    assert!(many[2].extents.is_none());
    assert!(!many[3].measured_now);
    assert_eq!(many[4].extents.unwrap().width, 4.0);
    assert!(cache.measure(&big, "ab").measured_now);
    assert_eq!(cache.measured(), 5);
    assert_eq!(
        inner.batches,
        vec![vec!["abc".to_owned(), "abcd".to_owned()]]
    );
    assert_eq!(inner.measured, vec!["ab", "missing", "abc", "abcd", "ab"]);
}

struct LevelAudio {
    sample_rate: i32,
    samples: Vec<i16>,
}

impl LevelAudio {
    fn new(total_samples: usize, level: i16, level_samples: usize) -> Self {
        let mut samples = vec![0i16; total_samples];
        for s in samples.iter_mut().take(level_samples) {
            *s = level;
        }
        Self {
            sample_rate: 48_000,
            samples,
        }
    }
}

impl AudioPcmSource for LevelAudio {
    fn sample_rate(&self) -> i32 {
        self.sample_rate
    }

    fn read(&self, start_sample: i64, out: &mut [i16]) {
        out.fill(0);
        if start_sample < 0 {
            return;
        }
        let start = start_sample as usize;
        if start >= self.samples.len() {
            return;
        }
        let avail = (self.samples.len() - start).min(out.len());
        out[..avail].copy_from_slice(&self.samples[start..start + avail]);
    }
}

// parity: FrequencyPeaks.ALineIsTheMagnitudeOfLegacysFft
#[test]
fn frequency_peaks_a_line_is_the_magnitude_of_legacys_fft() {
    let mut samples = [0i16; SPECTRUM_DOUBLE_LENGTH];
    let mut seed: u32 = 12345;
    for s in &mut samples {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        *s = ((seed >> 16) as i32 - 32768) as i16;
    }
    let line = legacy_spectrum_line(&samples);
    let pi = std::f64::consts::PI;
    let mut largest: f64 = 0.0;
    let mut worst: f64 = 0.0;
    let mut k = 0;
    while k < SPECTRUM_LINE_LENGTH {
        let mut re = 0.0;
        let mut im = 0.0;
        for (n, &sample) in samples.iter().enumerate() {
            let a = 2.0 * pi * ((k * n) % SPECTRUM_DOUBLE_LENGTH) as f64
                / SPECTRUM_DOUBLE_LENGTH as f64;
            re += f64::from(sample) * a.cos();
            im -= f64::from(sample) * a.sin();
        }
        let mag = re.hypot(im);
        largest = largest.max(mag);
        worst = worst.max((mag - f64::from(line[k])).abs());
        k += 37;
    }
    assert!(worst < largest * 1e-3, "worst={worst}, largest={largest}");

    let flat = legacy_spectrum_line(&[50i16; SPECTRUM_DOUBLE_LENGTH]);
    assert_eq!(flat[0], 2048.0 * 50.0);
    for (idx, &val) in flat.iter().enumerate().skip(1) {
        assert_eq!(val, 0.0, "bin {idx}");
    }
}

// parity: FrequencyPeaks.IntensitiesPerLineAndPeakRunsFollowCreateRange
#[test]
fn frequency_peaks_intensities_per_line_and_peak_runs_follow_create_range() {
    let audio = LevelAudio::new(48_000, 50, 10 * 2048);
    let peaks = legacy_frequency_peaks(&audio, 0, 900, 0, 100, 0);
    assert_eq!(
        peaks.times,
        vec![
            0, 42, 85, 128, 170, 213, 256, 298, 341, 384, 426, 469, 512, 554, 597, 640, 682, 725,
            768, 810, 853, 896
        ]
    );
    let mut expected = vec![0; 22];
    for item in expected.iter_mut().take(10) {
        *item = 50;
    }
    assert_eq!(peaks.intensities, expected);

    let peaks = legacy_frequency_peaks(&audio, 400, 500, 0, 0, 0);
    assert_eq!(peaks.times, vec![384, 426, 469]);
    assert_eq!(peaks.intensities, vec![50, 0, 0]);

    let peaks = legacy_frequency_peaks(&audio, 0, 100, 100, 0, 0);
    assert_eq!(peaks.intensities, vec![0, 0, 0]);

    let peaks = legacy_frequency_peaks(&audio, 0, 900, 0, 0, 40);
    assert_eq!(peaks.times, vec![0]);
    assert!(peaks.intensities.is_empty());
    assert!(
        legacy_frequency_peaks(&audio, 0, 900, 0, 0, 60)
            .times
            .is_empty()
    );
    assert!(
        legacy_frequency_peaks(&audio, 0, 300, 0, 0, 40)
            .times
            .is_empty()
    );
}

enum FakePeakAudio {
    None,
    Opening,
    Ready(LevelAudio),
}

struct FakeMediaState {
    video: bool,
    frames: i32,
    pending_frame: Option<Box<dyn FnOnce(Option<VideoFrame>)>>,
}

impl Default for FakeMediaState {
    fn default() -> Self {
        Self {
            video: true,
            frames: 0,
            pending_frame: None,
        }
    }
}

struct FakeMedia(Rc<RefCell<FakeMediaState>>);

impl FakeMedia {
    fn new() -> (Self, Rc<RefCell<FakeMediaState>>) {
        let state = Rc::new(RefCell::new(FakeMediaState::default()));
        (Self(Rc::clone(&state)), state)
    }
}

impl MacroMediaPort for FakeMedia {
    fn frame_from_ms(&self, ms: i64) -> Option<i64> {
        self.0.borrow().video.then_some(ms / 40)
    }
    fn ms_from_frame(&self, frame: i64) -> Option<i64> {
        self.0.borrow().video.then_some(frame * 40)
    }
    fn frame_times(&self) -> Option<AegisubFrameTimes> {
        if !self.0.borrow().video {
            return None;
        }
        AegisubFrameTimes::from_frame_starts((0..100).map(|i| i * 40).collect())
    }
    fn video_size(&self) -> Option<VideoSize> {
        self.0.borrow().video.then_some(VideoSize {
            width: 640,
            height: 360,
            ar_x: 16,
            ar_y: 9,
        })
    }
    fn keyframes(&self) -> Option<Vec<i64>> {
        self.0.borrow().video.then_some(vec![0, 24])
    }
    fn frame(
        &mut self,
        _frame: i64,
        _with_subtitles: bool,
        reply: Box<dyn FnOnce(Option<VideoFrame>)>,
    ) {
        let mut s = self.0.borrow_mut();
        s.frames += 1;
        s.pending_frame = Some(reply);
    }
    fn audio_selection(&self) -> Option<(i64, i64)> {
        None
    }
    fn project(&self) -> Option<ProjectProperties> {
        Some(ProjectProperties {
            video_frame_shown: 12,
            audio_file: "a.wav".into(),
            video_file: "v.mkv".into(),
            keyframes_file: String::new(),
            timecodes_file: "t.txt".into(),
            video_zoom: 1.0,
        })
    }
    fn file_name(&self) -> Option<String> {
        Some("ep1.ass".into())
    }
    fn peak_audio(&self) -> PeakAudio<'_> {
        PeakAudio::None
    }
}

struct PeakMedia {
    audio: FakePeakAudio,
}

impl MacroMediaPort for PeakMedia {
    fn frame_from_ms(&self, _: i64) -> Option<i64> {
        None
    }
    fn ms_from_frame(&self, _: i64) -> Option<i64> {
        None
    }
    fn frame_times(&self) -> Option<AegisubFrameTimes> {
        None
    }
    fn video_size(&self) -> Option<VideoSize> {
        None
    }
    fn keyframes(&self) -> Option<Vec<i64>> {
        None
    }
    fn frame(&mut self, _: i64, _: bool, reply: Box<dyn FnOnce(Option<VideoFrame>)>) {
        reply(None);
    }
    fn audio_selection(&self) -> Option<(i64, i64)> {
        None
    }
    fn project(&self) -> Option<ProjectProperties> {
        None
    }
    fn file_name(&self) -> Option<String> {
        None
    }
    fn peak_audio(&self) -> PeakAudio<'_> {
        match &self.audio {
            FakePeakAudio::None => PeakAudio::None,
            FakePeakAudio::Opening => PeakAudio::Opening,
            FakePeakAudio::Ready(a) => PeakAudio::Ready(a),
        }
    }
}

type PickerReply = Box<dyn FnOnce(Option<Vec<String>>)>;

#[derive(Default)]
struct FakePickerState {
    last: FilePickerRequest,
    reply: Option<PickerReply>,
    withdrawn: i32,
}

struct FakePicker(Rc<RefCell<FakePickerState>>);

impl FilePickerPort for FakePicker {
    fn pick(&mut self, request: FilePickerRequest, reply: Box<dyn FnOnce(Option<Vec<String>>)>) {
        let mut s = self.0.borrow_mut();
        s.last = request;
        s.reply = Some(reply);
    }
    fn withdraw(&mut self) {
        self.0.borrow_mut().withdrawn += 1;
    }
}

#[derive(Default)]
struct FakeResolutionState {
    last: ScriptResolutionRequest,
    reply: Option<Box<dyn FnOnce(Option<Resolution>)>>,
    withdrawn: i32,
}

struct FakeResolution(Rc<RefCell<FakeResolutionState>>);

impl ScriptResolutionPort for FakeResolution {
    fn resolve(
        &mut self,
        request: ScriptResolutionRequest,
        reply: Box<dyn FnOnce(Option<Resolution>)>,
    ) {
        let mut s = self.0.borrow_mut();
        s.last = request;
        s.reply = Some(reply);
    }
    fn withdraw(&mut self) {
        self.0.borrow_mut().withdrawn += 1;
    }
}

fn make_request(
    service: HostService,
    integers: Vec<i64>,
    strings: Vec<&str>,
) -> HostServiceRequest {
    HostServiceRequest {
        service,
        script: "/scripts/s.lua".into(),
        run: 7,
        integers,
        strings: strings.into_iter().map(ToOwned::to_owned).collect(),
        style: Vec::new(),
    }
}

fn collect_into(out: &Rc<RefCell<Vec<HostServiceReply>>>) -> Box<dyn FnOnce(HostServiceReply)> {
    let out = Rc::clone(out);
    Box::new(move |reply| out.borrow_mut().push(reply))
}

// parity: RouterTest.UnattachedPortsAnswerUnavailable
#[test]
fn router_unattached_ports_answer_unavailable() {
    let mut router = AutomationServiceRouter::new();
    let replies = Rc::new(RefCell::new(Vec::new()));
    for service in [
        HostService::FrameFromMs,
        HostService::VideoSize,
        HostService::Frame,
        HostService::ClipboardGet,
        HostService::TextExtents,
        HostService::OpenFiles,
        HostService::EditorCursor,
        HostService::StatusText,
    ] {
        router.handle(
            &make_request(service, vec![], vec![]),
            collect_into(&replies),
        );
    }
    let replies = replies.borrow();
    assert_eq!(replies.len(), 8);
    assert!(
        replies
            .iter()
            .all(|r| r.status == HostServiceStatus::Unavailable)
    );
}

// parity: RouterTest.GettextAnswersThroughTheTranslation
#[test]
fn router_gettext_answers_through_the_translation() {
    let mut router = AutomationServiceRouter::new();
    let replies = Rc::new(RefCell::new(Vec::new()));
    router.handle(
        &make_request(HostService::Gettext, vec![], vec!["Search bar"]),
        collect_into(&replies),
    );
    router.set_translation(|s| {
        if s == "Search bar" {
            "Pasek szukania".into()
        } else {
            s.to_owned()
        }
    });
    router.handle(
        &make_request(HostService::Gettext, vec![], vec!["Search bar"]),
        collect_into(&replies),
    );
    router.handle(
        &make_request(HostService::Gettext, vec![], vec!["no such key"]),
        collect_into(&replies),
    );
    router.handle(
        &make_request(HostService::Gettext, vec![], vec![]),
        collect_into(&replies),
    );
    let replies = replies.borrow();
    assert_eq!(replies.len(), 4);
    assert_eq!(replies[0].status, HostServiceStatus::Unavailable);
    assert_eq!(replies[1].strings, vec!["Pasek szukania"]);
    assert_eq!(replies[2].strings, vec!["no such key"]);
    assert_eq!(replies[3].strings, vec![""]);
}

// parity: RouterTest.MediaAnswersInTheirUnitsWithAegisubFrameRounding
#[test]
fn router_media_answers_in_their_units_with_aegisub_frame_rounding() {
    let (mut media, media_state) = FakeMedia::new();
    let mut router = AutomationServiceRouter::new();
    router.set_media(Some(&mut media));
    let replies = Rc::new(RefCell::new(Vec::new()));

    router.handle(
        &make_request(HostService::FrameFromMs, vec![1000], vec![]),
        collect_into(&replies),
    );
    router.handle(
        &make_request(HostService::MsFromFrame, vec![25], vec![]),
        collect_into(&replies),
    );
    router.handle(
        &make_request(HostService::VideoSize, vec![], vec![]),
        collect_into(&replies),
    );
    router.handle(
        &make_request(HostService::ProjectProperties, vec![], vec![]),
        collect_into(&replies),
    );
    media_state.borrow_mut().video = false;
    router.handle(
        &make_request(HostService::Keyframes, vec![], vec![]),
        collect_into(&replies),
    );

    let replies = replies.borrow();
    assert_eq!(replies.len(), 5);
    assert_eq!(replies[0].integers, vec![25]);
    assert_eq!(replies[1].integers, vec![980]);
    assert_eq!(replies[2].integers, vec![640, 360, 16, 9]);
    assert_eq!(replies[3].integers, vec![12]);
    assert_eq!(replies[3].strings, vec!["a.wav", "v.mkv", "", "t.txt"]);
    assert_eq!(replies[4].status, HostServiceStatus::Unavailable);
}

// parity: RouterTest.FramesAnswerWhenDecoded
#[test]
fn router_frames_answer_when_decoded() {
    let (mut media, media_state) = FakeMedia::new();
    let mut router = AutomationServiceRouter::new();
    router.set_media(Some(&mut media));
    let replies = Rc::new(RefCell::new(Vec::new()));

    router.handle(
        &make_request(HostService::Frame, vec![3, 1], vec![]),
        collect_into(&replies),
    );
    assert!(replies.borrow().is_empty());
    let pending = media_state.borrow_mut().pending_frame.take().unwrap();
    pending(Some(VideoFrame {
        width: 1,
        height: 1,
        bgra: vec![1, 2, 3, 4],
    }));
    let replies = replies.borrow();
    assert_eq!(replies.len(), 1);
    assert_eq!(replies[0].integers, vec![1, 1]);
    assert_eq!(replies[0].pixels.len(), 4);
}

// parity: RouterTest.FrameTimesCrossAsTheTableTheyAnswerFrom
#[test]
fn router_frame_times_cross_as_the_table_they_answer_from() {
    let (mut media, media_state) = FakeMedia::new();
    let held = media.frame_times().unwrap();
    let mut router = AutomationServiceRouter::new();
    router.set_media(Some(&mut media));
    let replies = Rc::new(RefCell::new(Vec::new()));

    router.handle(
        &make_request(HostService::FrameTimes, vec![], vec![]),
        collect_into(&replies),
    );
    let sent = {
        let replies = replies.borrow();
        let v = &replies[0].integers;
        assert!(v.len() >= 3);
        AegisubFrameTimes::from_timecodes(Timecodes {
            numerator: v[0],
            last: v[1],
            starts_ms: v[2..].to_vec(),
        })
    };
    let mut ms = -500;
    while ms <= 6000 {
        assert_eq!(sent.frame_from_ms(ms), held.frame_from_ms(ms), "ms={ms}");
        ms += 13;
    }
    for frame in -5..=150 {
        assert_eq!(
            sent.ms_from_frame(frame),
            held.ms_from_frame(frame),
            "frame={frame}"
        );
    }
    media_state.borrow_mut().video = false;
    router.handle(
        &make_request(HostService::FrameTimes, vec![], vec![]),
        collect_into(&replies),
    );
    assert_eq!(
        replies.borrow().last().unwrap().status,
        HostServiceStatus::Unavailable
    );
}

// parity: RouterTest.TextExtentsManyAnswersEachTextAsTextExtentsDoes
#[test]
fn router_text_extents_many_answers_each_text_as_text_extents_does() {
    let mut measure = CountingMeasure::new();
    let replies = Rc::new(RefCell::new(Vec::new()));
    {
        let mut router = AutomationServiceRouter::new();
        router.set_text_measure(Some(&mut measure));
        router.handle(
            &make_request(
                HostService::TextExtentsMany,
                vec![],
                vec!["ab", "missing", "abcd"],
            ),
            collect_into(&replies),
        );
    }
    let replies = replies.borrow();
    assert_eq!(replies.len(), 1);
    assert_eq!(replies[0].integers, vec![1, 0, 1]);
    assert_eq!(
        replies[0].numbers,
        vec![2.0, 2.0, 3.0, 4.0, 0.0, 0.0, 0.0, 0.0, 4.0, 2.0, 3.0, 4.0]
    );
    assert_eq!(measure.measured, vec!["ab", "missing", "abcd"]);
}

// parity: RouterTest.AFrameIsDecodedOnceForItsPixelsSizeAndCopy
#[test]
fn router_a_frame_is_decoded_once_for_its_pixels_size_and_copy() {
    let (mut media, media_state) = FakeMedia::new();
    let mut router = AutomationServiceRouter::new();
    router.set_media(Some(&mut media));
    let replies = Rc::new(RefCell::new(Vec::new()));

    router.handle(
        &make_request(HostService::FrameSize, vec![3, 1], vec![]),
        collect_into(&replies),
    );
    media_state.borrow_mut().pending_frame.take().unwrap()(Some(VideoFrame {
        width: 2,
        height: 1,
        bgra: vec![1, 2, 3, 4, 5, 6, 7, 8],
    }));
    router.handle(
        &make_request(HostService::FramePixel, vec![3, 1, 1, 0], vec![]),
        collect_into(&replies),
    );
    router.handle(
        &make_request(HostService::FramePixel, vec![3, 1, 2, 0], vec![]),
        collect_into(&replies),
    );
    router.handle(
        &make_request(HostService::Frame, vec![3, 1], vec![]),
        collect_into(&replies),
    );
    {
        let r = replies.borrow();
        assert_eq!(r.len(), 4);
        assert_eq!(media_state.borrow().frames, 1);
        assert_eq!(r[0].integers, vec![2, 1]);
        assert!(r[0].pixels.is_empty());
        assert_eq!(r[1].integers, vec![5, 6, 7]);
        assert_eq!(r[2].status, HostServiceStatus::Unavailable);
        assert_eq!(r[3].pixels.len(), 8);
    }

    router.handle(
        &make_request(HostService::FramePixel, vec![3, 0, 0, 0], vec![]),
        collect_into(&replies),
    );
    assert_eq!(media_state.borrow().frames, 2);

    let mut later = make_request(HostService::FramePixel, vec![3, 1, 0, 0], vec![]);
    later.run = 8;
    router.handle(&later, collect_into(&replies));
    assert_eq!(media_state.borrow().frames, 3);
    media_state.borrow_mut().pending_frame.take().unwrap()(Some(VideoFrame {
        width: 1,
        height: 1,
        bgra: vec![9, 9, 9, 9],
    }));
    router.withdraw();
    router.handle(&later, collect_into(&replies));
    assert_eq!(media_state.borrow().frames, 4);
}

// parity: RouterTest.OnePickerAtATimeAndAWithdrawnAnswerIsDropped
#[test]
fn router_one_picker_at_a_time_and_a_withdrawn_answer_is_dropped() {
    let picker_state = Rc::new(RefCell::new(FakePickerState::default()));
    let mut picker = FakePicker(Rc::clone(&picker_state));
    let mut router = AutomationServiceRouter::new();
    router.set_file_picker(Some(&mut picker));
    let replies = Rc::new(RefCell::new(Vec::new()));

    router.handle(
        &make_request(
            HostService::OpenFiles,
            vec![1, 0],
            vec!["Pick", "/d", "f.txt", "Text|*.txt"],
        ),
        collect_into(&replies),
    );
    {
        let ps = picker_state.borrow();
        assert_eq!(ps.last.mode, FilePickerMode::OpenMultiple);
        assert!(!ps.last.must_exist);
        assert_eq!(ps.last.dir, "/d");
        assert_eq!(ps.last.file, "f.txt");
        assert_eq!(ps.last.script, "/scripts/s.lua");
    }
    router.handle(
        &make_request(HostService::SaveFile, vec![1], vec!["Save", "", "", ""]),
        collect_into(&replies),
    );
    assert_eq!(replies.borrow().len(), 1);
    assert_eq!(replies.borrow()[0].status, HostServiceStatus::Unavailable);

    router.withdraw();
    assert_eq!(picker_state.borrow().withdrawn, 1);
    picker_state.borrow_mut().reply.take().unwrap()(Some(vec!["/d/late.txt".into()]));
    assert_eq!(replies.borrow().len(), 1);

    router.handle(
        &make_request(HostService::SaveFile, vec![0], vec!["Save", "", "", ""]),
        collect_into(&replies),
    );
    assert_eq!(picker_state.borrow().last.mode, FilePickerMode::Save);
    assert!(!picker_state.borrow().last.prompt_overwrite);
    picker_state.borrow_mut().reply.take().unwrap()(None);
    assert_eq!(replies.borrow().len(), 2);
    assert_eq!(replies.borrow()[1].status, HostServiceStatus::Unavailable);
}

// parity: RouterTest.TheScriptResolutionQuestionGoesToItsPort
#[test]
fn router_the_script_resolution_question_goes_to_its_port() {
    let res_state = Rc::new(RefCell::new(FakeResolutionState::default()));
    let mut port = FakeResolution(Rc::clone(&res_state));
    let mut router = AutomationServiceRouter::new();
    let replies = Rc::new(RefCell::new(Vec::new()));

    router.handle(
        &make_request(HostService::ScriptResolution, vec![0, 480], vec![]),
        collect_into(&replies),
    );
    assert_eq!(replies.borrow().len(), 1);
    assert_eq!(replies.borrow()[0].status, HostServiceStatus::Unavailable);

    router.set_script_resolution(Some(&mut port));
    router.handle(
        &make_request(HostService::ScriptResolution, vec![0, 480], vec![]),
        collect_into(&replies),
    );
    assert_eq!(res_state.borrow().last.script, "/scripts/s.lua");
    assert_eq!(
        res_state.borrow().last.written,
        Resolution {
            width: 0,
            height: 480
        }
    );
    assert_eq!(replies.borrow().len(), 1);
    res_state.borrow_mut().reply.take().unwrap()(Some(Resolution {
        width: 1920,
        height: 1080,
    }));
    assert_eq!(replies.borrow().len(), 2);
    assert_eq!(replies.borrow()[1].integers, vec![1920, 1080]);

    router.handle(
        &make_request(HostService::ScriptResolution, vec![0, 0], vec![]),
        collect_into(&replies),
    );
    res_state.borrow_mut().reply.take().unwrap()(None);
    assert_eq!(replies.borrow().len(), 3);
    assert_eq!(replies.borrow()[2].status, HostServiceStatus::Unavailable);

    router.handle(
        &make_request(HostService::ScriptResolution, vec![0, 0], vec![]),
        collect_into(&replies),
    );
    router.withdraw();
    assert_eq!(res_state.borrow().withdrawn, 1);
    res_state.borrow_mut().reply.take().unwrap()(Some(Resolution {
        width: 640,
        height: 360,
    }));
    assert_eq!(replies.borrow().len(), 3);
}

// parity: RouterTest.DecodePathUsesTheCurrentContext
#[test]
fn router_decode_path_uses_the_current_context() {
    let mut router = AutomationServiceRouter::new();
    let replies = Rc::new(RefCell::new(Vec::new()));
    router.set_path_context(linux_context);
    router.handle(
        &make_request(HostService::DecodePath, vec![], vec!["?user/x"]),
        collect_into(&replies),
    );
    let replies = replies.borrow();
    assert_eq!(replies.len(), 1);
    assert_eq!(replies[0].strings, vec!["/opt/hikari/Automation/x"]);
}

// parity: RouterTest.FrequencyPeaksReadTheAudioBox
#[test]
fn router_frequency_peaks_read_the_audio_box() {
    let replies = Rc::new(RefCell::new(Vec::new()));
    let mut media = PeakMedia {
        audio: FakePeakAudio::None,
    };
    {
        let mut router = AutomationServiceRouter::new();
        router.set_media(Some(&mut media));
        router.handle(
            &make_request(HostService::FrequencyPeaks, vec![0, 100, 0, 0, 0], vec![]),
            collect_into(&replies),
        );
    }
    media.audio = FakePeakAudio::Opening;
    {
        let mut router = AutomationServiceRouter::new();
        router.set_media(Some(&mut media));
        router.handle(
            &make_request(HostService::FrequencyPeaks, vec![0, 100, 0, 0, 0], vec![]),
            collect_into(&replies),
        );
    }
    media.audio = FakePeakAudio::Ready(LevelAudio::new(48_000, 50, 2048));
    {
        let mut router = AutomationServiceRouter::new();
        router.set_media(Some(&mut media));
        router.handle(
            &make_request(HostService::FrequencyPeaks, vec![0, 100, 0, 0, 0], vec![]),
            collect_into(&replies),
        );
        router.handle(
            &make_request(HostService::FrequencyPeaks, vec![0, 100, 0, 0, 40], vec![]),
            collect_into(&replies),
        );
        router.handle(
            &make_request(HostService::FrequencyPeaks, vec![-5, 100, 0, 0, 0], vec![]),
            collect_into(&replies),
        );
        router.handle(
            &make_request(HostService::FrequencyPeaks, vec![100, 100, 0, 0, 0], vec![]),
            collect_into(&replies),
        );
    }

    let r = replies.borrow();
    assert_eq!(r.len(), 6);
    assert_eq!(r[0].status, HostServiceStatus::Unavailable);
    assert_eq!(r[1].integers, vec![1]);
    assert_eq!(r[2].integers, vec![0, 0, 42, 85]);
    assert_eq!(r[2].numbers, vec![50.0, 0.0, 0.0]);
    assert_eq!(r[3].integers, vec![0, 0]);
    assert!(r[3].numbers.is_empty());
    assert_eq!(r[4].integers, vec![0]);
    assert_eq!(r[5].integers, vec![0]);
}

// parity: ScriptResolution.GeneratedLinesAreLaidOutWhereNoExistingLineMoves
#[test]
fn script_resolution_generated_lines_are_laid_out_where_no_existing_line_moves() {
    let events = "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n";
    let shown = load_doc(&format!(
        "[Script Info]\nTitle: x\n\n{events}Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a\n"
    ));
    let commented = load_doc(&format!(
        "[Script Info]\nTitle: x\n\n{events}Comment: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a\n"
    ));
    let written = load_doc(&format!(
        "[Script Info]\nPlayResX: 640\nPlayResY: 360\n\n{events}Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a\n"
    ));
    let video_res = Resolution {
        width: 1920,
        height: 1080,
    };
    let video = Some(video_res);
    assert_eq!(
        layout_resolution(&shown, video),
        Resolution {
            width: 384,
            height: 288
        }
    );
    assert_eq!(layout_resolution(&commented, video), video_res);
    assert_eq!(
        layout_resolution(&commented, None),
        Resolution {
            width: 1280,
            height: 720
        }
    );
    assert_eq!(
        layout_resolution(&written, video),
        Resolution {
            width: 640,
            height: 360
        }
    );
    let half = vec![MacroInfoLine {
        key: "PlayResY".into(),
        value: "480".into(),
    }];
    assert_eq!(
        layout_staged_resolution(&half, true, video),
        Resolution {
            width: 640,
            height: 480
        }
    );
    assert_eq!(
        layout_staged_resolution(&half, false, None),
        Resolution {
            width: 853,
            height: 480
        }
    );
}

// parity: ScriptResolution.AStampWritesOnlyMissingKeys
#[test]
fn script_resolution_a_stamp_writes_only_missing_keys() {
    let mut bare = load_doc("[Script Info]\nTitle: x\n");
    assert!(stamp_script_resolution(
        &mut bare,
        Resolution {
            width: 384,
            height: 288
        }
    ));
    assert_eq!(
        written_script_resolution(&bare),
        Resolution {
            width: 384,
            height: 288
        }
    );
    assert!(!stamp_script_resolution(
        &mut bare,
        Resolution {
            width: 1920,
            height: 1080
        }
    ));
    assert_eq!(
        written_script_resolution(&bare),
        Resolution {
            width: 384,
            height: 288
        }
    );
    let mut half = load_doc("[Script Info]\nPlayResY: 480\n");
    let resolved = script_resolution(&half);
    assert!(stamp_script_resolution(&mut half, resolved));
    assert_eq!(
        written_script_resolution(&half),
        Resolution {
            width: 640,
            height: 480
        }
    );
}

// parity: ScriptResolution.MissingValuesAreFoundWithoutWriting
#[test]
fn script_resolution_missing_values_are_found_without_writing() {
    let bare = load_doc("[Script Info]\nTitle: x\n");
    assert_eq!(
        written_script_resolution(&bare),
        Resolution {
            width: 0,
            height: 0
        }
    );
    assert!(lacks_script_resolution(written_script_resolution(&bare)));
    assert!(lacks_script_resolution(written_script_resolution(
        &load_doc("[Script Info]\nPlayResX: 1920\n")
    )));
    assert!(lacks_script_resolution(written_script_resolution(
        &load_doc("[Script Info]\nPlayResX: 0\nPlayResY: 720\n")
    )));
    assert!(!lacks_script_resolution(written_script_resolution(
        &load_doc("[Script Info]\nPlayResX: 640\nPlayResY: 360\n")
    )));
    assert_eq!(
        written_script_resolution(&load_doc(
            "[Script Info]\nPlayResX: 1\nPlayResX: 640\nPlayResY: 720p\n"
        )),
        Resolution {
            width: 640,
            height: 720
        }
    );
    assert_eq!(
        legacy_script_resolution(Resolution {
            width: 0,
            height: 0
        }),
        Resolution {
            width: 1280,
            height: 720
        }
    );
    assert_eq!(
        legacy_script_resolution(Resolution {
            width: 0,
            height: 480
        }),
        Resolution {
            width: 853,
            height: 480
        }
    );
    assert_eq!(
        legacy_script_resolution(Resolution {
            width: 1920,
            height: -1
        }),
        Resolution {
            width: 1920,
            height: 1080
        }
    );
    assert!(bare.script_info(b"PlayResX").is_none());
    let staged = vec![
        MacroInfoLine {
            key: "Title".into(),
            value: "x".into(),
        },
        MacroInfoLine {
            key: "PlayResY".into(),
            value: "480".into(),
        },
    ];
    assert_eq!(
        written_staged_script_resolution(&staged),
        Resolution {
            width: 0,
            height: 480
        }
    );
}

// parity: ScriptResolution.TheSuggestionIsTheVideosElseLegacys
#[test]
fn script_resolution_the_suggestion_is_the_videos_else_legacys() {
    let bare = written_script_resolution(&load_doc("[Script Info]\nTitle: x\n"));
    assert_eq!(
        suggested_script_resolution(
            bare,
            Some(Resolution {
                width: 1920,
                height: 1080
            })
        ),
        Resolution {
            width: 1920,
            height: 1080
        }
    );
    assert_eq!(
        suggested_script_resolution(bare, None),
        Resolution {
            width: 1280,
            height: 720
        }
    );
    assert_eq!(
        suggested_script_resolution(
            bare,
            Some(Resolution {
                width: 0,
                height: 0
            })
        ),
        Resolution {
            width: 1280,
            height: 720
        }
    );
    assert_eq!(
        suggested_script_resolution(
            written_script_resolution(&load_doc("[Script Info]\nPlayResY: 480\n")),
            None
        ),
        Resolution {
            width: 853,
            height: 480
        }
    );
    assert_eq!(
        suggested_script_resolution(
            Resolution {
                width: 0,
                height: 480
            },
            Some(Resolution {
                width: 320,
                height: 240
            })
        ),
        Resolution {
            width: 320,
            height: 240
        }
    );
    assert_eq!(
        suggested_script_resolution(
            Resolution {
                width: 1920,
                height: 0
            },
            Some(Resolution {
                width: 320,
                height: 240
            })
        ),
        Resolution {
            width: 320,
            height: 240
        }
    );
    assert_eq!(
        suggested_script_resolution(
            Resolution {
                width: -1,
                height: 1080
            },
            Some(Resolution {
                width: 720,
                height: 576
            })
        ),
        Resolution {
            width: 720,
            height: 576
        }
    );
    assert_eq!(
        suggested_script_resolution(
            Resolution {
                width: 1920,
                height: 0
            },
            Some(Resolution {
                width: 0,
                height: 240
            })
        ),
        Resolution {
            width: 1920,
            height: 1080
        }
    );
}

// parity: ScriptResolution.SettingItIsOneUndoableStep
#[test]
fn script_resolution_setting_it_is_one_undoable_step() {
    let mut session = DocumentSession::new(
        load_doc(
            "[Script Info]\nTitle: x\nPlayResY: 480\nScriptType: v4.00+\n\n[Events]\n\
             Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
             Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a\n",
        ),
        false,
    );
    let before = save_doc(session.document());
    let steps = session.history_size();
    set_script_resolution(
        &mut session,
        Resolution {
            width: 1920,
            height: 1080,
        },
    )
    .expect("set resolution");
    assert_eq!(session.history_size(), steps + 1);
    assert_eq!(
        session.history_steps().last().unwrap().name,
        SCRIPT_RESOLUTION_STEP.as_bytes()
    );
    let after = save_doc(session.document());
    assert!(
        after.starts_with(
            "[Script Info]\nTitle: x\nPlayResY: 1080\nScriptType: v4.00+\nPlayResX: 1920\n\n[Events]"
        ),
        "{after}"
    );
    set_script_resolution(
        &mut session,
        Resolution {
            width: 1920,
            height: 1080,
        },
    )
    .expect("idempotent");
    assert_eq!(session.history_size(), steps + 1);
    assert!(session.undo());
    assert_eq!(save_doc(session.document()), before);
    assert!(
        set_script_resolution(
            &mut session,
            Resolution {
                width: 0,
                height: 720
            }
        )
        .is_err()
    );
    session.set_read_only(true);
    assert!(
        set_script_resolution(
            &mut session,
            Resolution {
                width: 1280,
                height: 720
            }
        )
        .is_err()
    );
    assert_eq!(save_doc(session.document()), before);
}

// parity: ScriptResolution.StagedScriptInfoFollowsTheDocument
#[test]
fn script_resolution_staged_script_info_follows_the_document() {
    let mut info = vec![
        MacroInfoLine {
            key: "Title".into(),
            value: "x".into(),
        },
        MacroInfoLine {
            key: "PlayResX".into(),
            value: "1".into(),
        },
        MacroInfoLine {
            key: "PlayResX".into(),
            value: "2".into(),
        },
        MacroInfoLine {
            key: "WrapStyle".into(),
            value: "0".into(),
        },
    ];
    set_staged_script_resolution(
        &mut info,
        Resolution {
            width: 640,
            height: 360,
        },
    );
    assert_eq!(
        info,
        vec![
            MacroInfoLine {
                key: "Title".into(),
                value: "x".into(),
            },
            MacroInfoLine {
                key: "PlayResX".into(),
                value: "1".into(),
            },
            MacroInfoLine {
                key: "PlayResX".into(),
                value: "640".into(),
            },
            MacroInfoLine {
                key: "WrapStyle".into(),
                value: "0".into(),
            },
            MacroInfoLine {
                key: "PlayResY".into(),
                value: "360".into(),
            },
        ]
    );
}
