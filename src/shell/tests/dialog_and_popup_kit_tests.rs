use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use gpui::{AppContext as _, Bounds, Point, Size, TestAppContext, px};
use hikari_settings::{Defaults, SettingValue, WindowId as SettingsWindowId, ids};
use hikari_shell::{
    CalendarDate, ChooseStylesEvent, ChooseStylesPopover, ClashAction, ClashReviewDialog,
    ClashReviewSpec, ClashRow, ContextMenuFieldKind, DatePicker, Desktop, DialogFocusedControl,
    DialogFrameEvent, DialogFrameHost, DialogModality, FrameVisibility, I18nEntity, InlineBarEvent,
    InlineBarHost, IntMargins, IntPoint, IntRect, IntSize, ListChooser, ListChooserRow,
    ListChooserSpec, MESSAGE_BOX_DETAILS_MAX_HEIGHT_PX, MIN_TOOLTIP_TIMEOUT_MS, MessageBoxSpec,
    MessageBoxView, MessageChoice, MessageChoiceRole, MessageHost, NoticeSeverity, PopoverEvent,
    PopoverHost, PopoverMode, SettingsEntity, ToastStackEvent, ToastStackHost, ToolTipTiming,
    WindowFrameController, WrappedTextLayout, centred_dialog_rect, field_opens_context_menu,
    find_dialog_geometry, replace_dialog_geometry, restored_dialog_rect,
};

fn bounds(x: f32, y: f32, w: f32, h: f32) -> Bounds<gpui::Pixels> {
    Bounds {
        origin: Point { x: px(x), y: px(y) },
        size: Size {
            width: px(w),
            height: px(h),
        },
    }
}

fn sz(w: f32, h: f32) -> Size<gpui::Pixels> {
    Size {
        width: px(w),
        height: px(h),
    }
}

// parity: DialogFrameTests::dialogFrameOffersADialogsButtons
#[gpui::test]
fn dialog_frame_offers_a_dialogs_buttons(cx: &mut TestAppContext) {
    let dialog_frame = cx.new(|_| WindowFrameController::new_dialog(Desktop::Kde));
    dialog_frame.read_with(cx, |f, _| assert!(f.is_dialog()));

    dialog_frame.update(cx, |f, cx| {
        f.set_resizable(false, cx);
        f.set_custom(true, cx);
    });
    dialog_frame.read_with(cx, |f, _| {
        let h = f.hints();
        assert!(h.frameless);
        assert!(h.close_button);
        assert!(!h.minimize_button);
        assert!(!h.maximize_button);
    });

    dialog_frame.update(cx, |f, cx| f.set_resizable(true, cx));
    dialog_frame.read_with(cx, |f, _| {
        let h = f.hints();
        assert!(h.maximize_button);
        assert!(!h.minimize_button);
    });

    dialog_frame.update(cx, |f, cx| f.set_custom(false, cx));
    dialog_frame.read_with(cx, |f, _| assert!(!f.hints().frameless));

    let system_dialog = cx.new(|_| WindowFrameController::new_dialog(Desktop::Kde));
    system_dialog.update(cx, |f, cx| f.set_resizable(true, cx));
    system_dialog.read_with(cx, |f, _| {
        let h = f.hints();
        assert!(!h.frameless);
        assert!(h.maximize_button);
        assert!(!h.minimize_button);
        assert!(h.close_button);
        assert!(!f.is_remaking());
    });
    system_dialog.update(cx, |f, cx| f.set_resizable(false, cx));
    system_dialog.read_with(cx, |f, _| assert!(!f.hints().maximize_button));

    let main_frame = cx.new(|_| WindowFrameController::new_main(Desktop::Kde));
    main_frame.update(cx, |f, cx| f.set_custom(true, cx));
    main_frame.read_with(cx, |f, _| {
        assert!(!f.is_dialog());
        assert!(f.hints().minimize_button);
        assert!(f.hints().maximize_button);
    });
}

// parity: DialogFrameTests::firstOpenIsCentredOnTheOpener
#[test]
fn first_open_is_centred_on_the_opener() {
    let screen = IntRect::new(0, 0, 1920, 1040);
    assert_eq!(
        centred_dialog_rect(
            IntRect::new(100, 100, 800, 600),
            IntSize::new(400, 300),
            screen,
            IntMargins::ZERO,
        ),
        IntRect::new(300, 270, 400, 300)
    );
    assert_eq!(
        centred_dialog_rect(
            IntRect::new(1500, 800, 400, 240),
            IntSize::new(500, 400),
            screen,
            IntMargins::ZERO,
        ),
        IntRect::new(1400, 620, 500, 400)
    );
    assert_eq!(
        centred_dialog_rect(
            IntRect::new(-300, -200, 400, 240),
            IntSize::new(500, 400),
            screen,
            IntMargins::ZERO,
        ),
        IntRect::new(20, 20, 500, 400)
    );
    assert_eq!(
        centred_dialog_rect(
            IntRect::new(0, 0, 1920, 1040),
            IntSize::new(3000, 2000),
            screen,
            IntMargins::ZERO,
        ),
        IntRect::new(20, 20, 1880, 1000)
    );
    let frame = IntMargins::new(8, 31, 8, 8);
    assert_eq!(
        centred_dialog_rect(
            IntRect::new(100, 100, 800, 600),
            IntSize::new(400, 300),
            screen,
            frame,
        ),
        IntRect::new(300, 281, 400, 300)
    );
    assert_eq!(
        centred_dialog_rect(
            IntRect::new(2000, 100, 800, 600),
            IntSize::new(400, 300),
            IntRect::new(1920, 0, 1920, 1040),
            IntMargins::ZERO,
        ),
        IntRect::new(2200, 270, 400, 300)
    );
}

// parity: DialogFrameTests::rememberedPlacesStayOnAScreen
#[test]
fn remembered_places_stay_on_a_screen() {
    let screens = [
        IntRect::new(0, 0, 1920, 1040),
        IntRect::new(1920, 0, 1280, 984),
    ];
    let one = &screens[..1];
    let natural = IntSize::new(400, 300);

    assert_eq!(
        restored_dialog_rect(
            IntRect::new(500, 300, 999, 999),
            natural,
            natural,
            false,
            &screens,
            IntMargins::ZERO,
        ),
        Some(IntRect::new(500, 300, 400, 300))
    );
    assert_eq!(
        restored_dialog_rect(
            IntRect::new(500, 300, 700, 500),
            natural,
            natural,
            true,
            &screens,
            IntMargins::ZERO,
        ),
        Some(IntRect::new(500, 300, 700, 500))
    );
    assert_eq!(
        restored_dialog_rect(
            IntRect::new(500, 300, 200, 100),
            natural,
            natural,
            true,
            &screens,
            IntMargins::ZERO,
        ),
        Some(IntRect::new(500, 300, 400, 300))
    );
    assert_eq!(
        restored_dialog_rect(
            IntRect::new(0, 0, 3000, 2000),
            natural,
            natural,
            true,
            one,
            IntMargins::ZERO,
        ),
        Some(IntRect::new(0, 0, 1920, 1040))
    );
    assert_eq!(
        restored_dialog_rect(
            IntRect::new(0, 0, 400, 300),
            IntSize::new(2000, 1100),
            IntSize::new(2000, 1100),
            false,
            one,
            IntMargins::ZERO,
        ),
        Some(IntRect::new(0, 0, 1880, 1000))
    );
    assert_eq!(
        restored_dialog_rect(
            IntRect::new(1700, 900, 400, 300),
            natural,
            natural,
            false,
            one,
            IntMargins::ZERO,
        ),
        Some(IntRect::new(1520, 740, 400, 300))
    );
    assert_eq!(
        restored_dialog_rect(
            IntRect::new(2500, 200, 400, 300),
            natural,
            natural,
            false,
            &screens,
            IntMargins::ZERO,
        ),
        Some(IntRect::new(2500, 200, 400, 300))
    );
    assert_eq!(
        restored_dialog_rect(
            IntRect::new(2500, 200, 400, 300),
            natural,
            natural,
            false,
            one,
            IntMargins::ZERO,
        ),
        None
    );
    assert_eq!(
        restored_dialog_rect(
            IntRect::new(500, -400, 400, 300),
            natural,
            natural,
            false,
            &screens,
            IntMargins::ZERO,
        ),
        None
    );
    assert_eq!(
        restored_dialog_rect(
            IntRect::new(-380, 100, 400, 300),
            natural,
            natural,
            false,
            &screens,
            IntMargins::ZERO,
        ),
        None
    );
    assert_eq!(
        restored_dialog_rect(
            IntRect::new(-300, 100, 400, 300),
            natural,
            natural,
            false,
            &screens,
            IntMargins::ZERO,
        ),
        Some(IntRect::new(0, 100, 400, 300))
    );
}

