use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{AnyElement, App, Context, IntoElement as _, Subscription, Window};
use hikari_i18n::FluentArgs;
use hikari_settings::{MemoryStorage, Settings};
use hikari_settings_import::{SettingsImportStore, program_folder};
use hikari_shell::controls::{Button, ControlColours};
use hikari_shell::keymap_data::{LegacyScriptImport, MAX_LEGACY_HOTKEY_FILE_BYTES};
use hikari_shell::{
    CommandRegistry, FileDialogOutcome, FileDialogRole, FileDialogService, FileFilter, I18nHandle,
    KeymapHandle, LogNoticeRequest, LogSeverity, OpenFileRequest, all_files_filter, post_notice,
};
use serde_json::json;

use crate::own_rows::muted_note;
use crate::panel::SettingsPanelView;
use crate::qt_page::{RowFrame, card_note_block, divided_card_rows};

type ImportStore = SettingsImportStore<Settings<MemoryStorage>>;

const IMPORT_SETTINGS: &str = "GLOBAL_IMPORT_LEGACY_SETTINGS";

#[derive(Clone, Copy)]
struct LegacyState {
    available: bool,
    found: bool,
    can_roll_back: bool,
}

/// What the Settings window knows about old settings; read again when the window becomes active.
pub(crate) struct LegacySettings {
    state: LegacyState,
    _reread_on_activation: Subscription,
}

fn can_roll_back(user_folder: &Path) -> bool {
    ImportStore::for_user_folder(Settings::new(MemoryStorage::default()), user_folder)
        .can_roll_back()
}

fn import_settings(roll_back: bool, window: &mut Window, cx: &mut App) {
    let args = json!({ "rollBack": roll_back });
    if let Err(error) = CommandRegistry::dispatch_global(IMPORT_SETTINGS, &args, Some(window), cx) {
        eprintln!("{IMPORT_SETTINGS}: {error}");
    }
}

fn read_shortcuts(path: &Path) -> Option<String> {
    use std::io::Read as _;
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(MAX_LEGACY_HOTKEY_FILE_BYTES)
        .read_to_end(&mut bytes)
        .ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

fn import_shortcuts(path: &Path, cx: &mut App) {
    let Some(keymap) = cx.try_global::<KeymapHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let imported = read_shortcuts(path).map(|text| {
        keymap.update(cx, |keymap, cx| {
            keymap.import_legacy_script_shortcuts(&text, cx)
        })
    });
    let notice = shortcuts_notice(path, imported, cx);
    post_notice(cx, notice);
}

fn shortcuts_notice(
    path: &Path,
    imported: Option<LegacyScriptImport>,
    cx: &App,
) -> LogNoticeRequest {
    let i18n = cx.global::<I18nHandle>().0.read(cx);
    let title = i18n.get("options-import-legacy-shortcuts-a251f077");
    let Some(done) = imported else {
        let text = i18n.get("options-the-file-could-not-be");
        return LogNoticeRequest::new(LogSeverity::Error, title, text)
            .details(path.display().to_string());
    };
    let counted = |id: &str, count: usize| {
        let mut args = FluentArgs::new();
        args.set("count", count);
        i18n.format(id, &args)
    };
    let mut parts = vec![if done.added > 0 {
        counted("options-added-script-shortcut-s", done.added)
    } else {
        i18n.get("options-no-script-shortcuts-were-added")
            .into_owned()
    }];
    if done.kept > 0 {
        parts.push(counted("options-kept-the-keys-you-gave", done.kept));
    }
    if !done.skipped.is_empty() {
        parts.push(counted(
            "options-skipped-their-keys-are-taken",
            done.skipped.len(),
        ));
    }
    LogNoticeRequest::new(LogSeverity::Info, title, parts.join(" "))
        .details(done.skipped.join("\n"))
}

fn choose_shortcuts_file(cx: &mut App) {
    let Some(service) = cx.try_global::<FileDialogService>() else {
        return;
    };
    let backend = Arc::clone(service.backend());
    let prompt = "options-import-legacy-shortcuts-a251f077";
    let title = cx
        .global::<I18nHandle>()
        .0
        .read(cx)
        .get(prompt)
        .into_owned();
    let start: PathBuf = std::env::home_dir().unwrap_or_default();
    backend.open_files(
        OpenFileRequest {
            role: FileDialogRole::Custom("legacyHotkeys"),
            prompt_ftl: prompt.into(),
            filters: vec![
                FileFilter::new("options-shortcuts-hotkeys-txt", ["txt"]),
                all_files_filter(),
            ],
            multiple: false,
            initial_dir: Some(start.clone()),
        },
        start,
        title.into(),
        cx,
        Box::new(|outcome: FileDialogOutcome, cx: &mut App| {
            if let FileDialogOutcome::Selected(paths) = outcome
                && let Some(path) = paths.first()
            {
                import_shortcuts(path, cx);
            }
        }),
    );
}

impl SettingsPanelView {
    fn legacy_state(&mut self, window: &mut Window, cx: &mut Context<Self>) -> LegacyState {
        if let Some(legacy) = &self.legacy {
            return legacy.state;
        }
        let store = self.settings.read(cx).file_store();
        let folder = store.map(|store| store.files().folder().to_path_buf());
        let places = ImportStore::default_candidates(&program_folder());
        let state = LegacyState {
            available: folder.is_some(),
            found: !ImportStore::discover_roots(&places).is_empty(),
            can_roll_back: folder.is_some_and(|folder| can_roll_back(&folder)),
        };
        self.legacy = Some(LegacySettings {
            state,
            _reread_on_activation: cx.observe_window_activation(window, |this, _, cx| {
                this.legacy = None;
                cx.notify();
            }),
        });
        state
    }

    pub(crate) fn legacy_section(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let legacy = self.legacy_state(window, cx);
        let import = Button::new(
            "settings-import-legacy",
            self.tr("options-import-settings", cx),
        )
        .icon("import")
        .disabled(!legacy.available)
        .on_click(|_, window, cx| import_settings(false, window, cx));
        let mut buttons = vec![import.into_any_element()];
        if legacy.can_roll_back {
            let roll_back = Button::new(
                "settings-roll-back-import",
                self.tr("options-roll-back-the-last-import", cx),
            )
            .icon("undo")
            .on_click(|_, window, cx| import_settings(true, window, cx));
            buttons.push(roll_back.into_any_element());
        }
        let shortcuts = Button::new(
            "settings-import-legacy-shortcuts",
            self.tr("options-import-legacy-shortcuts-8d49fa7c", cx),
        )
        .icon("import")
        .tooltip(self.tr("options-adds-the-script-shortcuts-of", cx))
        .on_click(|_, _, cx| choose_shortcuts_file(cx));

        let settings = RowFrame::plain("legacy-settings", self.tr("options-hikarisub-0-0-x", cx));
        let scripts = RowFrame::plain("legacy-shortcuts", self.tr("options-script-shortcuts", cx));
        let mut rows = vec![self.render_frame(settings, buttons, window, cx)];
        if legacy.available && !legacy.found {
            let text = self.tr("settings-import-nothing-to-import-was-found", cx);
            rows.push(card_note_block(muted_note(text, cx)));
        }
        rows.push(self.render_frame(scripts, vec![shortcuts.into_any_element()], window, cx));
        divided_card_rows(rows, &ControlColours::active(cx))
    }
}
