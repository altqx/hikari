#![cfg(target_os = "linux")]

use std::process::Command;

use hikari_audio_output::{AudioOutputPort, CpalOutput, OutputFormat};

const CHILD: &str = "HIKARI_ALSA_DEFAULT_CHILD";

#[test]
fn plays_to_the_alsa_default_when_it_has_no_hint() {
    if std::env::var_os(CHILD).is_some() {
        let mut output = CpalOutput::default();
        let format = OutputFormat {
            sample_rate: 48_000,
            channels: 2,
        };
        output.open("", format).expect("the default output opens");
        assert!(
            output.open_device_id().ends_with("/default"),
            "opened {}",
            output.open_device_id()
        );
        return;
    }
    let config = std::env::temp_dir().join(format!("hikari-asound-{}.conf", std::process::id()));
    std::fs::write(&config, "pcm.!default { type null }\n").expect("write the ALSA config");
    let child = Command::new(std::env::current_exe().expect("this test binary"))
        .env("ALSA_CONFIG_PATH", &config)
        .env(CHILD, "1")
        .output();
    let _ = std::fs::remove_file(&config);
    let child = child.expect("run the child");
    assert!(
        child.status.success(),
        "{}",
        String::from_utf8_lossy(&child.stdout)
    );
}