// parity: DialogFrameTests::rowsKeepOnePlacePerDialog
#[test]
fn rows_keep_one_place_per_dialog() {
    let mut rows = Vec::new();
    rows = replace_dialog_geometry(rows, "about", IntRect::new(1, 2, 300, 200));
    rows = replace_dialog_geometry(rows, "credits", IntRect::new(-5, 6, 400, 500));
    rows = replace_dialog_geometry(rows, "about", IntRect::new(10, 20, 300, 200));
    assert_eq!(
        rows,
        vec![
            "about\t10,20,300,200".to_owned(),
            "credits\t-5,6,400,500".to_owned(),
        ]
    );
    assert_eq!(
        find_dialog_geometry(&rows, "about"),
        Some(IntRect::new(10, 20, 300, 200))
    );
    assert_eq!(
        find_dialog_geometry(&rows, "credits"),
        Some(IntRect::new(-5, 6, 400, 500))
    );
    assert_eq!(find_dialog_geometry(&rows, "abou"), None);
    assert_eq!(
        find_dialog_geometry(&["about\tbroken".to_owned()], "about"),
        None
    );
    assert_eq!(
        find_dialog_geometry(&["about\t1,2,0,5".to_owned()], "about"),
        None
    );
}

// parity: DialogFrameTests::dialogOpensCentredThenWhereItWasLeft
#[gpui::test]
fn dialog_opens_centred_then_where_it_was_left(cx: &mut TestAppContext) {
    let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
    let i18n = cx.new(|_| I18nEntity::bundled());

    let dialog = cx.new(|cx| {
        let mut host = DialogFrameHost::new(
            "test",
            2,
            Desktop::Kde,
            Some(settings.clone()),
            Some(i18n.clone()),
            cx,
        );
        host.set_opener(1, IntRect::new(100, 100, 800, 600), None);
        host.set_natural_size(IntSize::new(360, 220));
        host
    });

    dialog.update(cx, |d, cx| d.open(cx));
    let first = dialog.read_with(cx, |d, _| {
        assert_eq!(d.opener_id(), Some(1));
        assert_eq!(d.modality(), DialogModality::NonModal);
        assert_eq!(d.geometry().size(), d.natural_size());
        assert_eq!(d.minimum_size(), d.geometry().size());
        assert_eq!(d.maximum_size(), d.geometry().size());
        d.geometry()
    });

    let moved = IntPoint::new(first.x + 37, first.y + 11);
    dialog.update(cx, |d, cx| {
        d.set_position(moved);
        assert!(d.close(cx));
    });
    let saved_rows = cx.read(|cx| {
        settings
            .read(cx)
            .list(ids::WORKSPACE_DIALOG_GEOMETRY, SettingsWindowId(0))
    });
    assert_eq!(
        find_dialog_geometry(&saved_rows, "test"),
        Some(IntRect::from_point_size(moved, first.size()))
    );

    dialog.update(cx, |d, cx| d.open(cx));
    dialog.read_with(cx, |d, _| assert_eq!(d.geometry().origin(), moved));
    dialog.update(cx, |d, cx| assert!(d.close(cx)));

    let fresh = cx.new(|cx| {
        let mut host = DialogFrameHost::new(
            "test",
            3,
            Desktop::Kde,
            Some(settings.clone()),
            Some(i18n.clone()),
            cx,
        );
        host.set_opener(1, IntRect::new(100, 100, 800, 600), None);
        host.set_natural_size(IntSize::new(360, 220));
        host
    });
    fresh.update(cx, |d, cx| d.open(cx));
    fresh.read_with(cx, |d, _| assert_eq!(d.geometry().origin(), moved));
    fresh.update(cx, |d, cx| assert!(d.close(cx)));

    settings.update(cx, |s, cx| {
        s.set(
            ids::WORKSPACE_DIALOG_GEOMETRY,
            SettingValue::List(vec!["test\t-30000,-30000,10,10".to_owned()]),
            cx,
        )
        .unwrap();
    });
    fresh.update(cx, |d, cx| d.open(cx));
    fresh.read_with(cx, |d, _| {
        assert!(IntRect::new(0, 0, 1920, 1040).contains_rect(d.geometry()));
        assert_ne!(d.geometry().size(), IntSize::new(10, 10));
    });
}

// parity: DialogFrameTests::resizableDialogKeepsItsSizeAndWaylandOnlyThat
#[gpui::test]
fn resizable_dialog_keeps_size_and_wayland_only_that(cx: &mut TestAppContext) {
    let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
    let dialog = cx.new(|cx| {
        let mut host =
            DialogFrameHost::new("test", 2, Desktop::Kde, Some(settings.clone()), None, cx);
        host.set_opener(1, IntRect::new(100, 100, 800, 600), None);
        host.set_natural_size(IntSize::new(320, 200));
        host.set_resizable(true, cx);
        host
    });

    dialog.update(cx, |d, cx| d.open(cx));
    let (natural, resized, at) = dialog.update(cx, |d, cx| {
        let natural = d.geometry().size();
        assert_eq!(d.minimum_size(), natural);
        assert!(d.maximum_size().width > 10_000);
        let resized = IntSize::new(natural.width + 120, natural.height + 80);
        d.resize(resized);
        let at = d.geometry().origin();
        assert!(d.close(cx));
        (natural, resized, at)
    });

    dialog.update(cx, |d, cx| d.open(cx));
    dialog.read_with(cx, |d, _| {
        assert_eq!(d.geometry().size(), resized);
        assert_eq!(d.geometry().origin(), at);
    });
    dialog.update(cx, |d, cx| {
        assert!(d.close(cx));
        d.set_wayland(true);
    });

    settings.update(cx, |s, cx| {
        s.set(
            ids::WORKSPACE_DIALOG_GEOMETRY,
            SettingValue::List(vec![format!(
                "test\t{},{},{},{}",
                at.x + 50,
                at.y + 50,
                natural.width + 10,
                natural.height + 10
            )]),
            cx,
        )
        .unwrap();
    });
    dialog.update(cx, |d, cx| d.open(cx));
    dialog.read_with(cx, |d, _| {
        assert_eq!(
            d.geometry().size(),
            IntSize::new(natural.width + 10, natural.height + 10)
        );
        assert_ne!(d.geometry().origin(), IntPoint::new(at.x + 50, at.y + 50));
    });
    dialog.update(cx, |d, cx| assert!(d.close(cx)));

    settings.update(cx, |s, cx| {
        s.set(
            ids::WORKSPACE_DIALOG_GEOMETRY,
            SettingValue::List(vec!["test\t0,0,30000,20000".to_owned()]),
            cx,
        )
        .unwrap();
    });
    dialog.update(cx, |d, cx| d.open(cx));
    dialog.read_with(cx, |d, _| {
        assert_eq!(d.geometry().size(), IntSize::new(1920, 1040));
    });
}

