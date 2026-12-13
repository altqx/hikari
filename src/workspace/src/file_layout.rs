use hikari_document::document_files::{DocumentFiles, FileReadPort, HIKARI_LAYOUT_KEY};
use hikari_document::{DocumentId, FilePort, LAYOUT_KEY, SubtitleDocument};
use hikari_settings::{Hub, Settings, SettingsStorage, WindowId, ids};

/// Returns whether saving and restoring per-file panel layouts is enabled in `settings`.
pub fn layout_in_file_enabled<S: SettingsStorage>(settings: &Settings<S>) -> bool {
    settings.boolean(ids::SUBTITLES_LAYOUT_IN_FILE)
}

/// Returns whether saving and restoring per-file panel layouts is enabled in `hub` for `window`.
pub fn layout_in_file_enabled_for_window(hub: &Hub, window: WindowId) -> bool {
    hub.boolean(ids::SUBTITLES_LAYOUT_IN_FILE, window)
}

/// Returns the non-empty layout bytes to embed on save when `subtitles.layoutInFile` is enabled.
pub fn layout_to_embed<S: SettingsStorage>(
    settings: &Settings<S>,
    encoded_layout: impl FnOnce() -> Option<Vec<u8>>,
) -> Option<Vec<u8>> {
    if !layout_in_file_enabled(settings) {
        return None;
    }
    encoded_layout().filter(|bytes| !bytes.is_empty())
}

/// Returns the non-empty layout bytes to embed on save for `window` when `subtitles.layoutInFile` is enabled.
pub fn layout_to_embed_for_window(
    hub: &Hub,
    window: WindowId,
    encoded_layout: impl FnOnce() -> Option<Vec<u8>>,
) -> Option<Vec<u8>> {
    if !layout_in_file_enabled_for_window(hub, window) {
        return None;
    }
    encoded_layout().filter(|bytes| !bytes.is_empty())
}

fn read_hikari_layout(doc: &SubtitleDocument) -> Option<Vec<u8>> {
    doc.hikari_property(HIKARI_LAYOUT_KEY)
        .or_else(|| doc.hikari_property(LAYOUT_KEY))
        .filter(|bytes| !bytes.is_empty())
        .map(|bytes| bytes.to_vec())
}

/// Reads the saved `[Hikari]` panel layout from `doc` when `subtitles.layoutInFile` is enabled.
pub fn saved_file_layout<S: SettingsStorage>(
    settings: &Settings<S>,
    doc: &SubtitleDocument,
) -> Option<Vec<u8>> {
    if !layout_in_file_enabled(settings) {
        return None;
    }
    read_hikari_layout(doc)
}

/// Reads the saved `[Hikari]` panel layout from `doc` for `window` when `subtitles.layoutInFile` is enabled.
pub fn saved_file_layout_for_window(
    hub: &Hub,
    window: WindowId,
    doc: &SubtitleDocument,
) -> Option<Vec<u8>> {
    if !layout_in_file_enabled_for_window(hub, window) {
        return None;
    }
    read_hikari_layout(doc)
}

