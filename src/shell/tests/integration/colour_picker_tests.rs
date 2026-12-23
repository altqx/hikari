use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    AppContext as _, Bounds, Focusable as _, Modifiers, TestAppContext, VisualTestContext, point,
    px, size,
};
use hikari_editor_core::ScreenSamplerRoute;
use hikari_settings::{Defaults, WindowId};
use hikari_shell::{
    ColourPickerOptions, ColourPopover, ColourPopoverEvent, I18nEntity, SettingsEntity, TagColour,
    install_shell_globals,
};

#[gpui::test]
fn enter_keeps_a_picked_swatch_and_a_half_typed_alpha(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        install_shell_globals(cx);
    });
    let events = Rc::new(RefCell::new(Vec::new()));
    let (picker, cx) = cx.add_window_view(|_, cx| {
        let i18n = cx.new(|_| I18nEntity::bundled());
        let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
        ColourPopover::new(i18n, settings, WindowId(0), ScreenSamplerRoute::Grab, cx)
    });
    cx.simulate_accessibility_activation();
    let log = Rc::clone(&events);
    cx.update(|_, cx| {
        cx.subscribe(&picker, move |_, event: &ColourPopoverEvent, _| {
            log.borrow_mut().push(event.clone());
        })
        .detach();
    });

    let red = TagColour::rgb(255, 0, 0);
    let faded = TagColour { a: 40, ..red };
    for (initial, keys, kept) in [
        (
            TagColour::rgb(1, 2, 3),
            "tab tab right right right right right enter",
            red,
        ),
        (red, "tab tab tab tab tab 4 0 enter", faded),
    ] {
        events.borrow_mut().clear();
        picker.update(cx, |picker, cx| {
            picker.open_with(initial, ColourPickerOptions::default(), cx);
        });
        cx.run_until_parked();
        cx.simulate_keystrokes(keys);

        assert_eq!(
            *events.borrow(),
            [
                ColourPopoverEvent::Preview(kept),
                ColourPopoverEvent::Accept(kept)
            ],
            "{keys}"
        );
        assert!(!cx.read(|cx| picker.read(cx).is_open()));
        assert_eq!(cx.read(|cx| picker.read(cx).recent_colours()[0]), kept);
    }
}

#[gpui::test]
fn a_host_too_small_for_the_picker_gets_it_in_a_window_of_its_own(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        install_shell_globals(cx);
    });
    let events = Rc::new(RefCell::new(Vec::new()));
    let (picker, host) = cx.add_window_view(|_, cx| {
        let i18n = cx.new(|_| I18nEntity::bundled());
        let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
        ColourPopover::new(i18n, settings, WindowId(0), ScreenSamplerRoute::Grab, cx)
    });
    host.simulate_resize(size(px(760.0), px(430.0)));
    let log = Rc::clone(&events);
    let swatch = host.update(|window, cx| {
        cx.subscribe(&picker, move |_, event: &ColourPopoverEvent, _| {
            log.borrow_mut().push(event.clone());
        })
        .detach();
        let swatch = picker.focus_handle(cx);
        window.focus(&swatch, cx);
        swatch
    });
    let host_window = host.update(|window, _| window.window_handle());

    let white = TagColour::rgb(255, 255, 255);
    let red = TagColour::rgb(255, 0, 0);
    let anchor = Bounds {
        origin: point(px(600.0), px(160.0)),
        size: size(px(30.0), px(24.0)),
    };
    let faded = TagColour { a: 40, ..white };
    let kept = |colour| {
        vec![
            ColourPopoverEvent::Preview(colour),
            ColourPopoverEvent::Accept(colour),
        ]
    };
    for (keys, wanted) in [
        ("tab tab right right right right right enter", kept(red)),
        ("tab tab tab tab tab 4 0", kept(faded)),
        ("escape", vec![ColourPopoverEvent::Cancel]),
    ] {
        events.borrow_mut().clear();
        picker.update(host, |picker, cx| {
            let options = ColourPickerOptions {
                anchor: Some(anchor),
                ..ColourPickerOptions::default()
            };
            picker.open_with(white, options, cx);
        });
        host.run_until_parked();
        let popup = (host.windows().into_iter())
            .find(|window| *window != host_window)
            .expect("the picker's own window");
        let mut popup = VisualTestContext::from_window(popup, host);
        popup.simulate_keystrokes(keys);
        if popup.read(|cx| picker.read(cx).is_open()) {
            host.simulate_click(point(px(20.0), px(20.0)), Modifiers::default());
        }
        host.run_until_parked();

        assert_eq!(*events.borrow(), wanted, "{keys}");
        assert_eq!(host.windows(), [host_window], "{keys}");
        assert!(host.update(|window, _| swatch.is_focused(window)), "{keys}");
    }
}