// parity: DialogFrameTests::wrappedTextHasItsHeightOnTheFirstOpen
#[gpui::test]
fn wrapped_text_has_its_height_on_first_open(cx: &mut TestAppContext) {
    let dialog = cx.new(|cx| {
        let mut host = DialogFrameHost::new("wrap", 2, Desktop::Kde, None, None, cx);
        host.set_wrapped_text(Some(WrappedTextLayout {
            preferred_width: 360,
            text_advance_px: 1_200,
            line_height_px: 20,
            chrome_padding_x: 40,
            chrome_padding_y: 80,
        }));
        host
    });

    dialog.update(cx, |d, cx| d.open(cx));
    dialog.read_with(cx, |d, _| {
        assert!(d.last_wrapped_lines() > 1);
        assert_eq!(d.geometry().height, d.natural_size().height);
        assert_eq!(d.last_wrapped_width(), 320);
    });
}

// parity: DialogFrameTests::wrappedTextHasItsHeightOnANarrowerScreen
#[gpui::test]
fn wrapped_text_has_its_height_on_narrower_screen(cx: &mut TestAppContext) {
    let screen = IntRect::new(0, 0, 800, 600);
    let dialog = cx.new(|cx| {
        let mut host = DialogFrameHost::new("wrap-narrow", 2, Desktop::Kde, None, None, cx);
        host.set_screens(vec![screen]);
        host.set_opener(1, IntRect::new(20, 20, 400, 300), None);
        host.set_wrapped_text(Some(WrappedTextLayout {
            preferred_width: 3_000,
            text_advance_px: 2_400,
            line_height_px: 20,
            chrome_padding_x: 40,
            chrome_padding_y: 80,
        }));
        host
    });

    dialog.update(cx, |d, cx| d.open(cx));
    dialog.read_with(cx, |d, _| {
        let area = screen.margins_removed(IntMargins::uniform(20));
        assert_eq!(d.frame_geometry().width, area.width);
        assert!(d.last_wrapped_lines() > 1);
        assert_eq!(d.geometry().height, d.natural_size().height);
    });
}

// parity: DialogFrameTests::aDialogClosedInTheBackgroundTakesNoKeyboard
#[gpui::test]
fn dialog_closed_in_background_takes_no_keyboard(cx: &mut TestAppContext) {
    let dialog = cx.new(|cx| {
        let mut host = DialogFrameHost::new("bg", 2, Desktop::Kde, None, None, cx);
        host.set_opener(
            1,
            IntRect::new(100, 100, 800, 600),
            Some("opening".to_owned()),
        );
        host
    });

    dialog.update(cx, |d, cx| {
        d.open(cx);
        assert_eq!(d.active_window_id(), Some(2));
        d.set_active_window(99);
        assert!(d.close(cx));
    });
    dialog.read_with(cx, |d, _| {
        assert!(!d.is_visible());
        assert_eq!(d.active_window_id(), Some(99));
        assert_eq!(d.opener_focus_target(), Some("opening"));
    });
}

// parity: DialogFrameTests::anAutomaticNoticeTakesNoKeyboard
#[gpui::test]
fn automatic_notice_takes_no_keyboard(cx: &mut TestAppContext) {
    let dialog = cx.new(|cx| {
        let mut host = DialogFrameHost::new("notice", 2, Desktop::Kde, None, None, cx);
        host.set_opener(1, IntRect::new(100, 100, 800, 600), None);
        host.set_active_window(99);
        host
    });

    dialog.update(cx, |d, cx| d.open_quietly(cx));
    dialog.read_with(cx, |d, _| {
        assert!(d.is_visible());
        assert!(d.show_without_activating());
        assert_eq!(d.active_window_id(), Some(99));
    });

    dialog.update(cx, |d, cx| {
        assert!(d.close(cx));
        d.open(cx);
    });
    dialog.read_with(cx, |d, _| {
        assert!(!d.show_without_activating());
        assert_eq!(d.active_window_id(), Some(2));
    });
}

// parity: DialogFrameTests::aMinimisedDialogComesBackWhenOpenedAgain
#[gpui::test]
fn minimised_dialog_comes_back_when_opened_again(cx: &mut TestAppContext) {
    let dialog = cx.new(|cx| DialogFrameHost::new("min", 2, Desktop::Kde, None, None, cx));
    dialog.update(cx, |d, cx| {
        d.open(cx);
        d.minimize(cx);
    });
    dialog.read_with(cx, |d, _| {
        assert_eq!(d.visibility(), FrameVisibility::Minimized);
    });

    dialog.update(cx, |d, cx| d.open(cx));
    dialog.read_with(cx, |d, _| {
        assert_eq!(d.visibility(), FrameVisibility::Windowed);
    });
}

// parity: DialogFrameTests::aShownDialogKeepsToTheScreenWhenItsFrameChanges
#[gpui::test]
fn shown_dialog_keeps_to_screen_when_frame_changes(cx: &mut TestAppContext) {
    let screen = IntRect::new(0, 0, 1280, 720);
    let dialog = cx.new(|cx| {
        let mut host = DialogFrameHost::new("refit", 2, Desktop::Kde, None, None, cx);
        host.set_screens(vec![screen]);
        host.set_opener(1, IntRect::new(0, 0, 1280, 720), None);
        host.set_natural_size(IntSize::new(400, 300));
        host
    });

    dialog.update(cx, |d, cx| {
        d.open(cx);
        d.set_position(IntPoint::new(1000, 500));
        d.set_frame_margins(IntMargins::new(8, 32, 8, 8));
        d.set_custom_frame(true, cx);
    });
    dialog.read_with(cx, |d, _| {
        assert!(screen.contains_rect(d.frame_geometry()));
    });
}

// parity: DialogFrameTests::aDialogBiggerThanTheScreenFitsIt
#[gpui::test]
fn dialog_bigger_than_screen_fits_it(cx: &mut TestAppContext) {
    let screen = IntRect::new(0, 0, 1280, 720);
    let dialog = cx.new(|cx| {
        let mut host = DialogFrameHost::new("huge", 2, Desktop::Kde, None, None, cx);
        host.set_screens(vec![screen]);
        host.set_natural_size(IntSize::new(400, 5_200));
        host
    });

    dialog.update(cx, |d, cx| d.open(cx));
    dialog.read_with(cx, |d, _| {
        assert!(d.natural_size().height > 5_000);
        let area = screen.margins_removed(IntMargins::uniform(20));
        assert_eq!(d.frame_geometry().height, area.height);
        assert!(area.contains_rect(d.frame_geometry()));
        assert_eq!(d.minimum_size().height, d.geometry().height);
        assert_eq!(d.maximum_size().height, d.geometry().height);
    });
}

// parity: DialogFrameTests::aMaximisedDialogKeepsItsNormalPlace
#[gpui::test]
fn maximised_dialog_keeps_its_normal_place(cx: &mut TestAppContext) {
    let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
    let dialog = cx.new(|cx| {
        let mut host =
            DialogFrameHost::new("max", 2, Desktop::Kde, Some(settings.clone()), None, cx);
        host.set_resizable(true, cx);
        host
    });

    dialog.update(cx, |d, cx| d.open(cx));
    let normal = dialog.read_with(cx, |d, _| d.geometry());
    dialog.update(cx, |d, cx| assert!(d.close(cx)));
    let rows = cx.read(|cx| {
        settings
            .read(cx)
            .list(ids::WORKSPACE_DIALOG_GEOMETRY, SettingsWindowId(0))
    });
    assert_eq!(find_dialog_geometry(&rows, "max"), Some(normal));

    dialog.update(cx, |d, cx| {
        d.open(cx);
        d.maximize(cx);
        assert_eq!(d.visibility(), FrameVisibility::Maximized);
        assert!(d.close(cx));
    });
    let rows_after = cx.read(|cx| {
        settings
            .read(cx)
            .list(ids::WORKSPACE_DIALOG_GEOMETRY, SettingsWindowId(0))
    });
    assert_eq!(find_dialog_geometry(&rows_after, "max"), Some(normal));

    dialog.update(cx, |d, cx| d.open(cx));
    dialog.read_with(cx, |d, _| {
        assert_eq!(d.visibility(), FrameVisibility::Windowed);
        assert_eq!(d.geometry(), normal);
    });
}

