use std::path::Path;

use hikari_document::{LAYOUT_KEY, SubtitleDocument};
use hikari_settings::{Hub, WindowId, ids};

/// Returns whether saving and restoring per-file panel layouts is enabled in `hub` for `window`.
pub fn layout_in_file_enabled_for_window(hub: &Hub, window: WindowId) -> bool {
    hub.boolean(ids::SUBTITLES_LAYOUT_IN_FILE, window)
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
    doc.hikari_property(LAYOUT_KEY)
        .filter(|bytes| !bytes.is_empty())
        .map(|bytes| bytes.to_vec())
}

fn stem_before_last_dot(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_str()?;
    match name.rfind('.') {
        Some(dot) if dot > 0 => Some(name[..dot].to_owned()),
        _ => Some(name.to_owned()),
    }
}

/// Returns true when Save must open a Save As dialog because the document is untitled or
/// `subtitles.saveWithVideoName` is enabled and the subtitle's stem differs from the video's stem.
pub fn needs_save_dialog_for_video_name(
    save_with_video_name: bool,
    subtitle_path: Option<&Path>,
    video_path: Option<&Path>,
) -> bool {
    let Some(sub_path) = subtitle_path.filter(|p| !p.as_os_str().is_empty()) else {
        return true;
    };
    if !save_with_video_name {
        return false;
    }
    let Some(vid_path) = video_path.filter(|p| !p.as_os_str().is_empty()) else {
        return false;
    };
    stem_before_last_dot(sub_path) != stem_before_last_dot(vid_path)
}

#[cfg(test)]
mod tests {
    use hikari_ass::load_ass;
    use hikari_document::{LAYOUT_KEY, SubtitleDocument};
    use hikari_settings::{Defaults, Hub, WindowId, ids};

    use super::{needs_save_dialog_for_video_name, saved_file_layout_for_window};

    #[test]
    fn layout_in_file_gates_the_saved_layout() {
        let mut saved_on = SubtitleDocument::new(load_ass(b"[Script Info]\n").document);
        saved_on.set_hikari_property(LAYOUT_KEY, b"base64-layout-payload".to_vec());
        let mut hub = Hub::new(Defaults::default());
        let window = WindowId(1);
        hub.open_window(window, None, false);
        assert_eq!(
            saved_file_layout_for_window(&hub, window, &saved_on).as_deref(),
            Some(b"base64-layout-payload".as_slice())
        );
        hub.set(ids::SUBTITLES_LAYOUT_IN_FILE, false).unwrap();
        assert_eq!(saved_file_layout_for_window(&hub, window, &saved_on), None);
    }

    #[test]
    fn save_with_video_name_routes_the_save_dialog() {
        use std::path::Path;

        let video = Path::new("/shows/ep.01.mkv");
        let matching = Path::new("/drafts/ep.01.ass");
        let different = Path::new("/drafts/rough.ass");

        assert!(needs_save_dialog_for_video_name(false, None, Some(video)));
        assert!(!needs_save_dialog_for_video_name(
            false,
            Some(different),
            Some(video)
        ));
        assert!(!needs_save_dialog_for_video_name(
            true,
            Some(matching),
            Some(video)
        ));
        assert!(needs_save_dialog_for_video_name(
            true,
            Some(different),
            Some(video)
        ));
    }
}
