use hikari_editor_core::{
    Channels, ColourPickerState, PointerButton, PointerEventKind, PointerSample, ScreenPoint,
    TagColour, ass_colour_text, colour_to_html, hsl_to_hsv, hsl_to_rgb, hsv_to_hsl, hsv_to_rgb,
    html_to_colour, rgb_to_hsl, rgb_to_hsv,
};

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
fn recent_colours_keep_the_newest_32_without_repeats() {
    let mut picker = ColourPickerState::new();
    picker.load_from_string("  &H000000FF&   &H04030201&  ");
    let text = picker.record_recent(TagColour::rgba_ass(1, 2, 3, 4));
    assert!(text.starts_with("&H04030201& &H000000FF& &H00000000&"));
    assert_eq!(text.split(' ').count(), 32);

    let full: Vec<String> = (0u8..32).map(|i| format!("&H000000{i:02X}&")).collect();
    picker.load_from_string(&full.join(" "));
    assert_eq!(picker.store_to_string(), full.join(" "));

    let mut moved = full;
    let used_again = moved.remove(16);
    moved.insert(0, used_again);
    assert_eq!(
        picker.record_recent(TagColour::rgb(0x10, 0, 0)),
        moved.join(" ")
    );

    moved.pop();
    moved.insert(0, "&H007F0000&".to_owned());
    assert_eq!(
        picker.record_recent(TagColour::rgb(0, 0, 0x7f)),
        moved.join(" ")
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
