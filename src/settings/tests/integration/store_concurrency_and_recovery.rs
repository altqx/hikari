use crate::TempDir;
use hikari_settings::{
    Defaults, FileStorage, FileStore, SettingsStorage, ids, write_file_atomically,
};
use std::fs;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

#[test]
fn a_file_that_cannot_be_written_is_written_later() {
    let tmp = TempDir::new("write-later");
    let state = tmp.path().join("state.json");
    let mut store = FileStore::open(tmp.path(), Defaults::default());
    fs::create_dir_all(state.join("x")).unwrap();

    store
        .set(ids::RECENT_VIDEO, vec![String::from("/v.mkv")])
        .unwrap();
    assert!(!store.flush());
    assert!(state.is_dir());

    fs::remove_dir_all(&state).unwrap();
    assert!(store.flush());
    assert!(fs::read_to_string(&state).unwrap().contains("/v.mkv"));
}

#[test]
fn a_replaced_file_reloads_after_each_save() {
    let tmp = TempDir::new("reloads-after-save");
    let file = tmp.path().join("settings.toml");
    let mut store = FileStore::open(tmp.path(), Defaults::default());
    store.set(ids::AUDIO_VOLUME, 70i64).unwrap();
    assert!(store.flush());

    for n in 1..=20i64 {
        let text = format!("version = 1\n\n[audio]\nvolume = {n}\n");
        write_file_atomically(&file, text.as_bytes(), None).expect("external replace");
        let reloaded = store.reload_settings();
        assert!(reloaded.failure.is_none());
        assert_eq!(
            store.integer(ids::AUDIO_VOLUME, hikari_settings::WindowId(0)),
            n
        );
    }
    assert_eq!(
        store.integer(ids::AUDIO_VOLUME, hikari_settings::WindowId(0)),
        20
    );
    assert!(store.files().file_problem().is_none());
}

#[test]
fn a_hikari_ini_that_cannot_be_read_is_not_converted() {
    let tmp = TempDir::new("unreadable-ini");
    let ini = tmp.path().join("hikari.ini");
    let file = tmp.path().join("settings.toml");

    #[cfg(unix)]
    {
        fs::write(&ini, "[profile]\naudio.volume=70\n").unwrap();
        fs::set_permissions(&ini, fs::Permissions::from_mode(0o000)).unwrap();
        if fs::File::open(&ini).is_ok() {
            return;
        }
    }
    #[cfg(not(unix))]
    fs::create_dir_all(&ini).unwrap();

    {
        let mut storage = FileStorage::open(tmp.path());
        assert!(!storage.converted());
        assert_eq!(storage.problems().len(), 1);
        assert_eq!(
            storage.problems()[0]
                .file
                .file_name()
                .and_then(|n| n.to_str()),
            Some("hikari.ini")
        );
        let delay = hikari_settings::find_setting(ids::AUDIO_DELAY).unwrap();
        storage.write(delay, hikari_settings::SettingValue::Int(5));
        assert!(!storage.flush());
    }
    assert!(!file.exists());
    assert!(!tmp.path().join("hikari.ini.old").exists());

    #[cfg(unix)]
    fs::set_permissions(&ini, fs::Permissions::from_mode(0o600)).unwrap();
    #[cfg(not(unix))]
    {
        fs::remove_dir_all(&ini).unwrap();
        fs::write(&ini, "[profile]\naudio.volume=70\n").unwrap();
    }
    let again = FileStorage::open(tmp.path());
    assert!(again.converted());
    let vol = hikari_settings::find_setting(ids::AUDIO_VOLUME).unwrap();
    assert_eq!(
        again.read(vol),
        Some(hikari_settings::SettingValue::Int(70))
    );
}