/// Installs a [`DocumentFiles::set_layout_source`] callback gated by `enabled`.
pub fn attach_layout_source<R: FileReadPort, P: FilePort>(
    files: &mut DocumentFiles<R, P>,
    mut enabled: impl FnMut() -> bool + 'static,
    mut provider: impl FnMut(DocumentId) -> Option<Vec<u8>> + 'static,
) {
    files.set_layout_source(move |doc_id| {
        if !enabled() {
            return None;
        }
        provider(doc_id).filter(|bytes| !bytes.is_empty())
    });
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::BTreeMap;
    use std::rc::Rc;

    use hikari_ass::{load_ass, load_srt};
    use hikari_document::document_files::{
        DocumentFiles, FileReadPort, HIKARI_LAYOUT_KEY, ReadError,
    };
    use hikari_document::{DestinationKey, FilePort, PermitId, SubtitleDocument};
    use hikari_settings::{Defaults, Hub, MemoryStorage, Settings, WindowId, ids};

    use super::{
        attach_layout_source, layout_to_embed, layout_to_embed_for_window, saved_file_layout,
        saved_file_layout_for_window,
    };

    #[derive(Clone, Default)]
    struct MemDisk {
        files: Rc<RefCell<BTreeMap<String, Vec<u8>>>>,
    }

    impl FileReadPort for MemDisk {
        fn read(&self, destination: &DestinationKey) -> Result<Vec<u8>, ReadError> {
            self.files
                .borrow()
                .get(&destination.0)
                .cloned()
                .ok_or(ReadError::NotFound)
        }
    }

    #[derive(Default)]
    struct MemPort {
        written: BTreeMap<String, Vec<u8>>,
    }

    impl FilePort for MemPort {
        fn start_write(&mut self, _permit: PermitId, destination: &DestinationKey, bytes: Vec<u8>) {
            self.written.insert(destination.0.clone(), bytes);
        }

        fn request_cancel(&mut self, _permit: PermitId) {}
    }

    #[test]
    fn layout_in_file_gates_ass_save_and_open_roundtrip() {
        let settings = Rc::new(RefCell::new(Settings::with_defaults(
            MemoryStorage::default(),
            Defaults::default(),
        )));
        let disk = MemDisk::default();
        let mut files = DocumentFiles::new(disk, MemPort::default());

        let settings_for_hook = Rc::clone(&settings);
        attach_layout_source(
            &mut files,
            move || {
                settings_for_hook
                    .borrow()
                    .boolean(ids::SUBTITLES_LAYOUT_IN_FILE)
            },
            |_| Some(b"base64-layout-payload".to_vec()),
        );

        let ass_doc = files.create_new();
        let dest = DestinationKey("/tmp/ep01.ass".to_owned());

        let plan_on = files
            .prepare_save(ass_doc, Some(dest.clone()))
            .expect("prepare save with layout enabled");
        assert_eq!(
            plan_on.layout.as_deref(),
            Some(b"base64-layout-payload".as_slice())
        );
        let saved_on = SubtitleDocument::new(load_ass(&plan_on.bytes).document);
        assert_eq!(
            saved_on.hikari_property(HIKARI_LAYOUT_KEY),
            Some(b"base64-layout-payload".as_slice())
        );
        assert_eq!(
            saved_file_layout(&settings.borrow(), &saved_on).as_deref(),
            Some(b"base64-layout-payload".as_slice())
        );

        settings
            .borrow_mut()
            .set(ids::SUBTITLES_LAYOUT_IN_FILE, false)
            .unwrap();
        assert_eq!(saved_file_layout(&settings.borrow(), &saved_on), None);
        assert_eq!(
            layout_to_embed(&settings.borrow(), || Some(b"payload".to_vec())),
            None
        );

        let plan_off = files
            .prepare_save(ass_doc, Some(dest))
            .expect("prepare save with layout disabled");
        assert_eq!(plan_off.layout, None);
        let saved_off = SubtitleDocument::new(load_ass(&plan_off.bytes).document);
        assert_eq!(saved_off.hikari_property(HIKARI_LAYOUT_KEY), None);

        let mut hub = Hub::new(Defaults::default());
        let window = WindowId(1);
        hub.open_window(window, None, false);
        assert_eq!(
            saved_file_layout_for_window(&hub, window, &saved_on).as_deref(),
            Some(b"base64-layout-payload".as_slice())
        );
        assert_eq!(
            layout_to_embed_for_window(&hub, window, || Some(Vec::new())),
            None
        );
        hub.set(ids::SUBTITLES_LAYOUT_IN_FILE, false).unwrap();
        assert_eq!(saved_file_layout_for_window(&hub, window, &saved_on), None);

        let srt = SubtitleDocument::new(
            load_srt(b"1\r\n00:00:01,000 --> 00:00:02,000\r\nHi\r\n").document,
        );
        assert_eq!(files.layout_to_save(ass_doc, &srt), None);
    }
}