// parity: DialogFrameTests::escapeClosesAndTheKeyboardGoesBack
#[gpui::test]
fn escape_closes_and_keyboard_goes_back(cx: &mut TestAppContext) {
    let dialog = cx.new(|cx| {
        let mut host = DialogFrameHost::new("esc", 2, Desktop::Kde, None, None, cx);
        host.set_opener(
            1,
            IntRect::new(100, 100, 800, 600),
            Some("opening".to_owned()),
        );
        host
    });

    let accepted = Arc::new(Mutex::new(0usize));
    let rejected = Arc::new(Mutex::new(0usize));
    let acc = Arc::clone(&accepted);
    let rej = Arc::clone(&rejected);
    let _sub = cx.update(|cx| {
        cx.subscribe(&dialog, move |_, event: &DialogFrameEvent, _| match event {
            DialogFrameEvent::Accepted => *acc.lock().unwrap() += 1,
            DialogFrameEvent::Rejected => *rej.lock().unwrap() += 1,
            _ => {}
        })
    });

    dialog.update(cx, |d, cx| d.open(cx));
    dialog.read_with(cx, |d, _| {
        assert_eq!(d.focused_control(), &DialogFocusedControl::DefaultButton);
        assert!(d.visual_focus_on_default());
    });

    dialog.update(cx, |d, cx| assert!(d.press_escape(cx)));
    dialog.read_with(cx, |d, _| {
        assert!(!d.is_visible());
        assert_eq!(d.active_window_id(), Some(1));
        assert_eq!(d.opener_focus_target(), Some("opening"));
    });
    assert_eq!(*rejected.lock().unwrap(), 1);
    assert_eq!(*accepted.lock().unwrap(), 0);

    dialog.update(cx, |d, cx| {
        d.open(cx);
        assert!(d.reject(cx));
    });
    assert_eq!(*rejected.lock().unwrap(), 2);
}

// parity: DialogFrameTests::enterPressesTheFocusedOrTheDefaultButton
#[gpui::test]
fn enter_presses_focused_or_default_button(cx: &mut TestAppContext) {
    let dialog = cx.new(|cx| DialogFrameHost::new("enter", 2, Desktop::Kde, None, None, cx));
    let accepted = Arc::new(Mutex::new(0usize));
    let rejected = Arc::new(Mutex::new(0usize));
    let acc = Arc::clone(&accepted);
    let rej = Arc::clone(&rejected);
    let _sub = cx.update(|cx| {
        cx.subscribe(&dialog, move |_, event: &DialogFrameEvent, _| match event {
            DialogFrameEvent::Accepted => *acc.lock().unwrap() += 1,
            DialogFrameEvent::Rejected => *rej.lock().unwrap() += 1,
            _ => {}
        })
    });

    dialog.update(cx, |d, cx| {
        d.open(cx);
        d.set_focused_control(DialogFocusedControl::SingleLineField);
        assert!(d.press_enter(cx));
    });
    assert_eq!(*accepted.lock().unwrap(), 1);

    dialog.update(cx, |d, cx| {
        d.open(cx);
        d.set_focused_control(DialogFocusedControl::MultiLineField);
        assert!(!d.press_enter(cx));
        assert!(d.is_visible());
        assert_eq!(d.multiline_line_count(), 2);
        d.set_focused_control(DialogFocusedControl::CancelButton);
        assert!(d.press_enter(cx));
    });
    assert_eq!(*accepted.lock().unwrap(), 1);
    assert_eq!(*rejected.lock().unwrap(), 1);
}

// parity: DialogFrameTests::aShownDialogIsRaisedNotOpenedAgain
#[gpui::test]
fn shown_dialog_is_raised_not_opened_again(cx: &mut TestAppContext) {
    let dialog = cx.new(|cx| DialogFrameHost::new("raise", 2, Desktop::Kde, None, None, cx));
    let raised = Arc::new(Mutex::new(0usize));
    let r = Arc::clone(&raised);
    let _sub = cx.update(|cx| {
        cx.subscribe(&dialog, move |_, event: &DialogFrameEvent, _| {
            if matches!(event, DialogFrameEvent::Raised) {
                *r.lock().unwrap() += 1;
            }
        })
    });

    dialog.update(cx, |d, cx| d.open(cx));
    let moved = dialog.update(cx, |d, cx| {
        let p = IntPoint::new(d.geometry().x + 15, d.geometry().y + 15);
        d.set_position(p);
        d.open(cx);
        p
    });
    dialog.read_with(cx, |d, _| {
        assert!(d.is_visible());
        assert_eq!(d.geometry().origin(), moved);
    });
    assert_eq!(*raised.lock().unwrap(), 1);

    dialog.update(cx, |d, cx| {
        assert!(d.close(cx));
        d.set_modal(true);
        assert_eq!(d.modality(), DialogModality::WindowModal);
    });
}

// parity: DialogFrameTests::dialogClosesWithItsOpener
#[gpui::test]
fn dialog_closes_with_its_opener(cx: &mut TestAppContext) {
    let dialog = cx.new(|cx| {
        let mut host = DialogFrameHost::new("child", 2, Desktop::Kde, None, None, cx);
        host.set_opener(1, IntRect::new(100, 100, 800, 600), None);
        host
    });
    dialog.update(cx, |d, cx| {
        d.open(cx);
        assert!(d.is_visible());
        d.on_opener_closed(cx);
        assert!(!d.is_visible());
    });
}

