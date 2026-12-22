use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use hikari_editor_core::{
    Channels, ColourPickerState, PointerButton, PointerEventKind, PointerSample, ScreenPoint,
    ScreenRect, ScreenSize, TagColour, ass_colour_text, colour_to_html, hsl_to_hsv, hsl_to_rgb,
    hsv_to_hsl, hsv_to_rgb, html_to_colour, move_to_pointer_origin, rgb_to_hsl, rgb_to_hsv,
};
use hikari_settings::{FileStorage, MemoryStorage, Settings, ids};

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "hikari-editor-core-{label}-{}-{id}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

#[test]
fn legacy_colour_space_fixtures() {
    assert_eq!(hsl_to_rgb(171, 255, 128), Channels::new(0, 0, 255));
    assert_eq!(hsl_to_rgb(10, 0, 77), Channels::new(77, 77, 77));
    assert_eq!(hsv_to_rgb(255, 255, 200), Channels::new(200, 0, 0));
    assert_eq!(hsv_to_rgb(43, 255, 255), Channels::new(255, 255, 0));
    assert_eq!(rgb_to_hsv(0, 0, 0), Channels::new(0, 255, 0));
    assert_eq!(rgb_to_hsl(0, 0, 255), Channels::new(170, 255, 127));
    assert_eq!(rgb_to_hsv(0, 0, 255), Channels::new(170, 255, 255));
    assert_eq!(rgb_to_hsv(255, 128, 0), Channels::new(21, 255, 255));
    assert_eq!(hsv_to_hsl(170, 255, 255), Channels::new(170, 255, 127));
    assert_eq!(hsl_to_hsv(170, 255, 127), Channels::new(170, 255, 254));
    assert_eq!(colour_to_html(255, 128, 0), "#FF8000");
    assert_eq!(html_to_colour(" #ff8000\t"), Channels::new(255, 128, 0));
    assert_eq!(html_to_colour("#f80"), Channels::new(255, 136, 0));
    assert_eq!(html_to_colour("#ff800"), Channels::default());
    assert_eq!(html_to_colour("#-1+f00"), Channels::new(255, 15, 0));
    assert_eq!(html_to_colour("0x0000"), Channels::default());
    assert_eq!(
        ass_colour_text(TagColour::rgba_ass(255, 128, 0, 0x80), false, false),
        "&H0080FF&"
    );
}

#[test]
fn switch_clicks_is_a_persisted_option() {
    let dir = TempDir::new("colour-switch-clicks");
    {
        let mut store = Settings::new(FileStorage::open(&dir.path));
        let mut picker = ColourPickerState::load_from(&store);
        assert!(!picker.switch_clicks(&store));
        let gen0 = picker.switch_clicks_generation();
        picker.set_switch_clicks(&mut store, true);
        assert_eq!(picker.switch_clicks_generation(), gen0 + 1);
        assert!(store.boolean(ids::COLOUR_PICKER_SWITCH_CLICKS));
        assert!(store.storage_mut().flush());
    }
    let mut again = Settings::new(FileStorage::open(&dir.path));
    let mut picker = ColourPickerState::load_from(&again);
    assert!(picker.switch_clicks(&again));
    let gen0 = picker.switch_clicks_generation();
    let changed = std::rc::Rc::new(std::cell::Cell::new(false));
    let flag = changed.clone();
    again.set_observer(move |def| {
        if def.id == ids::COLOUR_PICKER_SWITCH_CLICKS {
            flag.set(true);
        }
    });
    again.reset_all();
    if changed.get() {
        picker.on_setting_changed(ids::COLOUR_PICKER_SWITCH_CLICKS);
    }
    assert!(!picker.switch_clicks(&again));
    assert!(picker.switch_clicks_generation() > gen0);
}

