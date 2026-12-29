use hikari_automation::*;
use hikari_lua_protocol::{HostService, HostServiceRequest};
use std::cell::RefCell;
use std::rc::Rc;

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

#[test]
fn decode_path_legacy_quirks_are_pinned() {
    let c = linux_context();
    assert_eq!(decode_automation_path("?axxix/f", &c), "/media/show/f");
    assert_eq!(decode_automation_path("?other/f", &c), "?other/f");
    assert_eq!(decode_automation_path("?auxié/f", &c), "/media/show/f");
    assert_eq!(decode_automation_path("?videé", &c), "/media/show");
    assert_eq!(decode_automation_path("?a", &c), "?a");
    assert_eq!(decode_automation_path("C:\\x\\y", &c), "C:/x/y");
    let mut none = c;
    none.subtitle_path.clear();
    assert_eq!(decode_automation_path("?script/out.ass", &none), "/out.ass");
}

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

type PickReply = Box<dyn FnOnce(Option<Vec<String>>)>;

#[derive(Default)]
struct OpenPickers(Vec<PickReply>);

impl FilePickerPort for OpenPickers {
    fn pick(&mut self, _: FilePickerRequest, reply: PickReply) {
        self.0.push(reply);
    }

    fn withdraw(&mut self) {}
}

#[test]
fn a_withdrawn_file_picker_leaves_the_next_runs_picker_open() {
    let memory = RouterMemory::default();
    let mut pickers = OpenPickers::default();
    let answers = Rc::new(RefCell::new(Vec::new()));
    for run in [1, 2] {
        memory.withdraw();
        let mut router = AutomationServiceRouter::with_memory(&memory);
        router.set_file_picker(Some(&mut pickers));
        let answers = Rc::clone(&answers);
        router.handle(
            &HostServiceRequest {
                service: HostService::OpenFiles,
                run,
                ..HostServiceRequest::default()
            },
            Box::new(move |reply| answers.borrow_mut().push((run, reply.strings))),
        );
    }
    for reply in pickers.0 {
        reply(Some(vec!["/picked.ass".to_owned()]));
    }
    assert_eq!(*answers.borrow(), [(2, vec!["/picked.ass".to_owned()])]);
}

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

#[test]
fn a_script_named_through_a_mapped_drive_is_in_the_folder_behind_it() {
    let behind_drive: BehindDrive = |path, _| {
        let rest = path.strip_prefix(r"Z:\")?;
        Some(format!(r"\\nas\subs\{rest}"))
    };
    let roots = [r"D:\other".to_owned(), r"\\nas\subs\show".to_owned()];
    let cases = [
        (r"\\nas\subs\show\fx.lua", Some(1)),
        (r"Z:\show\fx.lua", Some(1)),
        (r"Z:\show\kfx\fx.lua", Some(1)),
        (r"D:\other\fx.lua", Some(0)),
        (r"Z:\show2\fx.lua", None),
        (r"Z:\show\..\fx.lua", None),
        (r"X:\show\fx.lua", None),
    ];
    for (script, holding) in cases {
        let found = |behind| folder_holding(script, &roots, true, behind);
        assert_eq!(found(Some(behind_drive)), holding, "{script}");
        let without_drives = holding.filter(|_| !script.starts_with('Z'));
        assert_eq!(found(None), without_drives, "{script}");
    }
    assert_eq!(
        include_folders_for(r"Z:\show\fx.lua", &[], &roots, true, Some(behind_drive)),
        [r"\\nas\subs\show\.hikari\automation\include"]
    );
}

#[test]
fn a_trusted_share_holds_its_scripts_with_either_slash_and_no_others() {
    let trusted = [r"\\localhost\hstest\plain", "//localhost/hstest/plain/"];
    let scripts = [
        (r"\\localhost\hstest\plain\fx.lua", true),
        ("//localhost/hstest/plain/fx.lua", true),
        (r"//LocalHost/hstest\Plain/sub\fx.lua", true),
        (r"\\localhost\hstest\plain2\fx.lua", false),
        ("//localhost/hstest/plain2/fx.lua", false),
        (r"\\localhost\hstest\plain\..\other\fx.lua", false),
        ("//localhost/hstest/plain/../other/fx.lua", false),
        (r"//localhost/hstest/plain/sub\..\..\other/fx.lua", false),
        ("//localhost/hstest/plain/", false),
        ("//other/hstest/plain/fx.lua", false),
        ("/localhost/hstest/plain/fx.lua", false),
    ];
    for folder in trusted {
        for (script, inside) in scripts {
            assert_eq!(
                script_in_folder(script, folder, true),
                inside,
                "{script} in {folder}"
            );
        }
    }
    assert!(!script_in_folder(
        r"/subs\plain/fx.lua",
        "/subs/plain",
        false
    ));
}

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