// parity: PopupKitTests::messageBoxNamesItsButtonsAndNeverDefaultsToDestruction
#[gpui::test]
fn message_box_names_buttons_and_never_defaults_to_destruction(cx: &mut TestAppContext) {
    let i18n = cx.new(|_| I18nEntity::bundled());
    let view = cx.new(|cx| MessageBoxView::new(i18n.clone(), cx));
    let notes = Arc::new(Mutex::new(Vec::new()));

    let n = Arc::clone(&notes);
    view.update(cx, |v, cx| {
        v.ask(
            MessageBoxSpec {
                title: "Delete styles".to_owned(),
                text: "Delete 3 styles?".to_owned(),
                detail: Some("Lines keep their names.".to_owned()),
                severity: NoticeSeverity::Warning,
                dont_ask: true,
                details: Some("trace line".to_owned()),
                choices: vec![
                    MessageChoice::new("delete", "Delete", MessageChoiceRole::Destructive, true),
                    MessageChoice::new("keep", "Keep them", MessageChoiceRole::Reject, false),
                ],
            },
            Some(Box::new(move |out| {
                n.lock()
                    .unwrap()
                    .push(format!("{}:{}", out.choice_id, out.dont_ask_again));
            })),
            cx,
        );
    });

    view.read_with(cx, |v, cx| {
        assert_eq!(v.title(), Some("Delete styles"));
        assert_eq!(v.icon_role(), Some("notice-warning"));
        let choices = v.effective_choices(cx);
        assert!(choices[0].is_danger_button());
        assert_eq!(v.default_choice_id(cx).as_deref(), Some("keep"));
        assert!(!v.details_expanded());
    });
    view.update(cx, |v, cx| {
        v.toggle_details(cx);
        assert!(v.details_expanded());
        v.toggle_dont_ask(cx);
        assert!(v.press_enter(cx));
    });
    assert_eq!(notes.lock().unwrap().as_slice(), &["keep:true"]);

    let n = Arc::clone(&notes);
    view.update(cx, |v, cx| {
        v.ask(
            MessageBoxSpec {
                title: "Export".to_owned(),
                text: "Export failed".to_owned(),
                severity: NoticeSeverity::Error,
                choices: vec![
                    MessageChoice::new("retry", "Try again", MessageChoiceRole::Accept, true),
                    MessageChoice::new("stop", "Stop", MessageChoiceRole::Reject, false),
                ],
                ..Default::default()
            },
            Some(Box::new(move |out| {
                n.lock()
                    .unwrap()
                    .push(format!("{}:{}", out.choice_id, out.dont_ask_again));
            })),
            cx,
        );
    });
    view.read_with(cx, |v, _| {
        assert_eq!(v.icon_role(), Some("notice-error"));
        assert!(!v.dont_ask_visible());
    });
    view.update(cx, |v, cx| assert!(v.press_escape(cx)));
    assert_eq!(
        notes.lock().unwrap().last().map(String::as_str),
        Some("stop:false")
    );

    let n = Arc::clone(&notes);
    view.update(cx, |v, cx| {
        v.ask(
            MessageBoxSpec {
                title: "Saved".to_owned(),
                text: "Saved".to_owned(),
                ..Default::default()
            },
            Some(Box::new(move |out| {
                n.lock().unwrap().push(format!("ok:{}", out.choice_id));
            })),
            cx,
        );
    });
    view.update(cx, |v, cx| assert!(v.press_enter(cx)));
    assert_eq!(
        notes.lock().unwrap().last().map(String::as_str),
        Some("ok:ok")
    );

    let trace = (0..300)
        .map(|i| format!("frame {i}"))
        .collect::<Vec<_>>()
        .join("\n");
    view.update(cx, |v, cx| {
        v.ask(
            MessageBoxSpec {
                title: "Crash".to_owned(),
                text: "It stopped".to_owned(),
                severity: NoticeSeverity::Error,
                details: Some(trace),
                ..Default::default()
            },
            None,
            cx,
        );
        v.toggle_details(cx);
        assert!(v.details_scroll_height_px(18.0) <= MESSAGE_BOX_DETAILS_MAX_HEIGHT_PX);
        assert!(v.press_escape(cx));
    });
}

// parity: PopupKitTests::messageHostAsksOneAtATime
#[gpui::test]
fn message_host_asks_one_at_a_time(cx: &mut TestAppContext) {
    let i18n = cx.new(|_| I18nEntity::bundled());
    let host = cx.new(|cx| MessageHost::new(i18n.clone(), cx));
    let notes = Arc::new(Mutex::new(Vec::new()));

    let n_a = Arc::clone(&notes);
    let n_c = Arc::clone(&notes);
    let n_b = Arc::clone(&notes);
    host.update(cx, |h, cx| {
        h.ask(
            MessageBoxSpec {
                title: "A".to_owned(),
                text: "first".to_owned(),
                ..Default::default()
            },
            Some(Box::new(move |_, host, cx| {
                n_a.lock().unwrap().push("A".to_owned());
                let n_c = Arc::clone(&n_c);
                host.ask(
                    MessageBoxSpec {
                        title: "C".to_owned(),
                        text: "third".to_owned(),
                        ..Default::default()
                    },
                    Some(Box::new(move |_, _, _| {
                        n_c.lock().unwrap().push("C".to_owned());
                    })),
                    cx,
                );
            })),
            cx,
        );
        h.ask(
            MessageBoxSpec {
                title: "B".to_owned(),
                text: "second".to_owned(),
                ..Default::default()
            },
            Some(Box::new(move |_, _, _| {
                n_b.lock().unwrap().push("B".to_owned());
            })),
            cx,
        );
    });

    let box_view = host.read_with(cx, |h, _| h.box_view().clone());
    for (idx, expected_title) in ["A", "B", "C"].into_iter().enumerate() {
        box_view.read_with(cx, |v, _| {
            assert!(v.is_visible());
            assert_eq!(v.title(), Some(expected_title));
        });
        box_view.update(cx, |v, cx| assert!(v.press_enter(cx)));
        assert_eq!(notes.lock().unwrap().len(), idx + 1);
    }
    assert_eq!(notes.lock().unwrap().as_slice(), &["A", "B", "C"]);
}

// parity: PopupKitTests::popoverKeepsOnEnterAndOutsideAndRevertsOnEsc
#[gpui::test]
fn popover_keeps_on_enter_and_outside_and_reverts_on_esc(cx: &mut TestAppContext) {
    let popover = cx.new(PopoverHost::new);
    let events = Arc::new(Mutex::new(Vec::new()));
    let ev = Arc::clone(&events);
    let _sub = cx.update(|cx| {
        cx.subscribe(&popover, move |_, e: &PopoverEvent, _| match e {
            PopoverEvent::Kept => ev.lock().unwrap().push("kept"),
            PopoverEvent::Reverted => ev.lock().unwrap().push("reverted"),
            PopoverEvent::Opened => {}
        })
    });

    let anchor = bounds(100.0, 50.0, 80.0, 28.0);
    let viewport = sz(800.0, 600.0);
    let content = sz(200.0, 120.0);

    popover.update(cx, |p, cx| {
        p.open_at(Some("anchor"), Some(anchor), viewport, content, cx);
        assert!(f32::from(p.origin().y) >= f32::from(anchor.origin.y + anchor.size.height));
        assert!(p.keep(cx));
        assert_eq!(p.focused_anchor_id(), Some("anchor"));
    });
    assert_eq!(events.lock().unwrap().as_slice(), &["kept"]);

    popover.update(cx, |p, cx| {
        p.open_at(Some("anchor"), Some(anchor), viewport, content, cx);
        assert!(p.revert(cx));
    });
    assert_eq!(events.lock().unwrap().last(), Some(&"reverted"));

    popover.update(cx, |p, cx| {
        p.open_at(Some("anchor"), Some(anchor), viewport, content, cx);
        assert!(p.click_outside(cx));
    });
    assert_eq!(events.lock().unwrap().len(), 3);
    assert_eq!(events.lock().unwrap().last(), Some(&"kept"));

    popover.update(cx, |p, cx| {
        p.open_at(Some("anchor"), Some(anchor), viewport, content, cx);
        p.open_at(
            Some("elsewhere"),
            Some(bounds(300.0, 50.0, 80.0, 28.0)),
            viewport,
            content,
            cx,
        );
    });
    assert_eq!(events.lock().unwrap().len(), 4);
    assert_eq!(events.lock().unwrap().last(), Some(&"kept"));

    popover.update(cx, |p, cx| {
        p.revert(cx);
        p.open_at(None, None, viewport, content, cx);
        let center_x = f32::from(p.origin().x) + f32::from(p.size().width) / 2.0;
        assert!((center_x - 400.0).abs() <= 1.0);
        p.keep(cx);
    });
}

