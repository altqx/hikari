use std::sync::{Arc, Mutex};

use gpui::{AppContext as _, Bounds, Point, Size, TestAppContext, VisualTestContext, px};
use hikari_automation_ui::{
    AegisubButtonReturn, DialogFocusTarget, DialogKeyResult, DialogShownOptions, GRID_MAX_CELLS,
    MAX_KEPT_ANSWERS, ScriptColour, ScriptDialogController, ScriptDialogMemory,
    ScriptDialogPresenter, aegisub_dialog_answer, apply_button_id_map, dialog_geometry_id,
    dialog_memory_key, dialog_value_of, format_mnemonic_display, last_dialog_answer,
    open_script_dialog_window, parse_mnemonic_label,
};
use hikari_lua_protocol::{
    DialogControl, DialogRequest, DialogResult, DialogValue, initial_dialog_result,
};
use hikari_settings::{ClashAction, ClashChoice, FileStorage, Settings, Tier, ids};
use hikari_shell::{I18nEntity, install_shell_globals};

fn sample_request() -> DialogRequest {
    DialogRequest {
        controls: vec![
            DialogControl {
                kind: "label".into(),
                name: "lbl".into(),
                label: "Hello".into(),
                ..Default::default()
            },
            DialogControl {
                kind: "edit".into(),
                name: "text".into(),
                x: 1,
                width: 2,
                text: "t".into(),
                ..Default::default()
            },
            DialogControl {
                kind: "intedit".into(),
                name: "n".into(),
                y: 1,
                int_value: 12,
                int_min: 0,
                int_max: 50,
                ..Default::default()
            },
            DialogControl {
                kind: "floatedit".into(),
                name: "f".into(),
                x: 1,
                y: 1,
                number: 1.5,
                ..Default::default()
            },
            DialogControl {
                kind: "checkbox".into(),
                name: "flag".into(),
                y: 2,
                label: "Flag".into(),
                checked: true,
                ..Default::default()
            },
            DialogControl {
                kind: "dropdown".into(),
                name: "pick".into(),
                x: 1,
                y: 2,
                text: "b".into(),
                items: vec!["a".into(), "b".into()],
                ..Default::default()
            },
        ],
        buttons: vec!["Go".into(), "Stop".into()],
        button_ids: Vec::new(),
    }
}

fn present_capturing(
    controller: &mut ScriptDialogController,
    title: &str,
    request: DialogRequest,
    source: &str,
    shown: DialogShownOptions,
) -> Arc<Mutex<Option<DialogResult>>> {
    let result = Arc::new(Mutex::new(None));
    let slot = Arc::clone(&result);
    controller.present(
        title,
        request,
        Box::new(move |r| {
            *slot.lock().unwrap() = Some(r);
        }),
        source,
        shown,
    );
    result
}

fn type_str(controller: &mut ScriptDialogController, s: &str) {
    for ch in s.chars() {
        let txt = ch.to_string();
        controller.handle_key(&txt, Some(&txt), false, false, false, false);
    }
}

fn temp_dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "hikari-automation-ui-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

// parity: AutomationDialogTests::fixedControlsReturnTypedValues
#[test]
fn fixed_controls_return_typed_values() {
    let mut controller = ScriptDialogController::new();
    let result = present_capturing(
        &mut controller,
        "Fixture",
        sample_request(),
        "",
        DialogShownOptions::default(),
    );
    assert!(controller.is_open());
    assert_eq!(controller.title(), "Fixture");
    assert_eq!(controller.control(0).unwrap().text, "Hello");
    assert_eq!(controller.control(1).unwrap().text, "t");
    assert_eq!(controller.control(2).unwrap().int_value, 12);
    assert!(controller.control(4).unwrap().checked);
    assert_eq!(controller.control(5).unwrap().text, "b");

    controller
        .control_mut(1)
        .unwrap()
        .set_live_text("typed".into());
    controller
        .control_mut(2)
        .unwrap()
        .set_live_text("99".into());
    controller
        .control_mut(3)
        .unwrap()
        .set_live_text("2.5".into());
    controller.control_mut(4).unwrap().checked = false;
    controller.control_mut(5).unwrap().set_dropdown_index(0);
    controller.press_button(1);

    let r = result.lock().unwrap().clone().expect("result");
    assert_eq!(r.pressed, 1);
    assert_eq!(r.values.len(), 6);
    assert_eq!(r.values[0], DialogValue::None);
    assert_eq!(r.values[1], DialogValue::Text("typed".into()));
    assert_eq!(r.values[2], DialogValue::Integer(50));
    assert_eq!(r.values[3], DialogValue::Number(2.5));
    assert_eq!(r.values[4], DialogValue::Boolean(false));
    assert_eq!(r.values[5], DialogValue::Text("a".into()));
    assert!(!controller.is_open());
}

// parity: AutomationDialogTests::closingAnswersWithoutAButton
#[test]
fn closing_answers_without_a_button() {
    let mut controller = ScriptDialogController::new();
    let result = present_capturing(
        &mut controller,
        "Fixture",
        sample_request(),
        "",
        DialogShownOptions::default(),
    );
    assert!(controller.is_open());
    controller.close_without_button();
    let r = result.lock().unwrap().clone().expect("result");
    assert_eq!(r.pressed, -1);
    assert_eq!(r.values[1], DialogValue::Text("t".into()));
}

// parity: AutomationDialogTests::coloursAndNumbersFollowTheLegacyControls
#[test]
fn colours_and_numbers_follow_the_legacy_controls() {
    let request = DialogRequest {
        controls: vec![
            DialogControl {
                kind: "coloralpha".into(),
                name: "c".into(),
                text: "#800000FF".into(),
                ..Default::default()
            },
            DialogControl {
                kind: "color".into(),
                name: "d".into(),
                text: "#00FF00".into(),
                ..Default::default()
            },
            DialogControl {
                kind: "floatedit".into(),
                name: "f".into(),
                number: 1.0,
                number_min: 0.0,
                number_max: 10.0,
                ..Default::default()
            },
        ],
        buttons: vec!["OK".into()],
        button_ids: Vec::new(),
    };
    let mut controller = ScriptDialogController::new();
    let result = present_capturing(
        &mut controller,
        "Controls",
        request,
        "",
        DialogShownOptions::default(),
    );
    assert_eq!(
        controller.control(0).unwrap().colour,
        ScriptColour::rgba(0, 0, 255, 255 - 0x80)
    );
    controller
        .control_mut(0)
        .unwrap()
        .set_colour(ScriptColour::rgba(0, 0, 255, 128));
    controller
        .control_mut(1)
        .unwrap()
        .set_colour(ScriptColour::rgb(255, 0, 0));
    controller
        .control_mut(2)
        .unwrap()
        .set_live_text("2,5".into());
    controller.press_button(0);

    let r = result.lock().unwrap().clone().expect("result");
    assert_eq!(r.values[0], DialogValue::Text("#7F0000FF".into()));
    assert_eq!(r.values[1], DialogValue::Text("#FF0000".into()));
    assert_eq!(r.values[2], DialogValue::Number(2.5));
}

// parity: AutomationDialogTests::colourControlsOpenThePopover
#[gpui::test]
async fn colour_controls_open_the_popover(cx: &mut TestAppContext) {
    cx.update(install_shell_globals);
    let request = DialogRequest {
        controls: vec![
            DialogControl {
                kind: "coloralpha".into(),
                name: "c".into(),
                text: "#800000FF".into(),
                ..Default::default()
            },
            DialogControl {
                kind: "color".into(),
                name: "d".into(),
                x: 1,
                text: "#00FF00".into(),
                ..Default::default()
            },
        ],
        buttons: vec!["OK".into()],
        button_ids: Vec::new(),
    };

    let result = Arc::new(Mutex::new(None));
    let result_cb = Arc::clone(&result);
    let mut controller = ScriptDialogController::new();
    controller.present(
        "Colours",
        request,
        Box::new(move |r| *result_cb.lock().unwrap() = Some(r)),
        "",
        DialogShownOptions::default(),
    );

    let dialog_handle = cx
        .update(|cx| open_script_dialog_window(controller, None, cx))
        .await
        .expect("dialog window opens");
    let screen = Bounds {
        origin: Point::new(px(0.0), px(0.0)),
        size: Size::new(px(640.0), px(480.0)),
    };

    let pop0_task = cx
        .update(|cx| {
            dialog_handle.view.update(cx, |view, cx| {
                view.open_colour_picker_popup(0, Point::new(px(20.0), px(0.0)), screen, cx)
            })
        })
        .expect("colour popover 0 task");
    let pop0 = pop0_task.await.expect("colour popover 0 opens");
    assert_ne!(pop0.window.window_id(), dialog_handle.window.window_id());
    cx.update(|cx| {
        let p = pop0.view.read(cx);
        assert!(p.shows_alpha());
        assert_eq!(p.colour().b, 255);
        assert_eq!(p.colour().r, 0);
        assert_eq!(p.colour().ass_transparency(), 0x80);
    });
    let mut pop0_vcx = VisualTestContext::from_window(pop0.window.into(), cx);
    pop0_vcx.update(|window, cx| {
        pop0.view.update(cx, |p, cx| {
            p.set_rgb(255, 0, 0, cx);
        });
        assert_eq!(
            dialog_handle
                .view
                .read(cx)
                .controller()
                .control(0)
                .unwrap()
                .colour,
            ScriptColour::rgba(255, 0, 0, 255 - 0x80)
        );
        pop0.view.update(cx, |p, cx| {
            p.handle_key("escape", window, cx);
        });
    });
    cx.run_until_parked();
    cx.update(|cx| {
        assert!(dialog_handle.view.read(cx).controller().is_open());
        assert_eq!(
            dialog_handle
                .view
                .read(cx)
                .controller()
                .control(0)
                .unwrap()
                .colour,
            ScriptColour::rgba(0, 0, 255, 255 - 0x80)
        );
    });

    let pop1_task = cx
        .update(|cx| {
            dialog_handle.view.update(cx, |view, cx| {
                view.open_colour_picker_popup(1, Point::new(px(20.0), px(0.0)), screen, cx)
            })
        })
        .expect("colour popover 1 task");
    let pop1 = pop1_task.await.expect("colour popover 1 opens");
    let mut pop1_vcx = VisualTestContext::from_window(pop1.window.into(), cx);
    pop1_vcx.update(|window, cx| {
        assert!(!pop1.view.read(cx).shows_alpha());
        assert_eq!(pop1.view.read(cx).colour().g, 255);
        pop1.view.update(cx, |p, cx| {
            p.set_rgb(0, 0, 255, cx);
            p.handle_key("enter", window, cx);
        });
    });
    cx.run_until_parked();

    cx.update(|cx| {
        dialog_handle.view.update(cx, |view, _| {
            assert!(view.controller().is_open());
            assert_eq!(
                view.controller().control(1).unwrap().colour,
                ScriptColour::rgb(0, 0, 255)
            );
            view.controller_mut().press_button(0);
        });
    });

    let r = result.lock().unwrap().clone().expect("result");
    assert_eq!(r.values[0], DialogValue::Text("#800000FF".into()));
    assert_eq!(r.values[1], DialogValue::Text("#0000FF".into()));
}

