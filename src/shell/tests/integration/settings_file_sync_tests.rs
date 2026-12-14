use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use gpui::AppContext as _;
use hikari_settings::{Defaults, FileStore, WindowId, ids};
use hikari_shell::{SettingsEntity, install_settings_file_sync};

struct TempFolder(PathBuf);

impl TempFolder {
    fn new(tag: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let path = std::env::temp_dir().join(format!("hk-{tag}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempFolder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[gpui::test]
fn a_settings_change_is_on_disk_after_the_next_tick(cx: &mut gpui::TestAppContext) {
    let folder = TempFolder::new("settings-sync");
    let settings = cx.new(|_| SettingsEntity::open_folder(&folder.0, Defaults::default()));
    cx.update(|cx| install_settings_file_sync(settings.clone(), cx));

    settings
        .update(cx, |s, cx| s.set(ids::EDITOR_HIDE_TAGS, true, cx))
        .unwrap();
    settings
        .update(cx, |s, cx| s.set(ids::PROGRAM_LANGUAGE, "pl", cx))
        .unwrap();
    cx.run_until_parked();

    assert!(!settings.read_with(cx, |s, _| s.is_dirty()));
    let reread = FileStore::open(&folder.0, Defaults::default());
    assert!(reread.hub().boolean(ids::EDITOR_HIDE_TAGS, WindowId(0)));
    assert_eq!(reread.hub().text(ids::PROGRAM_LANGUAGE, WindowId(0)), "pl");
}
