use std::cell::RefCell;
use std::rc::Rc;

use gpui::{AppContext as _, TestAppContext};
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