// parity: AutomationDialogTests::enterButtonHasTheFocusOnShow
#[test]
fn enter_button_has_the_focus_on_show() {
    let mut controller = ScriptDialogController::new();
    let result = present_capturing(
        &mut controller,
        "Fixture",
        sample_request(),
        "",
        DialogShownOptions::default(),
    );
    assert_eq!(controller.focus(), Some(DialogFocusTarget::Button(0)));
    type_str(&mut controller, "xyz");
    assert_eq!(controller.control(1).unwrap().text, "t");
    assert_eq!(controller.control(2).unwrap().int_value, 12);
    assert_eq!(controller.control(3).unwrap().text, "1.5");
    assert_eq!(
        controller.handle_key("enter", None, false, false, false, false),
        DialogKeyResult::Finished(0)
    );
    let r = result.lock().unwrap().clone().expect("result");
    assert_eq!(r.pressed, 0);
    assert_eq!(r.values[1], DialogValue::Text("t".into()));
    assert!(!controller.is_open());

    let result2 = present_capturing(
        &mut controller,
        "Again",
        sample_request(),
        "",
        DialogShownOptions::default(),
    );
    assert_eq!(controller.focus(), Some(DialogFocusTarget::Button(0)));
    assert_eq!(
        controller.handle_key("escape", None, false, false, false, false),
        DialogKeyResult::Finished(-1)
    );
    assert_eq!(result2.lock().unwrap().as_ref().unwrap().pressed, -1);
}

// parity: AutomationDialogTests::enterButtonFollowsTheButtonIds
#[test]
fn enter_button_follows_the_button_ids() {
    let mut request = DialogRequest {
        controls: vec![DialogControl {
            kind: "label".into(),
            name: "l".into(),
            label: "x".into(),
            ..Default::default()
        }],
        buttons: vec![
            "Trust".into(),
            "Fetch once".into(),
            "Block".into(),
            "Skip".into(),
        ],
        button_ids: vec!["".into(), "ok".into(), "".into(), "cancel".into()],
    };
    let mut controller = ScriptDialogController::new();
    let result = present_capturing(
        &mut controller,
        "Feed",
        request.clone(),
        "",
        DialogShownOptions::default(),
    );
    assert_eq!(controller.enter_button(), 1);
    assert_eq!(controller.focus(), Some(DialogFocusTarget::Button(1)));
    let mut last_x = -1.0f32;
    for b in &controller.layout().buttons {
        assert!(b.x > last_x);
        last_x = b.x;
    }
    let last_btn = controller.layout().buttons.last().unwrap();
    assert!(last_btn.x + last_btn.width > controller.layout().window_width - 40.0);
    controller.handle_key("enter", None, false, false, false, false);
    assert_eq!(result.lock().unwrap().as_ref().unwrap().pressed, 1);

    request.button_ids = vec!["".into(), "yes".into(), "save".into(), "close".into()];
    let _ = present_capturing(
        &mut controller,
        "Affirmative",
        request.clone(),
        "",
        DialogShownOptions::default(),
    );
    assert_eq!(controller.enter_button(), 2);

    request.button_ids = vec!["".into(), "".into(), "".into(), "cancel".into()];
    let _ = present_capturing(
        &mut controller,
        "None",
        request.clone(),
        "",
        DialogShownOptions::default(),
    );
    assert_eq!(controller.enter_button(), 0);

    request.button_ids.clear();
    let _ = present_capturing(
        &mut controller,
        "No ids",
        request,
        "",
        DialogShownOptions::default(),
    );
    assert_eq!(controller.enter_button(), 0);
    controller.withdraw();
    assert!(!controller.is_open());
}

// parity: AutomationDialogTests::keysFollowOneRuleSet
#[test]
fn keys_follow_one_rule_set() {
    let request = DialogRequest {
        controls: vec![
            DialogControl {
                kind: "edit".into(),
                name: "e".into(),
                ..Default::default()
            },
            DialogControl {
                kind: "textbox".into(),
                name: "t".into(),
                y: 1,
                ..Default::default()
            },
            DialogControl {
                kind: "intedit".into(),
                name: "i".into(),
                y: 2,
                int_value: 1,
                int_min: 0,
                int_max: 9,
                ..Default::default()
            },
            DialogControl {
                kind: "checkbox".into(),
                name: "c".into(),
                y: 3,
                label: "Check".into(),
                ..Default::default()
            },
            DialogControl {
                kind: "dropdown".into(),
                name: "d".into(),
                y: 4,
                text: "b".into(),
                items: vec!["a".into(), "b".into()],
                ..Default::default()
            },
        ],
        buttons: vec!["Back".into(), "Go".into(), "Stop".into()],
        button_ids: vec!["".into(), "ok".into(), "cancel".into()],
    };
    let mut controller = ScriptDialogController::new();

    let result = present_capturing(
        &mut controller,
        "Keys",
        request.clone(),
        "",
        DialogShownOptions::default(),
    );
    controller.set_focus(DialogFocusTarget::Control(0));
    type_str(&mut controller, "a");
    controller.handle_key("enter", None, false, false, false, false);
    assert_eq!(result.lock().unwrap().as_ref().unwrap().pressed, 1);
    assert_eq!(
        result.lock().unwrap().as_ref().unwrap().values[0],
        DialogValue::Text("a".into())
    );

    let result = present_capturing(
        &mut controller,
        "Keys",
        request.clone(),
        "",
        DialogShownOptions::default(),
    );
    controller.set_focus(DialogFocusTarget::Control(1));
    type_str(&mut controller, "a");
    controller.handle_key("enter", None, false, false, false, false);
    type_str(&mut controller, "b");
    assert!(result.lock().unwrap().is_none());
    assert_eq!(controller.control(1).unwrap().text, "a\nb");
    controller.handle_key("enter", None, true, false, false, false);
    assert_eq!(result.lock().unwrap().as_ref().unwrap().pressed, 1);
    assert_eq!(
        result.lock().unwrap().as_ref().unwrap().values[1],
        DialogValue::Text("a\nb".into())
    );

    for i in 0..5 {
        let result = present_capturing(
            &mut controller,
            "Keys",
            request.clone(),
            "",
            DialogShownOptions::default(),
        );
        controller.set_focus(DialogFocusTarget::Control(i));
        controller.handle_key("escape", None, false, false, false, false);
        assert_eq!(result.lock().unwrap().as_ref().unwrap().pressed, -1);
    }

    let result = present_capturing(
        &mut controller,
        "Keys",
        request.clone(),
        "",
        DialogShownOptions::default(),
    );
    controller.set_focus(DialogFocusTarget::Control(3));
    controller.handle_key("space", None, false, false, false, false);
    assert!(controller.control(3).unwrap().checked);
    controller.handle_key("enter", None, false, false, false, true);
    assert_eq!(result.lock().unwrap().as_ref().unwrap().pressed, 1);
    assert_eq!(
        result.lock().unwrap().as_ref().unwrap().values[3],
        DialogValue::Boolean(true)
    );

    let result = present_capturing(
        &mut controller,
        "Keys",
        request.clone(),
        "",
        DialogShownOptions::default(),
    );
    controller.set_focus(DialogFocusTarget::Button(0));
    controller.handle_key("enter", None, false, false, false, false);
    assert_eq!(result.lock().unwrap().as_ref().unwrap().pressed, 0);

    let result = present_capturing(
        &mut controller,
        "Keys",
        request,
        "",
        DialogShownOptions::default(),
    );
    controller.set_focus(DialogFocusTarget::Button(2));
    controller.handle_key("space", None, false, false, false, false);
    assert_eq!(result.lock().unwrap().as_ref().unwrap().pressed, 2);
}

// parity: AutomationDialogTests::tabFollowsTheGrid
#[test]
fn tab_follows_the_grid() {
    let request = DialogRequest {
        controls: vec![
            DialogControl {
                kind: "edit".into(),
                name: "b".into(),
                x: 1,
                y: 1,
                ..Default::default()
            },
            DialogControl {
                kind: "checkbox".into(),
                name: "c".into(),
                y: 2,
                label: "c".into(),
                ..Default::default()
            },
            DialogControl {
                kind: "color".into(),
                name: "a2".into(),
                x: 1,
                text: "#000000".into(),
                ..Default::default()
            },
            DialogControl {
                kind: "textbox".into(),
                name: "b0".into(),
                y: 1,
                ..Default::default()
            },
            DialogControl {
                kind: "label".into(),
                name: "l".into(),
                label: "L".into(),
                ..Default::default()
            },
            DialogControl {
                kind: "intedit".into(),
                name: "a3".into(),
                x: 2,
                int_value: 0,
                ..Default::default()
            },
        ],
        buttons: vec!["One".into(), "Two".into()],
        button_ids: Vec::new(),
    };
    let mut controller = ScriptDialogController::new();
    let result = present_capturing(
        &mut controller,
        "Tab",
        request,
        "",
        DialogShownOptions::default(),
    );
    controller.set_focus(DialogFocusTarget::ColourSwatch(2));
    let mut order = Vec::new();
    for _ in 0..8 {
        order.push(controller.focus().unwrap().object_name());
        controller.handle_key("tab", None, false, false, false, false);
    }
    assert_eq!(
        order,
        vec![
            "colorPick",
            "colorText",
            "control_5",
            "control_3",
            "control_0",
            "control_1",
            "dialogButton0",
            "dialogButton1",
        ]
    );
    controller.handle_key("tab", None, false, false, true, false);
    assert_eq!(controller.focus(), Some(DialogFocusTarget::Button(1)));
    controller.set_focus(DialogFocusTarget::Control(3));
    controller.handle_key("tab", None, false, false, false, false);
    assert_eq!(controller.focus(), Some(DialogFocusTarget::Control(0)));
    controller.handle_key("tab", None, false, false, true, false);
    assert_eq!(controller.focus(), Some(DialogFocusTarget::Control(3)));
    assert_eq!(controller.control(3).unwrap().text, "");
    controller.close_without_button();
    assert!(result.lock().unwrap().is_some());
}

