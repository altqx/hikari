use gpui::AppContext as _;
use hikari_i18n::I18n;
use hikari_panel_tabs::{AssociationOfferBarController, AssociationOfferView};
use hikari_theme::BuiltinTheme;
use hikari_workspace::AssociationOffer;

fn sample_offer() -> AssociationOffer {
    AssociationOffer {
        video: "/tmp/hikari_ui_video_workflow-BKODqJ/ep1.mkv".to_owned(),
        directory_video: "/tmp/hikari_ui_video_workflow-BKODqJ/ep1.mkv".to_owned(),
        ..AssociationOffer::default()
    }
}

fn make_controller() -> AssociationOfferBarController {
    let mut ctrl = AssociationOfferBarController::new(I18n::bundled());
    ctrl.set_offer(sample_offer());
    ctrl
}

// parity: AssociationOfferTests::everyButtonIsInsideTheVideoPanel
#[test]
fn every_button_is_inside_the_video_panel() {
    let ctrl = make_controller();
    for width in [560.0_f32, 300.0, 1200.0] {
        let layout = ctrl.layout(width, 520.0, 0.0);
        for (name, rect) in [
            ("associationText", layout.text_rect),
            ("associationApplyToAll", layout.apply_to_all_rect),
            ("loadAssociated", layout.load_associated_rect),
            ("loadFromDirectory", layout.load_from_directory_rect),
            ("dismissAssociation", layout.dismiss_rect),
        ] {
            assert!(
                rect.width > 0.0 && layout.panel_bounds.contains(&rect),
                "{name} at width={width}: {rect:?} outside {:?}",
                layout.panel_bounds
            );
        }
        assert!(layout.text_rect.width >= layout.minimum_text_width);
    }
}

// parity: AssociationOfferTests::theButtonsGoBelowTheTextOnlyWhenItWouldBeTooNarrow
#[test]
fn the_buttons_go_below_the_text_only_when_it_would_be_too_narrow() {
    let ctrl = make_controller();
    let wide = ctrl.layout(1200.0, 520.0, 0.0);
    assert!(!wide.stacked);
    assert!(wide.load_associated_rect.left() >= wide.text_rect.right());

    let narrow = ctrl.layout(300.0, 520.0, 0.0);
    assert!(narrow.stacked);
    assert!(narrow.load_associated_rect.top() >= narrow.text_rect.bottom());
}

// parity: AssociationOfferTests::clickingLoadAssociatedInANarrowPanelLoads
#[test]
fn clicking_load_associated_in_a_narrow_panel_loads() {
    let mut ctrl = make_controller();
    let narrow = ctrl.layout(560.0, 520.0, 0.0);
    assert!(narrow.panel_bounds.contains(&narrow.load_associated_rect));
    let load = ctrl.load_associated();
    assert!(!load.video.is_empty());
    assert_eq!(ctrl.load_associated_count(), 1);
}

#[test]
fn headless_association_offer_view_renders_cleanly() {
    let ctrl = make_controller();
    hikari_test_support::run_headless(|session| async move {
        let win = session
            .open_window(hikari_test_support::viewport(560, 520), move |_w, cx| {
                cx.new(|cx| {
                    AssociationOfferView::new(ctrl, BuiltinTheme::Dark, 560.0, 520.0, 36.0, cx)
                })
            })
            .await
            .expect("open association offer window");
        let frame = session.capture_frame(win).expect("capture offer frame");
        assert!(frame.width > 0 && frame.height > 0);
        Ok(())
    })
    .expect("headless association offer render");
}