#[test]
fn simple_picker_recent_edits_the_option_text() {
    let mut store = Settings::new(MemoryStorage::default());
    store
        .set(
            ids::COLOUR_PICKER_RECENT_COLOURS,
            "&H000000FF& &H0000FF00& &H00FF0000&",
        )
        .unwrap();
    let mut picker = ColourPickerState::load_from(&store);
    picker.add_recent_from_simple_picker(&mut store, TagColour::rgb(0, 255, 0));
    assert_eq!(
        store.text(ids::COLOUR_PICKER_RECENT_COLOURS),
        "&H0000FF00& &H000000FF& &H00FF0000&"
    );
    assert_eq!(picker.recent()[0].g, 255);

    picker.add_recent_from_simple_picker(&mut store, TagColour::rgb(0, 0, 255));
    assert_eq!(
        store.text(ids::COLOUR_PICKER_RECENT_COLOURS),
        "&H00FF0000& &H0000FF00& &H000000FF&"
    );

    store.set(ids::COLOUR_PICKER_RECENT_COLOURS, "").unwrap();
    picker.add_recent_from_simple_picker(&mut store, TagColour::rgba_ass(1, 2, 3, 4));
    assert_eq!(store.text(ids::COLOUR_PICKER_RECENT_COLOURS), "&H04030201&");

    store
        .set(
            ids::COLOUR_PICKER_RECENT_COLOURS,
            "  &H000000FF&   &H04030201&  ",
        )
        .unwrap();
    picker.add_recent_from_simple_picker(&mut store, TagColour::rgba_ass(1, 2, 3, 4));
    assert_eq!(
        store.text(ids::COLOUR_PICKER_RECENT_COLOURS),
        "&H04030201& &H000000FF&"
    );

    let full: Vec<String> = (0u8..32).map(|i| format!("&H000000{i:02X}&")).collect();
    store
        .set(ids::COLOUR_PICKER_RECENT_COLOURS, full.join(" "))
        .unwrap();
    picker.add_recent_from_simple_picker(&mut store, TagColour::rgb(0, 0, 0));
    assert_eq!(
        store.text(ids::COLOUR_PICKER_RECENT_COLOURS),
        full.join(" ")
    );
    assert_eq!(picker.recent()[31].r, 0x1f);

    picker.add_recent_from_simple_picker(&mut store, TagColour::rgb(0x10, 0, 0));
    let mut moved = full.clone();
    let item = moved.remove(16);
    moved.insert(0, item);
    assert_eq!(
        store.text(ids::COLOUR_PICKER_RECENT_COLOURS),
        moved.join(" ")
    );

    picker.add_recent_from_simple_picker(&mut store, TagColour::rgb(0, 0, 0x7f));
    let text = store.text(ids::COLOUR_PICKER_RECENT_COLOURS);
    assert_eq!(text.matches(' ').count(), 31);
    assert!(text.starts_with("&H007F0000& &H00000010& &H00000000&"));
    assert!(!text.contains("&H0000001F&"));
    assert!(!text.contains("  "));

    picker.opened(&store, "1");
    picker.add_recent_from_simple_picker(&mut store, TagColour::rgb(0, 0, 0x1e));
    assert_eq!(picker.recent()[0].b, 0x1e);
    assert_eq!(
        store.text(ids::COLOUR_PICKER_RECENT_COLOURS),
        picker.store_to_string()
    );
}

#[test]
fn move_to_pointer_follows_legacy() {
    let area = ScreenRect::new(10, 20, 1280, 720);
    let frame = ScreenSize::new(120, 90);

    assert_eq!(
        move_to_pointer_origin(area, frame, ScreenPoint::new(area.x + 200, area.y + 100)),
        ScreenPoint::new(area.x + 200 - frame.width / 2, area.y + 115)
    );
    assert_eq!(
        move_to_pointer_origin(area, frame, ScreenPoint::new(area.x + 3, area.y + 100)).x,
        area.x
    );
    assert_eq!(
        move_to_pointer_origin(
            area,
            frame,
            ScreenPoint::new(area.x + area.width - 2, area.y + 100)
        )
        .x,
        area.x + area.width - frame.width
    );
    let py = area.y + area.height - 20;
    assert_eq!(
        move_to_pointer_origin(area, frame, ScreenPoint::new(area.x + 200, py)).y,
        py + 15 - frame.height - 30
    );
    let tall = ScreenSize::new(120, area.height - 40);
    assert_eq!(
        move_to_pointer_origin(area, tall, ScreenPoint::new(area.x + 200, area.y + 30)).y,
        area.y + area.height - tall.height
    );
}

#[test]
fn a_button_held_when_the_eyedropper_starts_only_reports_its_release() {
    let start = PointerSample {
        position: ScreenPoint::new(10, 10),
        left: true,
        right: false,
    };
    let released = PointerSample {
        left: false,
        ..start
    };
    let picked = PointerSample {
        position: ScreenPoint::new(40, 10),
        left: true,
        right: false,
    };

    assert_eq!(start.changes_since(start), []);
    assert_eq!(
        released.changes_since(start),
        [(PointerEventKind::Release, PointerButton::Left)]
    );
    assert_eq!(
        picked.changes_since(released),
        [
            (PointerEventKind::Move, PointerButton::None),
            (PointerEventKind::Press, PointerButton::Left),
        ]
    );
}
