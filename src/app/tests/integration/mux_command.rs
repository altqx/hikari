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
    fs::remove_dir_all(folder).unwrap();
}