// parity: AutomationDialogTests::numbersClampOnCommit
#[test]
fn numbers_clamp_on_commit() {
    let request = DialogRequest {
        controls: vec![
            DialogControl {
                kind: "intedit".into(),
                name: "i".into(),
                int_value: 40,
                int_min: 10,
                int_max: 500,
                ..Default::default()
            },
            DialogControl {
                kind: "floatedit".into(),
                name: "f".into(),
                y: 1,
                number: 1.25,
                number_min: 0.1,
                number_max: 10.0,
                step: 0.05,
                ..Default::default()
            },
            DialogControl {
                kind: "floatedit".into(),
                name: "g".into(),
                y: 2,
                number: 0.6,
                number_min: 0.0,
                number_max: 20.0,
                ..Default::default()
            },
            DialogControl {
                kind: "intedit".into(),
                name: "j".into(),
                y: 3,
                int_value: 5,
                int_min: 0,
                int_max: 30,
                ..Default::default()
            },
            DialogControl {
                kind: "floatedit".into(),
                name: "p".into(),
                y: 4,
                number: 1.23456789012345,
                ..Default::default()
            },
            DialogControl {
                kind: "intedit".into(),
                name: "u".into(),
                y: 5,
                int_value: 7,
                ..Default::default()
            },
            DialogControl {
                kind: "floatedit".into(),
                name: "q".into(),
                y: 6,
                number: 1_234_567_890_123_456.0,
                step: 1.0,
                ..Default::default()
            },
        ],
        buttons: Vec::new(),
        button_ids: Vec::new(),
    };
    let mut controller = ScriptDialogController::new();
    let result = present_capturing(
        &mut controller,
        "Numbers",
        request,
        "",
        DialogShownOptions::default(),
    );

    controller.set_focus(DialogFocusTarget::Control(0));
    controller.control_mut(0).unwrap().set_live_text("5".into());
    assert!(controller.control(0).unwrap().out_of_range);
    assert!(controller.hint_text().contains("10 to 500"));
    assert!(controller.hint_text().contains("5 becomes 10"));
    controller
        .control_mut(0)
        .unwrap()
        .set_live_text("50".into());
    assert!(!controller.control(0).unwrap().out_of_range);
    controller
        .control_mut(0)
        .unwrap()
        .set_live_text("5000".into());
    controller.handle_key("tab", None, false, false, false, false);
    assert_eq!(controller.control(0).unwrap().text, "500");

    controller.set_focus(DialogFocusTarget::Control(0));
    controller.handle_key("down", None, false, false, false, false);
    assert_eq!(controller.control(0).unwrap().text, "499");
    controller.handle_key("pagedown", None, false, false, false, false);
    assert_eq!(controller.control(0).unwrap().text, "489");
    controller.handle_key("pageup", None, false, false, false, false);
    controller.handle_key("up", None, false, false, false, false);
    controller.handle_key("up", None, false, false, false, false);
    assert_eq!(controller.control(0).unwrap().text, "500");
    controller.handle_wheel(0, -360);
    assert_eq!(controller.control(0).unwrap().text, "497");
    controller.control_mut(0).unwrap().set_live_text("".into());
    assert_eq!(
        controller.control(0).unwrap().placeholder_text(),
        "10 – 500"
    );
    controller.handle_key("tab", None, false, false, false, false);
    assert_eq!(controller.control(0).unwrap().text, "497");

    controller.set_focus(DialogFocusTarget::Control(0));
    controller
        .control_mut(0)
        .unwrap()
        .set_live_text("4x".into());
    assert!(controller.control(0).unwrap().bad);
    assert!(controller.hint_text().contains("4x becomes 497"));
    controller.handle_key("tab", None, false, false, false, false);
    assert_eq!(controller.control(0).unwrap().text, "497");

    controller.set_focus(DialogFocusTarget::Control(0));
    controller
        .control_mut(0)
        .unwrap()
        .set_live_text("45,9".into());
    assert!(!controller.control(0).unwrap().bad);
    assert!(controller.hint_text().contains("45,9 becomes 45"));
    controller.handle_key("tab", None, false, false, false, false);
    assert_eq!(controller.control(0).unwrap().text, "45");

    controller
        .control_mut(0)
        .unwrap()
        .set_live_text("497".into());
    controller.control_mut(0).unwrap().commit();
    controller.handle_wheel(0, 60);
    assert_eq!(controller.control(0).unwrap().text, "497");
    controller.handle_wheel(0, 60);
    assert_eq!(controller.control(0).unwrap().text, "498");
    controller.handle_wheel(0, -120);
    assert_eq!(controller.control(0).unwrap().text, "497");

    controller.set_focus(DialogFocusTarget::Control(1));
    controller.handle_key("up", None, false, false, false, false);
    assert_eq!(controller.control(1).unwrap().text, "1.3");
    controller.control_mut(1).unwrap().step_number(1);
    assert_eq!(controller.control(1).unwrap().text, "1.35");
    assert!(
        controller
            .hint_text()
            .contains("0.1 to 10, in steps of 0.05")
    );
    controller
        .control_mut(1)
        .unwrap()
        .set_live_text("0,01".into());
    assert!(controller.control(1).unwrap().out_of_range);
    controller.handle_key("tab", None, false, false, false, false);
    assert_eq!(controller.control(1).unwrap().text, "0.1");

    assert_eq!(controller.control(4).unwrap().text, "1.23456789012345");
    controller.set_focus(DialogFocusTarget::Control(5));
    controller
        .control_mut(5)
        .unwrap()
        .set_live_text("4x".into());
    assert!(controller.hint_text().contains("4x becomes 7"));
    controller.handle_key("tab", None, false, false, false, false);
    assert_eq!(controller.control(5).unwrap().text, "7");
    controller.set_focus(DialogFocusTarget::Control(5));
    controller
        .control_mut(5)
        .unwrap()
        .set_live_text("0x10".into());
    assert!(controller.control(5).unwrap().bad);
    controller.handle_key("tab", None, false, false, false, false);
    assert_eq!(controller.control(5).unwrap().text, "7");

    controller.set_focus(DialogFocusTarget::Control(6));
    controller.handle_key("up", None, false, false, false, false);
    assert_eq!(controller.control(6).unwrap().text, "1234567890123457");
    controller.close_without_button();
    assert!(result.lock().unwrap().is_some());
}

// parity: AutomationDialogTests::hintStripShowsTheHoveredElseTheFocusedHint
#[test]
fn hint_strip_shows_the_hovered_else_the_focused_hint() {
    let request = DialogRequest {
        controls: vec![
            DialogControl {
                kind: "edit".into(),
                name: "a".into(),
                hint: "First hint".into(),
                ..Default::default()
            },
            DialogControl {
                kind: "edit".into(),
                name: "b".into(),
                y: 1,
                hint: "A much longer second hint that explains the option in detail and wraps"
                    .into(),
                ..Default::default()
            },
        ],
        buttons: Vec::new(),
        button_ids: Vec::new(),
    };
    let mut controller = ScriptDialogController::new();
    let _ = present_capturing(
        &mut controller,
        "Hints",
        request,
        "",
        DialogShownOptions::default(),
    );
    assert!(controller.layout().hint_strip_visible);
    let height = controller.layout().hint_strip_height;
    assert_eq!(controller.hint_text(), "");
    controller.set_focus(DialogFocusTarget::Control(0));
    assert_eq!(controller.hint_text(), "First hint");
    controller.set_hovered(Some(1));
    assert!(controller.hint_text().ends_with("wraps"));
    controller.set_hovered(None);
    assert_eq!(controller.hint_text(), "First hint");
    controller.set_focus(DialogFocusTarget::Control(1));
    assert!(controller.hint_text().ends_with("wraps"));
    assert_eq!(controller.layout().hint_strip_height, height);
    controller.close_without_button();

    let no_hints = DialogRequest {
        controls: vec![DialogControl {
            kind: "edit".into(),
            name: "e".into(),
            ..Default::default()
        }],
        buttons: Vec::new(),
        button_ids: Vec::new(),
    };
    let _ = present_capturing(
        &mut controller,
        "No hints",
        no_hints,
        "",
        DialogShownOptions::default(),
    );
    assert!(!controller.layout().hint_strip_visible);
    controller.close_without_button();
}

