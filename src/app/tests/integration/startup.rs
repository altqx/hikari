#![forbid(unsafe_code)]

use std::process::Command;

#[test]
fn hikari_app_startup() {
    let output = Command::new(env!("CARGO_BIN_EXE_hikarisub"))
        .arg("--version")
        .output()
        .expect("run hikarisub --version");
    assert!(
        output.status.success(),
        "hikarisub --version failed (status {:?}):\n{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains(env!("CARGO_PKG_VERSION")),
        "expected package version in stdout, got: {stdout:?}"
    );
}

#[test]
fn unknown_cli_flags_and_incomplete_git_drivers_exit_2() {
    let bin = env!("CARGO_BIN_EXE_hikarisub");

    for flag in ["--definitely-not-a-flag", "-z"] {
        let output = Command::new(bin).arg(flag).output().expect("run hikarisub");
        assert_eq!(output.status.code(), Some(2), "flag={flag}");
        assert!(output.stdout.is_empty(), "stdout for {flag}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains(&format!("Unknown option: {flag}")),
            "unexpected stderr for {flag}: {stderr:?}"
        );
    }

    for driver in ["--git-diff-driver", "--git-merge-driver"] {
        let output = Command::new(bin)
            .arg(driver)
            .output()
            .expect("run hikarisub");
        assert_eq!(output.status.code(), Some(2), "driver={driver}");
        assert!(output.stdout.is_empty(), "stdout for {driver}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("usage:") && stderr.contains(driver),
            "unexpected stderr for {driver}: {stderr:?}"
        );
    }
}
