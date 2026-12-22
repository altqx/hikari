use std::path::Path;

use hikari_settings::{Defaults, FileStore};
use hikari_settings_import::SettingsImportStore;
use hikari_shell::SettingsEntity;

/// Opens the stored settings after applying the import Getting started left for this start.
pub(crate) fn open(user_folder: &Path, defaults: Defaults) -> SettingsEntity {
    let mut import = SettingsImportStore::for_user_folder(
        FileStore::open(user_folder, defaults),
        user_folder,
    );
    import.recover();
    SettingsEntity::from_file_store(import.into_settings())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use hikari_settings::{MemoryStorage, SettingValue, Settings, WindowId, ids};
    use hikari_settings_import::SettingsImportController;

    use super::*;

    struct TempFolder(PathBuf);

    impl TempFolder {
        fn new() -> Self {
            let path =
                std::env::temp_dir().join(format!("hikari-settings-start-{}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TempFolder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_first_start_after_bring_over_applies_the_old_profile_once() {
        let folder = TempFolder::new();
        let old = folder.0.join("old");
        let user = folder.0.join("user");
        for dir in [&old.join("Config"), &old.join("Dictionary"), &user] {
            fs::create_dir_all(dir).unwrap();
        }
        let mut config = String::from("[HikariSub v0.0.1-rc.1]\r\n");
        for i in 1..=11 {
            config.push_str(&format!("EDITBOX_TAG_BUTTON_VALUE{i}=\r\n"));
        }
        config.push_str("SUBS_RECENT_FILES={\r\n\t/media/a.ass\r\n}\r\n");
        fs::write(old.join("Config/Config.txt"), config).unwrap();
        fs::write(
            old.join("Config/Hotkeys.txt"),
            "[Kainote v0.9.0.1500]\r\nGLOBAL_SAVE_SUBS G=Ctrl-Alt-S\r\nScript shake.lua-0=Ctrl-Alt-M\r\n",
        )
        .unwrap();
        fs::write(old.join("Dictionary/UserDic.udic"), "Hikari\r\n").unwrap();

        let mut importer = SettingsImportController::new(
            Some(SettingsImportStore::for_user_folder(
                Settings::new(MemoryStorage::default()),
                &user,
            )),
            Vec::new(),
        );
        assert!(importer.add_root(&old.to_string_lossy()));
        assert!(importer.choose(&old.to_string_lossy()));
        importer.choose_all("proposed", true);
        assert!(importer.import_chosen_but(&Default::default()));

        let prerelease = Defaults::for_build(true);
        let mut started = open(&user, prerelease);
        assert_eq!(
            started.value("updater.checkForStable", WindowId(0)),
            SettingValue::Bool(false),
            "a prerelease build keeps its own defaults"
        );
        let shortcuts: Vec<String> = started
            .hotkey_overrides()
            .into_iter()
            .map(|h| format!("{} {}", h.action, h.shortcut))
            .collect();
        assert!(
            shortcuts.contains(&"GLOBAL_SAVE_SUBS Ctrl-Alt-S".to_owned()),
            "{shortcuts:?}"
        );
        let macros = started.automation_hotkeys();
        assert_eq!(macros.len(), 1, "{macros:?}");
        assert_eq!(macros[0].shortcut, "Ctrl+Alt+M");
        assert_eq!(
            started.hub().list(ids::RECENT_SUBTITLES, WindowId(0)),
            ["/media/a.ass"]
        );
        assert_eq!(
            fs::read_to_string(user.join("dictionaries/UserDic.udic")).unwrap(),
            "Hikari\r\n"
        );

        fs::write(user.join("dictionaries/UserDic.udic"), "Hikari\r\nmine\r\n").unwrap();
        drop(started);
        started = open(&user, prerelease);
        assert_eq!(started.automation_hotkeys().len(), 1);
        assert_eq!(
            fs::read_to_string(user.join("dictionaries/UserDic.udic")).unwrap(),
            "Hikari\r\nmine\r\n"
        );
    }
}