// parity: AutomationDialogTests::colourFieldsTakeHtmlAndAss
#[test]
fn colour_fields_take_html_and_ass() {
    let request = DialogRequest {
        controls: vec![
            DialogControl {
                kind: "color".into(),
                name: "c".into(),
                text: "#E83A5F".into(),
                ..Default::default()
            },
            DialogControl {
                kind: "coloralpha".into(),
                name: "a".into(),
                y: 1,
                text: "#803A7BE8".into(),
                ..Default::default()
            },
        ],
        buttons: Vec::new(),
        button_ids: Vec::new(),
    };
    let mut controller = ScriptDialogController::new();
    let result = present_capturing(
        &mut controller,
        "Colours",
        request,
        "",
        DialogShownOptions::default(),
    );
    assert_eq!(controller.control(0).unwrap().text, "#E83A5F");
    assert_eq!(controller.control(1).unwrap().text, "#3A7BE880");

    controller.set_focus(DialogFocusTarget::ColourText(0));
    controller
        .control_mut(0)
        .unwrap()
        .set_live_text("&H5F3AE8&".into());
    assert_eq!(
        controller.control(0).unwrap().colour,
        ScriptColour::rgb(0xE8, 0x3A, 0x5F)
    );
    controller
        .control_mut(0)
        .unwrap()
        .set_live_text("00ff00".into());
    assert_eq!(
        controller.control(0).unwrap().colour,
        ScriptColour::rgb(0, 255, 0)
    );
    controller.handle_key("backspace", None, false, false, false, false);
    assert!(controller.control(0).unwrap().bad);
    controller.handle_key("tab", None, false, false, false, false);
    assert_eq!(controller.control(0).unwrap().text, "#00FF00");
    assert!(!controller.control(0).unwrap().bad);

    controller.set_focus(DialogFocusTarget::ColourText(1));
    controller
        .control_mut(1)
        .unwrap()
        .set_live_text("&H40FF0000&".into());
    controller.handle_key("tab", None, false, false, false, false);
    assert_eq!(controller.control(1).unwrap().text, "#0000FF40");

    controller.press_button(0);
    let r = result.lock().unwrap().clone().expect("result");
    assert_eq!(r.values[0], DialogValue::Text("#00FF00".into()));
    assert_eq!(r.values[1], DialogValue::Text("#400000FF".into()));
}