// parity: PopupKitTests::popoverClosesWithItsOpenListOnAClickOutsideBoth
#[gpui::test]
fn popover_closes_with_open_list_on_click_outside_both(cx: &mut TestAppContext) {
    let popover = cx.new(PopoverHost::new);
    let kept = Arc::new(Mutex::new(0usize));
    let k = Arc::clone(&kept);
    let _sub = cx.update(|cx| {
        cx.subscribe(&popover, move |_, e: &PopoverEvent, _| {
            if matches!(e, PopoverEvent::Kept) {
                *k.lock().unwrap() += 1;
            }
        })
    });

    popover.update(cx, |p, cx| {
        p.open_at(
            Some("anchor"),
            Some(bounds(100.0, 50.0, 80.0, 28.0)),
            sz(800.0, 600.0),
            sz(200.0, 120.0),
            cx,
        );
        p.open_child_list(cx);
        assert!(p.is_child_list_open());
        assert!(p.click_outside(cx));
        assert!(!p.is_child_list_open());
        assert!(!p.is_open());
    });
    assert_eq!(*kept.lock().unwrap(), 1);
}

// parity: PopupKitTests::clickingTheAnchorAgainClosesThePopover
#[gpui::test]
fn clicking_anchor_again_closes_popover(cx: &mut TestAppContext) {
    let popover = cx.new(PopoverHost::new);
    let anchor = bounds(100.0, 50.0, 80.0, 28.0);
    popover.update(cx, |p, cx| {
        p.toggle_anchor("toggle", anchor, sz(800.0, 600.0), sz(200.0, 120.0), cx);
        assert!(p.is_open());
        p.toggle_anchor("toggle", anchor, sz(800.0, 600.0), sz(200.0, 120.0), cx);
        assert!(!p.is_open());
    });
}

// parity: PopupKitTests::clickingTheAnchorOfAWindowedPopoverClosesIt
#[gpui::test]
fn clicking_anchor_of_windowed_popover_closes_it(cx: &mut TestAppContext) {
    let popover = cx.new(PopoverHost::new);
    let kept = Arc::new(Mutex::new(0usize));
    let k = Arc::clone(&kept);
    let _sub = cx.update(|cx| {
        cx.subscribe(&popover, move |_, e: &PopoverEvent, _| {
            if matches!(e, PopoverEvent::Kept) {
                *k.lock().unwrap() += 1;
            }
        })
    });
    let anchor = bounds(10.0, 10.0, 60.0, 24.0);
    popover.update(cx, |p, cx| {
        p.toggle_anchor("toggle", anchor, sz(150.0, 90.0), sz(200.0, 120.0), cx);
        assert!(p.is_open());
        assert_eq!(p.mode(), PopoverMode::Windowed);
        p.toggle_anchor("toggle", anchor, sz(150.0, 90.0), sz(200.0, 120.0), cx);
        assert!(!p.is_open());
    });
    assert_eq!(*kept.lock().unwrap(), 1);
}

// parity: PopupKitTests::spinBoxesOpenNoContextMenu
#[test]
fn spin_boxes_open_no_context_menu() {
    assert!(field_opens_context_menu(
        ContextMenuFieldKind::PlainTextField
    ));
    assert!(!field_opens_context_menu(ContextMenuFieldKind::SpinBox));
}

// parity: PopupKitTests::toolTipsTakeThePlatformTiming
#[test]
fn tool_tips_take_platform_timing() {
    let timing = ToolTipTiming::from_platform_delay(700);
    assert_eq!(timing.delay_ms, 700);
    assert!(timing.timeout_ms >= MIN_TOOLTIP_TIMEOUT_MS);
}

// parity: PopupKitTests::popoverOpensAboveWhenThereIsNoRoomBelow
#[gpui::test]
fn popover_opens_above_when_no_room_below(cx: &mut TestAppContext) {
    let popover = cx.new(PopoverHost::new);
    let bottom_anchor = bounds(20.0, 568.0, 120.0, 28.0);
    popover.update(cx, |p, cx| {
        p.open_at(
            Some("date"),
            Some(bottom_anchor),
            sz(800.0, 600.0),
            sz(220.0, 240.0),
            cx,
        );
        assert_eq!(p.mode(), PopoverMode::InWindow);
        assert!(f32::from(p.origin().y) < f32::from(bottom_anchor.origin.y));
        p.revert(cx);

        p.open_at(
            Some("date"),
            Some(bounds(0.0, 0.0, 120.0, 28.0)),
            sz(200.0, 160.0),
            sz(220.0, 240.0),
            cx,
        );
        assert_eq!(p.mode(), PopoverMode::Windowed);
        p.revert(cx);
    });
}

// parity: PopupKitTests::toastsStackThreeAndFoldTheRest
#[gpui::test]
fn toasts_stack_three_and_fold_the_rest(cx: &mut TestAppContext) {
    let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
    let i18n = cx.new(|_| I18nEntity::bundled());
    let stack = cx.new(|cx| ToastStackHost::new(settings.clone(), i18n.clone(), cx));
    let log_requests = Arc::new(Mutex::new(Vec::new()));
    let req = Arc::clone(&log_requests);
    let _sub = cx.update(|cx| {
        cx.subscribe(&stack, move |_, e: &ToastStackEvent, _| {
            let ToastStackEvent::OpenLogRequested { entry_index } = *e;
            req.lock().unwrap().push(entry_index);
        })
    });

    stack.update(cx, |t, cx| {
        t.set_fade_after_ms(60_000);
        let first = t.post(NoticeSeverity::Info, "One", "text of One", 0, cx);
        t.post(NoticeSeverity::Warning, "Two", "text of Two", 1, cx);
        t.post(NoticeSeverity::Info, "Three", "text of Three", 2, cx);
        assert_eq!(t.entries().len(), 3);

        t.post(NoticeSeverity::Warning, "Four", "text of Four", 3, cx);
        let titles: Vec<&str> = t.entries().iter().map(|e| e.title.as_str()).collect();
        assert_eq!(titles, ["Four", "Three", "Two"]);
        assert!(t.entries().iter().all(|e| e.id != first));

        t.post(NoticeSeverity::Error, "Five", "text of Five", 4, cx);
        let titles: Vec<&str> = t.entries().iter().map(|e| e.title.as_str()).collect();
        assert_eq!(titles, ["Five", "Four", "Two"]);

        t.post(NoticeSeverity::Warning, "Six", "text of Six", 5, cx);
        let titles: Vec<&str> = t.entries().iter().map(|e| e.title.as_str()).collect();
        assert_eq!(titles, ["Six", "Five", "Four"]);
        assert_eq!(t.folded(), 1);
        assert!(t.more_banner_visible());
        assert_eq!(t.more_banner_label(cx), "1 more notice");

        t.open_log_from_more(cx);
        assert_eq!(t.folded(), 0);
        assert!(t.log_history_text().contains("One: text of One"));
        assert_eq!(t.warning_count(), 3);
        assert_eq!(t.error_count(), 1);

        let six_id = t.entries()[0].id;
        assert!(t.dismiss(six_id, cx));
        assert_eq!(t.entries().len(), 2);

        t.clear(cx);
        for title in ["W1", "W2", "W3", "W4"] {
            t.post(NoticeSeverity::Warning, title, "body", 10, cx);
        }
        t.open_log_for_details(cx);
    });

    assert_eq!(log_requests.lock().unwrap().as_slice(), &[0, 10]);
}

// parity: PopupKitTests::informationToastsFadeAndWarningsStay
#[gpui::test]
fn information_toasts_fade_and_warnings_stay(cx: &mut TestAppContext) {
    let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
    let i18n = cx.new(|_| I18nEntity::bundled());
    let stack = cx.new(|cx| ToastStackHost::new(settings.clone(), i18n.clone(), cx));

    stack.update(cx, |t, cx| {
        t.set_fade_after_ms(50);
        t.post(NoticeSeverity::Info, "Saved", "", 0, cx);
        t.post(NoticeSeverity::Warning, "Read-only", "", 0, cx);
        assert_eq!(t.tick(60, cx), 1);
        let titles: Vec<&str> = t.entries().iter().map(|e| e.title.as_str()).collect();
        assert_eq!(titles, ["Read-only"]);
        assert_eq!(t.tick(260, cx), 0);
        assert_eq!(t.entries().len(), 1);
    });

    settings.update(cx, |s, cx| {
        s.set(ids::NOTICES_TOASTS, SettingValue::Bool(false), cx)
            .unwrap();
    });
    stack.update(cx, |t, cx| {
        assert!(t.entries().is_empty());
        assert_eq!(
            t.post(NoticeSeverity::Warning, "Quiet", "only logged", 300, cx),
            0
        );
        assert!(t.log_history_text().contains("only logged"));
    });
}

