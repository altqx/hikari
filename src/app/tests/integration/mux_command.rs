#![cfg(target_os = "linux")]

use std::fs;
use std::process::Command;

#[test]
fn the_mux_command_ends_and_leaves_its_settings_as_they_are() {
    let folder = std::env::temp_dir().join(format!("hikari-mux-command-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    let (user, show) = (folder.join("user"), folder.join("show"));
    fs::create_dir_all(&user).unwrap();
    fs::create_dir_all(&show).unwrap();
    let run = |args: &[&str]| {
        let mut command = Command::new("timeout");
        command
            .args(["-k", "5", "120"])
            .arg(env!("CARGO_BIN_EXE_hikarisub"));
        command.arg("mux").args(args).current_dir(&show);
        command.env("HIKARISUB_USER_DIR", &user);
        command.output().unwrap()
    };

    let help = run(&["--help"]);
    assert_eq!(help.status.code(), Some(0), "{help:?}");
    assert!(help.stdout.starts_with(b"hikarisub mux"));

    let settings = user.join("settings.toml");
    fs::write(&settings, "version = 1\n[mux\n").unwrap();
    let refused = run(&["--all"]);
    assert_eq!(refused.status.code(), Some(2), "{refused:?}");
    assert!(String::from_utf8_lossy(&refused.stderr).contains("settings.toml: "));
    assert_eq!(fs::read(&settings).unwrap(), b"version = 1\n[mux\n");
    assert_eq!(fs::read_dir(&user).unwrap().count(), 1);
    fs::remove_file(&settings).unwrap();

    for file in ["ep04.mkv", "art/cover.jpg", "alt/cover.jpg"] {
        let file = show.join(file);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, file.to_string_lossy().as_bytes()).unwrap();
    }
    let shown = show.display();
    let track = r"files\0\tracks\numberOfEntries=1
files\0\tracks\0\type=1
files\0\tracks\0\muxThis=true
files\0\tracks\0\name=Clean";
    let mtxcfg = format!(
        r"[MKVToolNix%20GUI%20Settings]
type=MuxConfig
version=2
[input]
files\numberOfEntries=1
files\0\fileName={shown}/ep04.mkv
{track}
attachments\numberOfEntries=2
attachments\0\fileName={shown}/art/cover.jpg
attachments\1\fileName={shown}/alt/cover.jpg
"
    );
    fs::write(show.join("old.mtxcfg"), mtxcfg).unwrap();
    let import = ["--import-mtxcfg", "old.mtxcfg", "-o", "ep04.mux.hss"];
    let imported = run(&import);
    assert_eq!(imported.status.code(), Some(0), "{imported:?}");
    let recipe = fs::read_to_string(show.join("ep04.mux.hss")).unwrap();
    assert!(!recipe.contains("ep04.mkv"), "{recipe}");
    for kept in [
        "name: Clean",
        "[mux-attachment cover.jpg]",
        "file: art/cover.jpg",
        "[mux-attachment cover (2).jpg]",
        "file: alt/cover.jpg",
    ] {
        assert!(recipe.contains(kept), "{kept} in {recipe}");
    }
    assert_eq!(run(&import).status.code(), Some(2));
    fs::remove_dir_all(folder).unwrap();
}