// parity: AutomationDialogTests::dropdownsFilterAboveTenItems
#[test]
fn dropdowns_filter_above_ten_items() {
    let masks: Vec<String> = [
        "square",
        "rounded square",
        "circle",
        "triangle 1",
        "triangle 2",
        "fade left",
        "fade right",
        "fade up",
        "fade down",
        "alignment grid",
        "rect. gradient",
        "ring",
        "diamond",
        "star",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    let request = DialogRequest {
        controls: vec![
            DialogControl {
                kind: "dropdown".into(),
                name: "m".into(),
                text: "circle".into(),
                items: masks,
                ..Default::default()
            },
            DialogControl {
                kind: "dropdown".into(),
                name: "s".into(),
                y: 1,
                text: "a".into(),
                items: vec!["a".into(), "b".into()],
                ..Default::default()
            },
            DialogControl {
                kind: "dropdown".into(),
                name: "x".into(),
                y: 2,
                text: "zzz".into(),
                items: vec!["a".into(), "b".into()],
                ..Default::default()
            },
        ],
        buttons: Vec::new(),
        button_ids: Vec::new(),
    };
    let mut controller = ScriptDialogController::new();
    let result = present_capturing(
        &mut controller,
        "Dropdowns",
        request,
        "",
        DialogShownOptions::default(),
    );

    controller.set_focus(DialogFocusTarget::Control(0));
    type_str(&mut controller, "f");
    assert_eq!(controller.open_dropdown_control(), Some(0));
    assert_eq!(
        controller
            .control(0)
            .unwrap()
            .dropdown
            .as_ref()
            .unwrap()
            .filter(),
        "f"
    );
    type_str(&mut controller, "ad");
    {
        let dd = controller.control(0).unwrap().dropdown.as_ref().unwrap();
        assert_eq!(dd.filter(), "fad");
        assert_eq!(dd.matches().len(), 4);
    }
    controller.handle_key("down", None, false, false, false, false);
    controller.handle_key("enter", None, false, false, false, false);
    assert_eq!(controller.open_dropdown_control(), None);
    assert_eq!(controller.control(0).unwrap().text, "fade right");
    assert!(result.lock().unwrap().is_none());
    assert_eq!(controller.focus(), Some(DialogFocusTarget::Control(0)));

    type_str(&mut controller, "s");
    assert_eq!(controller.open_dropdown_control(), Some(0));
    controller.handle_key("backspace", None, false, false, false, false);
    {
        let dd = controller
            .control_mut(0)
            .unwrap()
            .dropdown
            .as_mut()
            .unwrap();
        dd.set_ime_composing(Some("ri".into()));
        assert_eq!(dd.filter(), "");
        dd.commit_ime("ring");
        assert_eq!(dd.filter(), "ring");
        assert_eq!(dd.matches().len(), 1);
    }
    controller.handle_key("enter", None, false, false, false, false);
    assert_eq!(controller.control(0).unwrap().text, "ring");
    assert_eq!(controller.focus(), Some(DialogFocusTarget::Control(0)));

    type_str(&mut controller, "d");
    assert_eq!(controller.open_dropdown_control(), Some(0));
    controller.handle_key("tab", None, false, false, false, false);
    assert_eq!(controller.open_dropdown_control(), None);
    assert_eq!(controller.focus(), Some(DialogFocusTarget::Control(1)));
    assert_eq!(controller.control(0).unwrap().text, "ring");

    assert!(
        !controller
            .control(1)
            .unwrap()
            .dropdown
            .as_ref()
            .unwrap()
            .filters()
    );
    controller.handle_key("space", None, false, false, false, false);
    assert_eq!(controller.open_dropdown_control(), Some(1));
    type_str(&mut controller, "b");
    controller.handle_key("enter", None, false, false, false, false);
    assert_eq!(controller.control(1).unwrap().text, "b");
    assert_eq!(
        controller.control(2).unwrap().current_dropdown_index(),
        None
    );

    controller.press_button(0);
    let r = result.lock().unwrap().clone().expect("result");
    assert_eq!(r.values[0], DialogValue::Text("ring".into()));
    assert_eq!(r.values[1], DialogValue::Text("b".into()));
    assert_eq!(r.values[2], DialogValue::Text("zzz".into()));
}

#[gpui::test]
async fn sixty_item_dropdown_in_small_dialog_opens_floating_popup_larger_than_dialog(
    cx: &mut TestAppContext,
) {
    cx.update(install_shell_globals);
    let items: Vec<String> = (1..=60)
        .map(|i| {
            if i == 30 {
                "Option 30 — very long Aegisub script dropdown label exceeding dialog width".into()
            } else {
                format!("Option {i:02}")
            }
        })
        .collect();
    let request = DialogRequest {
        controls: vec![DialogControl {
            kind: "dropdown".into(),
            name: "pick".into(),
            text: "Option 01".into(),
            items,
            ..Default::default()
        }],
        buttons: vec!["OK".into()],
        button_ids: vec!["ok".into()],
    };
    let result = Arc::new(Mutex::new(None));
    let result_cb = Arc::clone(&result);
    let mut controller = ScriptDialogController::new();
    controller.present(
        "Small macro",
        request,
        Box::new(move |r| *result_cb.lock().unwrap() = Some(r)),
        "",
        DialogShownOptions::default(),
    );
    let dialog_h = controller.layout().window_height;
    let dialog_handle = cx
        .update(|cx| open_script_dialog_window(controller, None, cx))
        .await
        .expect("small dialog opens");

    let screen = Bounds {
        origin: Point::new(px(0.0), px(0.0)),
        size: Size::new(px(1280.0), px(720.0)),
    };
    let popup_task = cx
        .update(|cx| {
            dialog_handle.view.update(cx, |view, cx| {
                view.open_dropdown_popup(0, Point::new(px(80.0), px(80.0)), screen, None, cx)
            })
        })
        .expect("dropdown popup opens");
    let popup = popup_task.await.expect("popup handle");

    assert_ne!(popup.window.window_id(), dialog_handle.window.window_id());
    assert!(
        f32::from(popup.layout.bounds.size.height) > dialog_h,
        "popup height {:?} must exceed small dialog height {dialog_h}",
        popup.layout.bounds.size.height
    );
    assert!(popup.layout.scrollable);
    assert!(popup.layout.bounds.origin.y + popup.layout.bounds.size.height <= screen.size.height);

    let mut pop_vcx = VisualTestContext::from_window(popup.window.into(), cx);
    pop_vcx.update(|window, cx| {
        popup.view.update(cx, |p, cx| {
            p.handle_key("end", None, window, cx);
            assert_eq!(p.state().highlighted(), Some(59));
            p.handle_key("enter", None, window, cx);
        });
    });
    cx.run_until_parked();

    cx.update(|cx| {
        dialog_handle.view.update(cx, |view, _| {
            assert_eq!(view.controller().control(0).unwrap().text, "Option 60");
            view.controller_mut().press_button(0);
        });
    });
    let r = result.lock().unwrap().clone().expect("result");
    assert_eq!(r.values[0], DialogValue::Text("Option 60".into()));
}

// parity: AutomationDialogTests::mnemonicsWork
#[test]
fn mnemonics_work() {
    let request = DialogRequest {
        controls: vec![
            DialogControl {
                kind: "label".into(),
                name: "l".into(),
                label: "&Tags".into(),
                ..Default::default()
            },
            DialogControl {
                kind: "edit".into(),
                name: "t".into(),
                x: 1,
                ..Default::default()
            },
            DialogControl {
                kind: "checkbox".into(),
                name: "k".into(),
                x: 1,
                y: 1,
                label: "&Ignore".into(),
                ..Default::default()
            },
            DialogControl {
                kind: "label".into(),
                name: "r".into(),
                y: 2,
                label: "Fish && chips".into(),
                ..Default::default()
            },
        ],
        buttons: vec!["&Apply".into(), "&Load preset".into(), "Cancel".into()],
        button_ids: vec!["ok".into(), "".into(), "cancel".into()],
    };
    let mut controller = ScriptDialogController::new();
    let result = present_capturing(
        &mut controller,
        "Mnemonics",
        request,
        "",
        DialogShownOptions::default(),
    );
    assert_eq!(
        format_mnemonic_display(&controller.control(0).unwrap().spec.label, false),
        "Tags"
    );
    assert_eq!(
        format_mnemonic_display(&controller.control(3).unwrap().spec.label, false),
        "Fish &amp; chips"
    );
    assert_eq!(
        parse_mnemonic_label(&controller.buttons()[0]).plain,
        "Apply"
    );
    controller.set_alt_held(true);
    assert_eq!(
        format_mnemonic_display(&controller.control(0).unwrap().spec.label, true),
        "<u>T</u>ags"
    );
    controller.set_alt_held(false);
    assert_eq!(
        format_mnemonic_display(&controller.control(0).unwrap().spec.label, false),
        "Tags"
    );

    controller.handle_key("i", Some("i"), false, true, false, false);
    assert!(controller.control(2).unwrap().checked);
    controller.handle_key("t", Some("t"), false, true, false, false);
    assert_eq!(controller.focus(), Some(DialogFocusTarget::Control(1)));
    controller.handle_key("l", Some("l"), false, true, false, false);
    let r = result.lock().unwrap().clone().expect("result");
    assert_eq!(r.pressed, 1);
    assert_eq!(r.values[2], DialogValue::Boolean(true));
}

// parity: AutomationDialogTests::labelsKeepTheirLineBreaks
#[test]
fn labels_keep_their_line_breaks() {
    let request = DialogRequest {
        controls: vec![DialogControl {
            kind: "label".into(),
            name: "l".into(),
            label: "The installation of module '(Almost) Functional Suite' can only be satisfied from a feed DependencyControl doesn't trust:\nhttps://raw.githubusercontent.com/TypesettingTools/Functional/master/DependencyControl.json\n\nTrust this feed and proceed?".into(),
            ..Default::default()
        }],
        buttons: vec![
            "Cancel".into(),
            "Trust this time".into(),
            "Always trust this feed".into(),
        ],
        button_ids: vec!["cancel".into(), "".into(), "".into()],
    };
    let mut controller = ScriptDialogController::new();
    let result = present_capturing(
        &mut controller,
        "Trust",
        request,
        "",
        DialogShownOptions::default(),
    );
    assert_eq!(controller.control(0).unwrap().line_count(), 4);
    assert!(controller.layout().window_width < 1280.0);
    controller.close_without_button();
    assert!(result.lock().unwrap().is_some());
}

// parity: AutomationDialogTests::sizeGrowsTheFieldsAndIsCappedToTheScreen
#[test]
fn size_grows_the_fields_and_is_capped_to_the_screen() {
    let screen = Size::new(px(800.0), px(600.0));
    let mut controller = ScriptDialogController::with_screen(screen);

    let mut tall = DialogRequest::default();
    for y in 0..40 {
        tall.controls.push(DialogControl {
            kind: "edit".into(),
            name: format!("c{y}"),
            x: y % 12,
            y,
            text: format!("v{y}"),
            ..Default::default()
        });
    }
    let result = present_capturing(
        &mut controller,
        "Tall",
        tall,
        "",
        DialogShownOptions::default(),
    );
    assert!(controller.layout().window_width <= f32::from(screen.width));
    assert!(controller.layout().window_height <= f32::from(screen.height));
    controller.set_focus(DialogFocusTarget::Control(39));
    let (vx, vy, vw, vh) = controller.layout().cell_in_viewport(39).unwrap();
    assert!(vx >= 0.0 && vx + vw <= controller.layout().viewport_width + 1.0);
    assert!(vy >= 0.0 && vy + vh <= controller.layout().viewport_height + 1.0);
    controller.close_without_button();
    assert!(result.lock().unwrap().is_some());

    let huge = DialogRequest {
        controls: vec![DialogControl {
            kind: "edit".into(),
            name: "e".into(),
            x: i32::MAX - 1,
            y: i32::MAX - 1,
            width: i32::MAX,
            height: i32::MAX,
            ..Default::default()
        }],
        buttons: Vec::new(),
        button_ids: Vec::new(),
    };
    let result = present_capturing(
        &mut controller,
        "Huge",
        huge,
        "",
        DialogShownOptions::default(),
    );
    let spec = &controller.control(0).unwrap().spec;
    assert_eq!(spec.x, GRID_MAX_CELLS - 1);
    assert_eq!(spec.width, GRID_MAX_CELLS);
    assert_eq!(spec.height, GRID_MAX_CELLS);
    assert!(controller.layout().window_width <= f32::from(screen.width));
    controller.close_without_button();
    assert!(result.lock().unwrap().is_some());
}

// parity: AutomationDialogTests::sizeIsKeptPerScriptAndDialog
#[test]
fn size_is_kept_per_script_and_dialog() {
    let a = DialogRequest {
        controls: vec![DialogControl {
            kind: "edit".into(),
            name: "git_path".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let mut b = a.clone();
    b.controls[0].name = "other".into();

    let mut controller = ScriptDialogController::new();
    let mut id_of = |r: &DialogRequest, source: &str| -> String {
        let _ = present_capturing(
            &mut controller,
            "t",
            r.clone(),
            source,
            DialogShownOptions::default(),
        );
        let id = controller.dialog_id().to_owned();
        controller.withdraw();
        id
    };

    let one = id_of(&a, "/s/gitsigns.moon\nConfigure");
    assert!(one.starts_with("automation."));
    assert!(!one.contains('\t') && !one.contains('\n'));
    assert_eq!(id_of(&a, "/s/gitsigns.moon\nConfigure"), one);
    assert_ne!(id_of(&b, "/s/gitsigns.moon\nConfigure"), one);
    assert_ne!(id_of(&a, "/s/gitsigns.moon\nShow diff"), one);
    assert!(id_of(&a, "").is_empty());
    assert_eq!(
        dialog_geometry_id("/s/x.lua\nm", &a),
        id_of(&a, "/s/x.lua\nm")
    );
}

// parity: AutomationDialogTests::presetsAreKeptPerScriptAndDialog
#[test]
fn presets_are_kept_per_script_and_dialog() {
    let dir = temp_dir("presets-per-dialog");
    let dialog = sample_request();
    let key = dialog_memory_key("/s/gradient.moon", &dialog);
    let mut moved = dialog.clone();
    moved.controls[1].text = "other".into();
    moved.controls[1].x = 3;
    assert_eq!(dialog_memory_key("/s/gradient.moon", &moved), key);

    let other_script = dialog_memory_key("/s/blur.moon", &dialog);
    let mut renamed = dialog.clone();
    renamed.controls[1].name = "tags".into();
    let other_dialog = dialog_memory_key("/s/gradient.moon", &renamed);
    assert_ne!(other_script, key);
    assert_ne!(other_dialog, key);
    assert_ne!(other_script, other_dialog);

    {
        let mut memory = ScriptDialogMemory::new(Settings::new(FileStorage::open(&dir)));
        let soft = [
            ("text".into(), DialogValue::Text("soft".into())),
            ("n".into(), DialogValue::Integer(3)),
        ]
        .into_iter()
        .collect();
        let hard = [("text".into(), DialogValue::Text("hard".into()))]
            .into_iter()
            .collect();
        let blur = [("text".into(), DialogValue::Text("blur".into()))]
            .into_iter()
            .collect();
        memory.save_preset(&key, "Soft", &soft, Tier::Mine);
        memory.save_preset(&key, "Hard", &hard, Tier::Mine);
        memory.save_preset(&other_script, "Blur", &blur, Tier::Mine);
        assert_eq!(memory.presets(&key), vec!["Soft", "Hard"]);
        assert_eq!(memory.presets(&other_script), vec!["Blur"]);
        assert!(memory.presets(&other_dialog).is_empty());

        let replaced = [("flag".into(), DialogValue::Boolean(false))]
            .into_iter()
            .collect();
        memory.save_preset(&key, "Soft", &replaced, Tier::Mine);
        assert_eq!(memory.presets(&key), vec!["Soft", "Hard"]);
        assert_eq!(memory.preset(&key, "Soft", None), Some(replaced));
        memory.delete_preset(&key, "Soft", None);
        assert_eq!(memory.presets(&key), vec!["Hard"]);
        assert!(memory.preset(&key, "Soft", None).is_none());

        let mut answer = initial_dialog_result(&dialog);
        answer.pressed = 0;
        answer.values[2] = DialogValue::Integer(33);
        memory.remember(&key, &last_dialog_answer(&dialog, &answer));
        assert!(memory.settings_mut().storage_mut().flush());
    }

    let again = ScriptDialogMemory::new(Settings::new(FileStorage::open(&dir)));
    assert_eq!(again.presets(&key), vec!["Hard"]);
    assert_eq!(
        again.preset(&key, "Hard", None),
        Some(
            [("text".into(), DialogValue::Text("hard".into()))]
                .into_iter()
                .collect()
        )
    );
    let last = again.last_answer(&key).expect("persisted last answer");
    assert_eq!(last.pressed, 0);
    assert_eq!(
        dialog_value_of(&dialog.controls[2], &last.answered["n"]),
        Some(DialogValue::Integer(33))
    );
    assert_eq!(
        dialog_value_of(&dialog.controls[3], &last.sent["f"]),
        Some(DialogValue::Number(1.5))
    );
    assert!(again.last_answer(&other_script).is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

// parity: AutomationDialogTests::lastAnswersKeepTheNewestTwoHundred
#[test]
fn last_answers_keep_the_newest_two_hundred() {
    let mut memory = ScriptDialogMemory::in_memory();
    let dialog = sample_request();
    let key = |i: usize| dialog_memory_key(&format!("/s/{i}.lua"), &dialog);
    let answer = last_dialog_answer(&dialog, &initial_dialog_result(&dialog));
    for i in 0..205 {
        memory.remember(&key(i), &answer);
    }
    assert_eq!(
        memory.settings().list(ids::AUTOMATION_DIALOG_ANSWERS).len(),
        MAX_KEPT_ANSWERS
    );
    for i in 0..5 {
        assert!(memory.last_answer(&key(i)).is_none());
    }
    assert!(memory.last_answer(&key(5)).is_some());
    memory.remember(&key(5), &answer);
    memory.remember(&key(300), &answer);
    assert!(memory.last_answer(&key(5)).is_some());
    assert!(memory.last_answer(&key(6)).is_none());
}

// parity: AutomationDialogTests::moreMenuFillsAndMarkersPutBack
#[test]
fn more_menu_fills_and_markers_put_back() {
    let mut memory = ScriptDialogMemory::in_memory();
    let dialog = sample_request();
    let key = dialog_memory_key("/s/x.lua", &dialog);

    let mut last = initial_dialog_result(&dialog);
    last.pressed = 0;
    last.values[1] = DialogValue::Text("typed".into());
    last.values[2] = DialogValue::Integer(30);
    last.values[4] = DialogValue::Boolean(false);
    last.values[5] = DialogValue::Text("a".into());
    memory.remember(&key, &last_dialog_answer(&dialog, &last));
    let twenty = [
        ("n".into(), DialogValue::Integer(20)),
        ("pick".into(), DialogValue::Text("missing".into())),
    ]
    .into_iter()
    .collect();
    memory.save_preset(&key, "Twenty", &twenty, Tier::Mine);

    let mut controller = ScriptDialogController::new();
    controller.set_memory(Some(memory));

    let _ = present_capturing(
        &mut controller,
        "Plain",
        dialog.clone(),
        "",
        DialogShownOptions::default(),
    );
    assert!(!controller.more_button_visible());
    controller.close_without_button();

    let result = present_capturing(
        &mut controller,
        "Memory",
        dialog,
        "",
        DialogShownOptions {
            memory_key: key.clone(),
            ..Default::default()
        },
    );
    assert!(controller.more_button_visible());
    assert_eq!(controller.more_button_label(), "More options");
    assert!(controller.has_last_used());
    assert_eq!(controller.presets(), vec!["Twenty"]);
    for i in 0..6 {
        assert!(!controller.differs(i));
    }

    assert!(controller.fill_last_used());
    assert_eq!(controller.control(1).unwrap().text, "typed");
    assert_eq!(controller.control(2).unwrap().text, "30");
    assert!(!controller.control(4).unwrap().checked);
    assert_eq!(controller.control(5).unwrap().text, "a");
    for i in [1, 2, 4, 5] {
        assert!(controller.differs(i));
    }
    assert!(!controller.differs(3));
    assert!(
        controller
            .accessible_description(2)
            .contains("Changed from the script’s 12.")
    );

    controller.reset_control(2);
    assert_eq!(controller.control(2).unwrap().text, "12");
    assert!(!controller.differs(2));

    assert!(controller.fill_preset("Twenty", None));
    assert_eq!(controller.control(2).unwrap().text, "20");
    assert_eq!(controller.control(5).unwrap().text, "a");

    controller.open_save_preset_popover();
    controller.set_save_preset_name("Twenty");
    assert!(controller.save_popover().taken);
    assert_eq!(controller.save_popover().save_button_label, "Replace");
    controller.set_save_preset_name("Mine");
    assert!(controller.confirm_save_preset_popover());
    assert_eq!(controller.presets(), vec!["Twenty", "Mine"]);

    controller.open_save_preset_popover();
    controller.set_save_preset_name("Dropped");
    controller.revert_save_preset_popover();
    assert_eq!(controller.presets().len(), 2);

    controller.delete_preset("Twenty", None);
    assert_eq!(controller.presets(), vec!["Mine"]);
    assert_eq!(
        controller.more_menu_row_ids(),
        vec!["dialogLastUsed", "dialogPresetsMenu", "|", "dialogReset"]
    );
    assert_eq!(
        controller.presets_menu_row_ids(),
        vec![
            "dialogPreset_Mine",
            "|",
            "dialogSavePreset",
            "|",
            "dialogDeletePresetMenu"
        ]
    );

    controller.reset_all_to_script();
    assert_eq!(controller.control(1).unwrap().text, "t");
    assert_eq!(controller.control(2).unwrap().text, "12");
    assert!(controller.control(4).unwrap().checked);
    assert_eq!(controller.control(5).unwrap().text, "b");
    for i in 0..6 {
        assert!(!controller.differs(i));
    }

    controller
        .control_mut(1)
        .unwrap()
        .set_live_text("sent".into());
    controller.press_button(0);
    assert_eq!(
        result.lock().unwrap().as_ref().unwrap().values[1],
        DialogValue::Text("sent".into())
    );
}

// parity: AutomationDialogTests::presetNamesShowAsTyped
#[test]
fn preset_names_show_as_typed() {
    let mut memory = ScriptDialogMemory::in_memory();
    let dialog = sample_request();
    let key = dialog_memory_key("/s/x.lua", &dialog);
    let name = "<b>Mine</b>";
    memory.save_preset(
        &key,
        name,
        &[("n".into(), DialogValue::Integer(20))]
            .into_iter()
            .collect(),
        Tier::Mine,
    );

    let mut controller = ScriptDialogController::new();
    controller.set_memory(Some(memory));
    let _ = present_capturing(
        &mut controller,
        "Memory",
        dialog,
        "",
        DialogShownOptions {
            memory_key: key,
            ..Default::default()
        },
    );

    controller.open_save_preset_popover();
    controller.set_save_preset_name(name);
    assert!(controller.save_popover().taken);
    assert!(controller.save_popover().plain_text_warning.contains(name));
    controller.revert_save_preset_popover();

    controller.ask_delete_preset(name, None);
    let prompt = controller.delete_prompt().expect("delete prompt");
    assert!(prompt.plain_text_body.contains(name));
    controller.answer_delete_prompt(true);
    assert!(controller.presets().is_empty());
    controller.close_without_button();
}

// parity: AutomationDialogTests::presetsHaveAProjectTier
#[test]
fn presets_have_a_project_tier() {
    let dir = temp_dir("project-tier");
    let show = dir.join("show");
    std::fs::create_dir_all(&show).expect("create project dir");

    let mut memory = ScriptDialogMemory::in_memory();
    let dialog = sample_request();
    let key = dialog_memory_key("/s/x.lua", &dialog);
    memory.save_preset(
        &key,
        "Soft",
        &[("n".into(), DialogValue::Integer(10))]
            .into_iter()
            .collect(),
        Tier::Mine,
    );
    memory.set_project_root(&show);
    memory.save_preset(
        &key,
        "Soft",
        &[("n".into(), DialogValue::Integer(30))]
            .into_iter()
            .collect(),
        Tier::Project,
    );

    let mut controller = ScriptDialogController::new();
    controller.set_memory(Some(memory));
    let _ = present_capturing(
        &mut controller,
        "Tiers",
        dialog,
        "",
        DialogShownOptions {
            memory_key: key.clone(),
            ..Default::default()
        },
    );

    assert!(controller.has_project());
    let entries = controller.preset_menu_entries();
    let project = entries
        .iter()
        .find(|e| e.id == "dialogPreset_project_Soft")
        .expect("project row");
    let mine = entries
        .iter()
        .find(|e| e.id == "dialogPreset_mine_Soft")
        .expect("mine row");
    assert_eq!(project.detail_text, "Project");
    assert!(project.enabled);
    assert!(!mine.enabled);
    assert_eq!(mine.help, "Hidden by the project’s copy");
    assert_eq!(
        controller.preset_values("Soft", None).unwrap()[2],
        Some(DialogValue::Integer(30))
    );
    assert_eq!(
        controller.preset_values("Soft", Some(Tier::Mine)).unwrap()[2],
        Some(DialogValue::Integer(10))
    );
    assert_eq!(
        controller.delete_preset_menu_row_ids(),
        vec!["dialogDeletePreset_project_Soft"]
    );

    let rows = controller.presets_menu_row_ids();
    assert!(rows.ends_with(&[
        "dialogSavePreset".into(),
        "|".into(),
        "dialogCopyToProjectMenu".into(),
        "dialogCopyToMineMenu".into(),
        "dialogMoveToProjectMenu".into(),
        "dialogMoveToMineMenu".into(),
        "|".into(),
        "dialogDeletePresetMenu".into(),
    ]));

    controller.open_save_preset_popover();
    assert_eq!(
        controller.save_popover().save_button_label,
        "Save to project"
    );
    controller.set_save_preset_name("Firm");
    assert!(controller.confirm_save_preset_popover());
    assert!(show.join(".hikari/presets.toml").exists());

    controller.open_save_preset_popover();
    controller.set_save_preset_tier(Tier::Mine);
    assert_eq!(controller.save_popover().save_button_label, "Save to yours");
    assert!(
        controller
            .memory()
            .unwrap()
            .settings()
            .list(ids::WORKSPACE_SAVE_TIERS)
            .contains(&"dialogPresets\tmine".to_owned())
    );
    controller.revert_save_preset_popover();

    let clashes = controller.preset_clashes("Soft", Tier::Mine);
    assert_eq!(clashes.len(), 1);
    assert_eq!(clashes[0].suggestion, "Soft (2)");
    let landed = controller.copy_preset(
        "Soft",
        Tier::Mine,
        &ClashChoice {
            action: ClashAction::Rename,
            new_name: String::new(),
        },
    );
    assert_eq!(landed.as_deref(), Some("Soft (2)"));
    assert_eq!(controller.presets(), vec!["Soft", "Firm", "Soft (2)"]);
    controller.close_without_button();
    let _ = std::fs::remove_dir_all(&dir);
}

// parity: AutomationDialogTests::filledDialogShowsItsValuesAndNotice
#[test]
fn filled_dialog_shows_its_values_and_notice() {
    let dialog = sample_request();
    let mut filled = initial_dialog_result(&dialog);
    filled.values[1] = DialogValue::Text("last".into());
    filled.values[2] = DialogValue::Integer(40);

    let mut controller = ScriptDialogController::new();
    let result = present_capturing(
        &mut controller,
        "Filled",
        dialog.clone(),
        "",
        DialogShownOptions {
            values: Some(filled),
            memory_key: String::new(),
            notice: "Shown because it changed.".into(),
        },
    );
    assert_eq!(controller.control(1).unwrap().text, "last");
    assert_eq!(controller.control(2).unwrap().text, "40");
    assert!(controller.differs(1));
    assert!(controller.differs(2));
    assert!(controller.has_notice());
    assert_eq!(controller.notice(), "Shown because it changed.");
    assert_eq!(controller.script_value_text(2), "12");
    assert_eq!(controller.script_value_text(4), "ticked");
    controller.press_button(0);
    assert_eq!(
        result.lock().unwrap().as_ref().unwrap().values[2],
        DialogValue::Integer(40)
    );

    let _ = present_capturing(
        &mut controller,
        "Plain",
        dialog,
        "",
        DialogShownOptions::default(),
    );
    assert!(!controller.has_notice());
    controller.withdraw();
}

// parity: AutomationDialogTests::buttonsStayInTheWindowShownAgain
#[test]
fn buttons_stay_in_the_window_shown_again() {
    let mut request = sample_request();
    request.buttons = vec!["Apply".into(), "Load preset".into(), "Cancel".into()];
    request.button_ids = vec!["ok".into(), "".into(), "cancel".into()];
    let key = dialog_memory_key("/s/gradient.moon", &request);

    let mut controller = ScriptDialogController::new();
    controller.set_memory(Some(ScriptDialogMemory::in_memory()));

    for _round in 0..3 {
        let result = present_capturing(
            &mut controller,
            "Gradient",
            request.clone(),
            "/s/gradient.moon\nGradient",
            DialogShownOptions {
                memory_key: key.clone(),
                ..Default::default()
            },
        );
        let last = controller.layout().buttons.get(2).expect("Cancel button");
        assert!(
            last.x + last.width <= controller.layout().window_width - 24.0 + 0.5,
            "Cancel button overflows dialog width"
        );
        controller.close_without_button();
        assert!(result.lock().unwrap().is_some());
    }
}

// parity: AutomationDialogTests::defaultButtonsShowOkAndCancel
#[test]
fn default_buttons_show_ok_and_cancel() {
    let mut request = sample_request();
    request.buttons.clear();
    request.button_ids.clear();

    let mut controller = ScriptDialogController::new();
    let result = present_capturing(
        &mut controller,
        "Default",
        request.clone(),
        "",
        DialogShownOptions::default(),
    );
    assert_eq!(controller.buttons(), &["OK", "Cancel"]);
    assert_eq!(controller.enter_button(), 0);
    controller.handle_key("enter", None, false, false, false, false);
    let r = result.lock().unwrap().clone().expect("result");
    assert_eq!(r.pressed, 0);
    assert_eq!(
        aegisub_dialog_answer(&request, &r).button,
        AegisubButtonReturn::Label(String::new())
    );

    let result2 = present_capturing(
        &mut controller,
        "Default Cancel",
        request.clone(),
        "",
        DialogShownOptions::default(),
    );
    controller.press_button(1);
    let r2 = result2.lock().unwrap().clone().expect("result");
    assert_eq!(
        aegisub_dialog_answer(&request, &r2).button,
        AegisubButtonReturn::Cancelled
    );
}

// parity: AutomationDialogTests::scriptDialogRoundTripThroughQml
#[test]
fn script_dialog_round_trip_through_view() {
    let request = DialogRequest {
        controls: vec![
            DialogControl {
                kind: "label".into(),
                name: "lbl".into(),
                label: "Hello".into(),
                ..Default::default()
            },
            DialogControl {
                kind: "edit".into(),
                name: "text".into(),
                x: 1,
                text: "t".into(),
                ..Default::default()
            },
            DialogControl {
                kind: "intedit".into(),
                name: "7".into(),
                y: 1,
                int_value: 12,
                int_min: 0,
                int_max: 100,
                ..Default::default()
            },
            DialogControl {
                kind: "floatedit".into(),
                name: "f".into(),
                x: 1,
                y: 1,
                number: 1.5,
                ..Default::default()
            },
            DialogControl {
                kind: "checkbox".into(),
                name: "flag".into(),
                y: 2,
                label: "Flag".into(),
                checked: true,
                ..Default::default()
            },
            DialogControl {
                kind: "dropdown".into(),
                name: "pick".into(),
                x: 1,
                y: 2,
                text: "b".into(),
                items: vec!["a".into(), "b".into()],
                ..Default::default()
            },
        ],
        buttons: vec!["Go".into(), "Cancel".into()],
        button_ids: vec!["ok".into(), "cancel".into()],
    };
    let mut controller = ScriptDialogController::new();
    let result = present_capturing(
        &mut controller,
        "Host fixture",
        request.clone(),
        "",
        DialogShownOptions::default(),
    );
    controller
        .control_mut(1)
        .unwrap()
        .set_live_text("typed".into());
    controller
        .control_mut(2)
        .unwrap()
        .set_live_text("99".into());
    controller
        .control_mut(3)
        .unwrap()
        .set_live_text("2.5".into());
    controller.control_mut(4).unwrap().checked = false;
    controller.control_mut(5).unwrap().set_dropdown_index(0);
    controller.press_button(1);

    let answer = aegisub_dialog_answer(&request, result.lock().unwrap().as_ref().unwrap());
    assert_eq!(answer.button, AegisubButtonReturn::Cancelled);
    assert_eq!(answer.values["7"], DialogValue::Integer(99));
    assert_eq!(answer.values["f"], DialogValue::Number(2.5));
    assert_eq!(answer.values["flag"], DialogValue::Boolean(false));
    assert_eq!(answer.values["pick"], DialogValue::Text("a".into()));
    assert_eq!(answer.values["text"], DialogValue::Text("typed".into()));
}

// parity: AutomationDialogTests::realScriptDialogsAnswerAsInAegisub
#[test]
fn real_script_dialogs_answer_as_in_aegisub() {
    let mut controller = ScriptDialogController::new();

    let configure = DialogRequest {
        controls: vec![
            DialogControl {
                kind: "label".into(),
                label: "Git".into(),
                ..Default::default()
            },
            DialogControl {
                kind: "edit".into(),
                name: "git_path".into(),
                x: 1,
                text: "git".into(),
                ..Default::default()
            },
        ],
        buttons: vec!["Save".into(), "Cancel".into()],
        button_ids: vec!["ok".into(), "cancel".into()],
    };
    let r = present_capturing(
        &mut controller,
        "Configure",
        configure.clone(),
        "",
        DialogShownOptions::default(),
    );
    assert_eq!(controller.focus(), Some(DialogFocusTarget::Button(0)));
    controller.handle_key("tab", None, false, false, false, false);
    assert_eq!(controller.focus(), Some(DialogFocusTarget::Button(1)));
    controller.handle_key("space", None, false, false, false, false);
    let ans = aegisub_dialog_answer(&configure, r.lock().unwrap().as_ref().unwrap());
    assert_eq!(ans.button, AegisubButtonReturn::Cancelled);
    assert_eq!(ans.values["git_path"], DialogValue::Text("git".into()));

    let r = present_capturing(
        &mut controller,
        "Configure",
        configure.clone(),
        "",
        DialogShownOptions::default(),
    );
    controller.set_focus(DialogFocusTarget::Control(1));
    type_str(&mut controller, "-2");
    controller.handle_key("enter", None, false, false, false, false);
    let ans = aegisub_dialog_answer(&configure, r.lock().unwrap().as_ref().unwrap());
    assert_eq!(ans.button, AegisubButtonReturn::Label("Save".into()));
    assert_eq!(ans.values["git_path"], DialogValue::Text("git-2".into()));

    let feed = DialogRequest {
        controls: vec![DialogControl {
            kind: "label".into(),
            label: "Feed".into(),
            ..Default::default()
        }],
        buttons: vec!["Trust".into(), "Fetch once".into(), "Cancel".into()],
        button_ids: vec!["".into(), "ok".into(), "cancel".into()],
    };
    let r = present_capturing(
        &mut controller,
        "Feed",
        feed.clone(),
        "",
        DialogShownOptions::default(),
    );
    assert_eq!(controller.focus(), Some(DialogFocusTarget::Button(1)));
    controller.handle_key("enter", None, false, false, false, false);
    assert_eq!(
        aegisub_dialog_answer(&feed, r.lock().unwrap().as_ref().unwrap()).button,
        AegisubButtonReturn::Label("Fetch once".into())
    );

    let install = DialogRequest {
        controls: vec![
            DialogControl {
                kind: "edit".into(),
                name: "macro".into(),
                ..Default::default()
            },
            DialogControl {
                kind: "edit".into(),
                name: "module".into(),
                y: 1,
                ..Default::default()
            },
        ],
        buttons: Vec::new(),
        button_ids: Vec::new(),
    };
    let r = present_capturing(
        &mut controller,
        "Install",
        install.clone(),
        "",
        DialogShownOptions::default(),
    );
    assert_eq!(controller.buttons(), &["OK", "Cancel"]);
    controller.handle_key("enter", None, false, false, false, false);
    let ans = aegisub_dialog_answer(&install, r.lock().unwrap().as_ref().unwrap());
    assert_eq!(ans.button, AegisubButtonReturn::Label(String::new()));
    assert_eq!(ans.values["macro"], DialogValue::Text(String::new()));
    assert_eq!(ans.values["module"], DialogValue::Text(String::new()));
}

// parity: AutomationDialogTests::cancelledRunWithdrawsTheDialog
#[test]
fn cancelled_run_withdraws_the_dialog() {
    let mut controller = ScriptDialogController::new();
    let replied = Arc::new(Mutex::new(false));
    let replied_cb = Arc::clone(&replied);
    controller.present_dialog(
        "Cancel me".into(),
        sample_request(),
        Box::new(move |_| *replied_cb.lock().unwrap() = true),
        String::new(),
        DialogShownOptions::default(),
    );
    assert!(controller.is_open());
    controller.withdraw_dialog();
    assert!(!controller.is_open());
    assert!(!*replied.lock().unwrap());
}

// parity: AutomationDialogTests::captureProbeDialogCasesAnswer
#[test]
fn capture_probe_dialog_cases_answer() {
    let mut controller = ScriptDialogController::new();

    let defaults_req = DialogRequest {
        controls: vec![DialogControl {
            kind: "edit".into(),
            name: "e".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let r = present_capturing(
        &mut controller,
        "defaults-ok",
        defaults_req.clone(),
        "",
        DialogShownOptions::default(),
    );
    assert_eq!(controller.focus(), Some(DialogFocusTarget::Button(0)));
    controller.handle_key("enter", None, false, false, false, false);
    assert_eq!(
        aegisub_dialog_answer(&defaults_req, r.lock().unwrap().as_ref().unwrap()).button,
        AegisubButtonReturn::Label(String::new())
    );

    let r = present_capturing(
        &mut controller,
        "defaults-escape",
        defaults_req.clone(),
        "",
        DialogShownOptions::default(),
    );
    controller.handle_key("escape", None, false, false, false, false);
    assert_eq!(
        aegisub_dialog_answer(&defaults_req, r.lock().unwrap().as_ref().unwrap()).button,
        AegisubButtonReturn::Cancelled
    );

    let buttons_req = DialogRequest {
        controls: vec![DialogControl {
            kind: "edit".into(),
            name: "e".into(),
            ..Default::default()
        }],
        buttons: vec!["Apply".into(), "Cancel".into()],
        button_ids: vec!["ok".into(), "cancel".into()],
    };
    let r = present_capturing(
        &mut controller,
        "buttons-return",
        buttons_req.clone(),
        "",
        DialogShownOptions::default(),
    );
    controller.handle_key("enter", None, false, false, false, false);
    assert_eq!(
        aegisub_dialog_answer(&buttons_req, r.lock().unwrap().as_ref().unwrap()).button,
        AegisubButtonReturn::Label("Apply".into())
    );

    let r = present_capturing(
        &mut controller,
        "buttons-escape",
        buttons_req.clone(),
        "",
        DialogShownOptions::default(),
    );
    controller.handle_key("escape", None, false, false, false, false);
    assert_eq!(
        aegisub_dialog_answer(&buttons_req, r.lock().unwrap().as_ref().unwrap()).button,
        AegisubButtonReturn::Cancelled
    );

    let mut invalid_req = DialogRequest {
        buttons: vec!["A".into()],
        ..Default::default()
    };
    let err = apply_button_id_map(&mut invalid_req, &[("ok".into(), "Missing".into())])
        .expect_err("invalid button id must fail");
    assert!(err.contains("Invalid button for id ok"));

    let mut unknown_req = DialogRequest {
        buttons: vec!["A".into()],
        ..Default::default()
    };
    apply_button_id_map(
        &mut unknown_req,
        &[("not_a_real_id".into(), "Missing".into())],
    )
    .expect("unknown button id ignored");
    let r = present_capturing(
        &mut controller,
        "button-id-unknown",
        unknown_req.clone(),
        "",
        DialogShownOptions::default(),
    );
    controller.handle_key("enter", None, false, false, false, false);
    assert_eq!(
        aegisub_dialog_answer(&unknown_req, r.lock().unwrap().as_ref().unwrap()).button,
        AegisubButtonReturn::Label("A".into())
    );

    let float_req = DialogRequest {
        controls: vec![DialogControl {
            kind: "floatedit".into(),
            name: "f".into(),
            number: 0.0,
            step: 1.0,
            ..Default::default()
        }],
        ..Default::default()
    };
    let r = present_capturing(
        &mut controller,
        "float-step-up",
        float_req.clone(),
        "",
        DialogShownOptions::default(),
    );
    controller.set_focus(DialogFocusTarget::Control(0));
    controller.handle_key("up", None, false, false, false, false);
    controller.handle_key("enter", None, false, false, false, false);
    assert_eq!(
        aegisub_dialog_answer(&float_req, r.lock().unwrap().as_ref().unwrap()).values["f"],
        DialogValue::Number(1.0)
    );

    let int_req = DialogRequest {
        controls: vec![DialogControl {
            kind: "intedit".into(),
            name: "i".into(),
            int_value: 0,
            ..Default::default()
        }],
        ..Default::default()
    };
    let r = present_capturing(
        &mut controller,
        "int-step-up",
        int_req.clone(),
        "",
        DialogShownOptions::default(),
    );
    controller.set_focus(DialogFocusTarget::Control(0));
    controller.handle_key("up", None, false, false, false, false);
    controller.handle_key("enter", None, false, false, false, false);
    assert_eq!(
        aegisub_dialog_answer(&int_req, r.lock().unwrap().as_ref().unwrap()).values["i"],
        DialogValue::Integer(1)
    );

    let r = present_capturing(
        &mut controller,
        "edit-typed",
        defaults_req.clone(),
        "",
        DialogShownOptions::default(),
    );
    type_str(&mut controller, "ignored-while-button-focused");
    controller.handle_key("enter", None, false, false, false, false);
    assert_eq!(
        aegisub_dialog_answer(&defaults_req, r.lock().unwrap().as_ref().unwrap()).values["e"],
        DialogValue::Text(String::new())
    );
}

#[gpui::test]
async fn dialog_close_and_replacement_clean_up_child_popups(cx: &mut TestAppContext) {
    cx.update(install_shell_globals);

    let req = DialogRequest {
        controls: vec![
            DialogControl {
                kind: "dropdown".into(),
                name: "first".into(),
                y: 0,
                items: (1..=30).map(|i| format!("First {i}")).collect(),
                text: "First 1".into(),
                ..Default::default()
            },
            DialogControl {
                kind: "dropdown".into(),
                name: "second".into(),
                y: 1,
                items: (1..=30).map(|i| format!("Second {i}")).collect(),
                text: "Second 1".into(),
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let screen = Bounds {
        origin: Point::new(px(0.0), px(0.0)),
        size: Size::new(px(1280.0), px(720.0)),
    };
    let mut controller = ScriptDialogController::with_screen(screen.size);
    let _res = present_capturing(
        &mut controller,
        "Popup lifecycle",
        req,
        "",
        DialogShownOptions::default(),
    );

    let dialog_handle = cx
        .update(|cx| open_script_dialog_window(controller, None, cx))
        .await
        .expect("script dialog window opens");

    let first_task = cx
        .update(|cx| {
            dialog_handle.view.update(cx, |view, cx| {
                view.open_dropdown_popup(0, Point::new(px(80.0), px(80.0)), screen, None, cx)
            })
        })
        .expect("first dropdown opens");
    let first_popup = first_task.await.expect("first popup window opens");
    let first_id = first_popup.window.window_id();
    cx.update(|cx| {
        dialog_handle
            .view
            .update(cx, |view, cx| view.attach_dropdown_handle(first_popup, cx));
    });
    assert!(cx.update(|cx| cx.windows().iter().any(|w| w.window_id() == first_id)));

    let second_task = cx
        .update(|cx| {
            dialog_handle.view.update(cx, |view, cx| {
                view.open_dropdown_popup(1, Point::new(px(80.0), px(80.0)), screen, None, cx)
            })
        })
        .expect("second dropdown opens");
    let second_popup = second_task.await.expect("second popup window opens");
    let second_id = second_popup.window.window_id();
    cx.update(|cx| {
        dialog_handle
            .view
            .update(cx, |view, cx| view.attach_dropdown_handle(second_popup, cx));
    });
    cx.run_until_parked();

    assert!(
        !cx.update(|cx| cx.windows().iter().any(|w| w.window_id() == first_id)),
        "opening a replacement popup must close the previous child popup"
    );
    assert!(cx.update(|cx| cx.windows().iter().any(|w| w.window_id() == second_id)));

    let _ = cx.update(|cx| {
        dialog_handle
            .window
            .update(cx, |_, window, _| window.remove_window())
    });
    cx.run_until_parked();

    assert!(
        !cx.update(|cx| cx.windows().iter().any(|w| w.window_id() == second_id)),
        "closing the dialog must close its active child popup"
    );
}

#[gpui::test]
async fn dialog_view_tracks_i18n_entity_locale_changes(cx: &mut TestAppContext) {
    cx.update(install_shell_globals);

    let i18n = cx.new(|_| I18nEntity::bundled());
    i18n.update(cx, |entity, cx| {
        assert!(entity.set_language("pl", cx));
    });

    let mut controller = ScriptDialogController::new();
    let _res = present_capturing(
        &mut controller,
        "Locale",
        DialogRequest {
            controls: vec![DialogControl {
                kind: "label".into(),
                name: "lbl".into(),
                label: "Hi".into(),
                ..Default::default()
            }],
            ..Default::default()
        },
        "",
        DialogShownOptions::default(),
    );

    let dialog_handle = cx
        .update(|cx| open_script_dialog_window(controller, Some(i18n.clone()), cx))
        .await
        .expect("script dialog window opens");

    let pl_buttons = cx.update(|cx| dialog_handle.view.read(cx).controller().buttons().to_vec());
    assert_eq!(pl_buttons, vec!["OK".to_owned(), "Anuluj".to_owned()]);

    i18n.update(cx, |entity, cx| {
        assert!(entity.set_language("en", cx));
    });
    cx.run_until_parked();

    let en_buttons = cx.update(|cx| dialog_handle.view.read(cx).controller().buttons().to_vec());
    assert_eq!(en_buttons, vec!["OK".to_owned(), "Cancel".to_owned()]);
}

#[test]
fn scroll_vertical_scrolls_and_clamps_tall_dialog_grid() {
    let controls: Vec<DialogControl> = (0..40)
        .map(|row| DialogControl {
            kind: "edit".into(),
            name: format!("r{row}"),
            y: row,
            ..Default::default()
        })
        .collect();
    let mut controller = ScriptDialogController::with_screen(Size::new(px(1280.0), px(420.0)));
    let _res = present_capturing(
        &mut controller,
        "Tall scroll",
        DialogRequest {
            controls,
            ..Default::default()
        },
        "",
        DialogShownOptions::default(),
    );
    assert!(controller.layout().content_height > controller.layout().viewport_height);
    assert_eq!(controller.layout().scroll_y, 0.0);

    let mut layout = controller.layout().clone();
    let max_y = layout.content_height - layout.viewport_height;
    layout.scroll_vertical(80.0);
    assert_eq!(layout.scroll_y, 80.0);
    layout.scroll_vertical(10_000.0);
    assert_eq!(layout.scroll_y, max_y);
    layout.scroll_vertical(-20_000.0);
    assert_eq!(layout.scroll_y, 0.0);
}