// parity: PopupKitTests::inlineBarClosesWhenItCan
#[gpui::test]
fn inline_bar_closes_when_it_can(cx: &mut TestAppContext) {
    let bar =
        cx.new(|_| InlineBarHost::new(NoticeSeverity::Info, true, Some("barAction".to_owned())));
    let closed = Arc::new(Mutex::new(0usize));
    let c = Arc::clone(&closed);
    let _sub = cx.update(|cx| {
        cx.subscribe(&bar, move |_, e: &InlineBarEvent, _| {
            if matches!(e, InlineBarEvent::Closed) {
                *c.lock().unwrap() += 1;
            }
        })
    });

    bar.update(cx, |b, cx| {
        assert_eq!(b.icon_role(), "notice-info");
        assert_eq!(b.action_id(), Some("barAction"));
        b.set_severity(NoticeSeverity::Error, cx);
        assert_eq!(b.icon_role(), "notice-error");
        assert!(b.click_close(cx));
        assert!(b.is_closed());
        b.set_closable(false, cx);
        assert!(!b.close_button_visible());
        assert!(!b.click_close(cx));
    });
    assert_eq!(*closed.lock().unwrap(), 1);
}

// parity: PopupKitTests::clashReviewSetsAnActionPerRow
#[gpui::test]
fn clash_review_sets_an_action_per_row(cx: &mut TestAppContext) {
    let dialog = cx.new(|_| ClashReviewDialog::new());
    let notes = Arc::new(Mutex::new(Vec::new()));

    let n = Arc::clone(&notes);
    dialog.update(cx, |d, cx| {
        d.open(
            ClashReviewSpec {
                title: "Copy styles".to_owned(),
                text: "2 styles are already in the file".to_owned(),
                rows: vec![
                    ClashRow::new("Default", "Font", "Default (2)"),
                    ClashRow::new("Sign", "Colours", "Sign (2)"),
                ],
                added: 1,
                can_rename: true,
            },
            Some(Box::new(move |results| {
                let text = match results {
                    None => "cancel".to_owned(),
                    Some(rows) => rows
                        .into_iter()
                        .map(|r| format!("{}={}:{}", r.name, r.action.as_str(), r.new_name))
                        .collect::<Vec<_>>()
                        .join(";"),
                };
                n.lock().unwrap().push(text);
            })),
            cx,
        );
        assert_eq!(d.written_count(), 3);
        d.set_all_action(ClashAction::Skip, cx);
        assert_eq!(d.written_count(), 1);
        d.set_row_action(1, ClashAction::Rename, cx);
        assert_eq!(d.rows()[1].new_name, "Sign (2)");
        d.set_row_name(1, " ", cx);
        assert!(!d.is_complete());
        assert!(!d.finish(true, cx));
        d.set_row_name(1, "Sign alt", cx);
        assert!(d.is_complete());
        d.append_row_name(1, ",2", cx);
        assert_eq!(d.rows()[1].new_name, "Sign alt2");
        assert!(d.finish(true, cx));
    });
    assert_eq!(
        notes.lock().unwrap().as_slice(),
        &["Default=skip:Default (2);Sign=rename:Sign alt2"]
    );

    let n = Arc::clone(&notes);
    dialog.update(cx, |d, cx| {
        d.open(
            ClashReviewSpec {
                title: "Copy".to_owned(),
                rows: vec![ClashRow::new("A", "", "A (2)")],
                can_rename: true,
                ..Default::default()
            },
            Some(Box::new(move |results| {
                n.lock().unwrap().push(
                    if results.is_none() {
                        "cancel"
                    } else {
                        "written"
                    }
                    .to_owned(),
                );
            })),
            cx,
        );
        assert!(d.finish(false, cx));
    });
    assert_eq!(
        notes.lock().unwrap().last().map(String::as_str),
        Some("cancel")
    );

    dialog.update(cx, |d, cx| {
        d.open(
            ClashReviewSpec {
                title: "Copy".to_owned(),
                rows: vec![ClashRow::new("A", "", "A (2)")],
                can_rename: false,
                ..Default::default()
            },
            None,
            cx,
        );
        assert!(!d.can_rename());
        d.set_all_action(ClashAction::Rename, cx);
        assert_eq!(d.rows()[0].action, ClashAction::Replace);
        d.set_all_action(ClashAction::Skip, cx);
        assert_eq!(d.rows()[0].action, ClashAction::Skip);
        assert!(d.finish(false, cx));
    });
}

// parity: PopupKitTests::chooseStylesAppliesLiveAndRevertsOnEsc
#[gpui::test]
fn choose_styles_applies_live_and_reverts_on_esc(cx: &mut TestAppContext) {
    let i18n = cx.new(|_| I18nEntity::bundled());
    let chooser = cx.new(|_| ChooseStylesPopover::new(i18n.clone()));
    let notes = Arc::new(Mutex::new(Vec::new()));
    let n = Arc::clone(&notes);
    let _sub = cx.update(|cx| {
        cx.subscribe(&chooser, move |_, e: &ChooseStylesEvent, _| match e {
            ChooseStylesEvent::Changed(list) => {
                n.lock()
                    .unwrap()
                    .push(format!("changed:{}", list.join(",")));
            }
            ChooseStylesEvent::Acted(list) => {
                n.lock().unwrap().push(format!("acted:{}", list.join(",")));
            }
        })
    });

    let counts = BTreeMap::from([("Default".to_owned(), 12), ("Sign".to_owned(), 3)]);
    chooser.update(cx, |c, cx| {
        c.open_for(
            vec!["Default".to_owned(), "Sign".to_owned(), "Top".to_owned()],
            vec!["Sign".to_owned()],
            counts,
            None,
            cx,
        );
        assert_eq!(c.selection_summary(cx), "1 of 3 selected");
        assert!(c.search_focused());
        c.set_search("to", cx);
        assert_eq!(c.shown(), vec!["Top"]);
        c.select_all_shown(cx);
    });
    assert_eq!(notes.lock().unwrap().as_slice(), &["changed:Sign,Top"]);

    chooser.update(cx, |c, cx| {
        c.set_search("", cx);
        c.toggle_style("Default", cx);
        assert_eq!(c.selection_summary(cx), "3 of 3 selected");
        assert!(c.revert(cx));
        assert!(!c.is_open());
    });
    assert_eq!(
        notes.lock().unwrap().last().map(String::as_str),
        Some("changed:Sign")
    );

    notes.lock().unwrap().clear();
    chooser.update(cx, |c, cx| {
        c.open_for(
            vec!["Default".to_owned(), "Sign".to_owned()],
            vec![],
            BTreeMap::new(),
            Some("Load".to_owned()),
            cx,
        );
        assert!(!c.action_enabled());
        c.toggle_style("Sign", cx);
        assert!(c.action_enabled());
        assert!(c.act(cx));
    });
    assert_eq!(notes.lock().unwrap().as_slice(), &["acted:Sign"]);

    chooser.update(cx, |c, cx| {
        c.open_for(
            vec!["Default".to_owned(), "Sign".to_owned()],
            vec!["Default".to_owned()],
            BTreeMap::new(),
            Some("Load".to_owned()),
            cx,
        );
        assert!(c.press_enter(cx));
    });
    assert_eq!(
        notes.lock().unwrap().last().map(String::as_str),
        Some("acted:Default")
    );

    chooser.update(cx, |c, cx| {
        c.open_for(
            vec!["Default".to_owned(), "Sign".to_owned()],
            vec![],
            BTreeMap::new(),
            Some("Load".to_owned()),
            cx,
        );
        c.move_highlight_down(cx);
        c.toggle_highlighted(cx);
        assert!(c.press_enter(cx));
    });
    assert_eq!(
        notes.lock().unwrap().last().map(String::as_str),
        Some("acted:Default")
    );

    let many: Vec<String> = (0..50_000).map(|i| format!("S{i}")).collect();
    chooser.update(cx, |c, cx| {
        c.open_for(many.clone(), many, BTreeMap::new(), None, cx);
        let started = Instant::now();
        c.select_none_shown(cx);
        assert_eq!(c.checked_names().len(), 0);
        c.select_all_shown(cx);
        assert_eq!(c.checked_names().len(), 50_000);
        assert!(started.elapsed().as_millis() < 5_000);
        c.revert(cx);
    });
}

// parity: PopupKitTests::listChooserTakesARowOrNone
#[gpui::test]
fn list_chooser_takes_a_row_or_none(cx: &mut TestAppContext) {
    let i18n = cx.new(|_| I18nEntity::bundled());
    let chooser = cx.new(|cx| ListChooser::new(i18n.clone(), cx));
    let notes = Arc::new(Mutex::new(Vec::new()));

    let record = |notes: &Arc<Mutex<Vec<String>>>| {
        let n = Arc::clone(notes);
        Some(Box::new(move |row: Option<usize>| {
            let v = row.map(|i| i as isize).unwrap_or(-1);
            n.lock().unwrap().push(format!("row:{v}"));
        }) as hikari_shell::ListChooserCallback)
    };

    chooser.update(cx, |c, cx| {
        c.choose(
            ListChooserSpec {
                title: "Suggestions".to_owned(),
                rows: vec![
                    ListChooserRow::simple("their"),
                    ListChooserRow::simple("there"),
                    ListChooserRow::simple("they're"),
                ],
                anchored: true,
                ..Default::default()
            },
            record(&notes),
            cx,
        );
        assert!(c.in_popover());
        assert!(c.pick(1, cx));
        assert!(!c.is_open());
    });
    assert_eq!(notes.lock().unwrap().as_slice(), &["row:1"]);

    chooser.update(cx, |c, cx| {
        c.choose(
            ListChooserSpec {
                title: "Suggestions".to_owned(),
                rows: vec![
                    ListChooserRow::simple("a"),
                    ListChooserRow::simple("b"),
                    ListChooserRow::simple("c"),
                ],
                anchored: true,
                ..Default::default()
            },
            record(&notes),
            cx,
        );
        c.move_down(cx);
        c.move_down(cx);
        assert!(c.press_enter(cx));
    });
    assert_eq!(
        notes.lock().unwrap().last().map(String::as_str),
        Some("row:2")
    );

    chooser.update(cx, |c, cx| {
        c.choose(
            ListChooserSpec {
                title: "Suggestions".to_owned(),
                rows: vec![ListChooserRow::simple("a")],
                anchored: true,
                ..Default::default()
            },
            record(&notes),
            cx,
        );
        assert!(c.cancel(cx));
    });
    assert_eq!(
        notes.lock().unwrap().last().map(String::as_str),
        Some("row:-1")
    );

    notes.lock().unwrap().clear();
    chooser.update(cx, |c, cx| {
        c.choose(
            ListChooserSpec {
                title: "Choose the audio track".to_owned(),
                text: Some("The file has 2 audio tracks".to_owned()),
                rows: vec![
                    ListChooserRow::with_detail("Track 1", "Japanese"),
                    ListChooserRow::with_detail("Track 2", "English"),
                ],
                accept_text: Some("Open".to_owned()),
                anchored: false,
            },
            record(&notes),
            cx,
        );
        assert!(!c.in_popover());
        assert_eq!(c.accept_label(cx), "Open");
        assert_eq!(c.text(), Some("The file has 2 audio tracks"));
        assert!(c.list_height_px() >= c.content_height_px());
        assert!(!c.scrollbar_visible());
        c.move_down(cx);
        assert!(c.press_enter(cx));
    });
    assert_eq!(notes.lock().unwrap().as_slice(), &["row:1"]);

    chooser.update(cx, |c, cx| {
        c.choose(
            ListChooserSpec {
                title: "Choose".to_owned(),
                rows: (1..=10)
                    .map(|i| ListChooserRow::simple(i.to_string()))
                    .collect(),
                anchored: false,
                ..Default::default()
            },
            record(&notes),
            cx,
        );
        assert!(c.scrollbar_visible());
        assert!(c.list_height_px() < c.content_height_px());
        assert!(
            c.row_width_px() + ListChooser::SCROLLBAR_WIDTH_PX
                <= ListChooser::COMPACT_LIST_WIDTH_PX
        );
        assert!(c.cancel(cx));
    });
    assert_eq!(
        notes.lock().unwrap().last().map(String::as_str),
        Some("row:-1")
    );
}

// parity: PopupKitTests::datePickerTypesAndPicks
#[gpui::test]
fn date_picker_types_and_picks(cx: &mut TestAppContext) {
    let i18n = cx.new(|_| I18nEntity::bundled());
    let today = CalendarDate::new(2026, 10, 21).unwrap();
    let picker = cx.new(|_| DatePicker::new(i18n.clone(), today));

    picker.update(cx, |p, cx| {
        assert_eq!(p.field_text(), "2026-10-21");
        p.open_calendar(cx);
        assert!(p.is_popover_open());
        p.move_pending_days(1, cx);
        p.move_pending_days(7, cx);
        p.move_pending_months(1, cx);
        assert_eq!(p.pending(), CalendarDate::new(2026, 11, 29).unwrap());
        p.commit_calendar(cx);
        assert!(!p.is_popover_open());
        assert_eq!(p.date(), CalendarDate::new(2026, 11, 29).unwrap());

        p.open_calendar(cx);
        p.move_pending_days(-1, cx);
        p.cancel_calendar(cx);
        assert_eq!(p.date().day, 29);

        p.open_calendar(cx);
        assert_eq!(p.shortcut_week_ago_label(cx), "A week ago");
        p.pick_week_ago(cx);
        assert!(!p.is_popover_open());
        assert_eq!(p.date(), today.back_days(7));

        p.set_field_text("2025-03-04", cx);
        p.commit_field_text(cx);
        assert_eq!(p.date().ymd_int(), 20250304);

        p.set_field_text("not a date", cx);
        p.commit_field_text(cx);
        assert_eq!(p.field_text(), "2025-03-04");

        p.set_field_text("2024-06-10", cx);
        p.open_calendar(cx);
        assert_eq!(p.shown_year() * 100 + p.shown_month() as i32, 202406);
        p.cancel_calendar(cx);
        assert_eq!(p.date().ymd_int(), 20240610);

        assert_eq!(
            CalendarDate::new(2026, 3, 31)
                .unwrap()
                .back_months(1)
                .ymd_int(),
            20260228
        );
        assert_eq!(
            CalendarDate::new(2026, 5, 15)
                .unwrap()
                .back_months(1)
                .ymd_int(),
            20260415
        );

        p.open_calendar(cx);
        p.show_month(CalendarDate::new(2026, 1, 15).unwrap(), cx);
        assert_eq!(p.shown_year(), 2026);
        assert_eq!(p.shown_month(), 1);
        p.cancel_calendar(cx);
    });
}
