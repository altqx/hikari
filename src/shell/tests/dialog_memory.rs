use std::collections::BTreeMap;

use hikari_shell::{
    DialogControl, DialogRequest, DialogResult, DialogValue, LastDialogAnswer, NamedDialogValues,
    cancel_answer, filled_by_name, initial_dialog_result, is_question, last_dialog_answer,
    replayed_answer, safe_prefill, same_dialog,
};

fn control(kind: &str, name: &str, x: i32, y: i32) -> DialogControl {
    DialogControl {
        kind: kind.to_owned(),
        name: name.to_owned(),
        x,
        y,
        ..DialogControl::default()
    }
}

fn gradient() -> DialogRequest {
    let mut label = control("label", "", 0, 0);
    label.label = "Tags:".to_owned();

    let mut tags = control("edit", "tags", 1, 0);
    tags.initial = DialogValue::Text("\\c\\3c\\alpha\\blur".to_owned());

    let mut accel = control("floatedit", "accel", 1, 1);
    accel.initial = DialogValue::Number(1.0);
    accel.number_min = 0.1;
    accel.number_max = 10.0;

    let mut bord = control("checkbox", "bord", 1, 2);
    bord.initial = DialogValue::Boolean(true);

    let mut mode = control("dropdown", "mode", 1, 3);
    mode.items = vec!["character".to_owned(), "line".to_owned()];
    mode.initial = DialogValue::Text("character".to_owned());

    let mut count = control("intedit", "count", 1, 4);
    count.initial = DialogValue::Integer(3);
    count.int_min = 1;
    count.int_max = 10;

    DialogRequest {
        controls: vec![label, tags, accel, bord, mode, count],
        buttons: vec!["Apply".to_owned(), "Cancel".to_owned()],
        button_ids: vec!["ok".to_owned(), "cancel".to_owned()],
    }
}

fn answered(request: &DialogRequest) -> DialogResult {
    let mut result = initial_dialog_result(request);
    result.pressed = 0;
    result.values[1] = DialogValue::Text("\\c\\3c\\blur".to_owned());
    result.values[2] = DialogValue::Number(1.6);
    result.values[3] = DialogValue::Boolean(false);
    result.values[4] = DialogValue::Text("line".to_owned());
    result.values[5] = DialogValue::Integer(7);
    result
}

// parity: DialogMemory.SameDialogIsTheSameControlsTextAndButtonsNotValues
#[test]
fn same_dialog_is_the_same_controls_text_and_buttons_not_values() {
    let last = gradient();
    let mut now = gradient();
    now.controls[1].initial = DialogValue::Text("\\bord".to_owned());
    now.controls[2].initial = DialogValue::Number(4.0);
    now.controls[3].initial = DialogValue::Boolean(false);
    assert!(same_dialog(&last, &now));

    let differs = |change: fn(&mut DialogRequest)| -> bool {
        let mut r = gradient();
        change(&mut r);
        !same_dialog(&last, &r)
    };
    assert!(differs(|r| r.controls[2].kind = "intedit".to_owned()));
    assert!(differs(|r| r.controls[2].name = "acceleration".to_owned()));
    assert!(differs(|r| r.controls[2].y = 5));
    assert!(differs(|r| r.controls[1].width = 3));
    assert!(differs(|r| r.controls[4].items.push("syllable".to_owned())));
    assert!(differs(|r| r
        .controls
        .push(control("checkbox", "clip", 1, 8))));
    assert!(differs(|r| r.controls.swap(2, 3)));
    assert!(differs(|r| r.buttons[0] = "Go".to_owned()));
    assert!(differs(|r| r.button_ids[1] = "close".to_owned()));
    assert!(differs(|r| r.buttons.push("Help".to_owned())));
    assert!(differs(|r| {
        r.controls[0].label = "From https://example.org/feed.json".to_owned();
    }));
    assert!(differs(|r| {
        r.controls[3].label = "Ignore the border".to_owned();
    }));
    assert!(differs(|r| r.controls[1].hint = "a new hint".to_owned()));
}

// parity: DialogMemory.AQuestionHasNothingToFillIn
#[test]
fn a_question_has_nothing_to_fill_in() {
    let mut trust = DialogRequest {
        controls: vec![control("label", "", 0, 0)],
        buttons: vec!["Cancel".to_owned(), "Trust this time".to_owned()],
        button_ids: Vec::new(),
    };
    assert!(is_question(&trust));
    assert!(is_question(&DialogRequest::default()));
    assert!(!is_question(&gradient()));
    trust.controls.push(control("checkbox", "always", 0, 1));
    assert!(!is_question(&trust));
}

// parity: DialogMemory.ReplaySendsTheRecordedAnswerAsTheControlsTakeIt
#[test]
fn replay_sends_the_recorded_answer_as_the_controls_take_it() {
    let r = gradient();
    let recorded = answered(&r);
    let mut now = gradient();
    now.controls[1].initial = DialogValue::Text("\\bord".to_owned());
    let replay = replayed_answer(&now, &recorded);
    assert_eq!(replay.pressed, 0);
    assert_eq!(replay.values, recorded.values);

    now.controls[5].int_max = 5;
    now.controls[2].number_max = 1.5;
    let clamped = replayed_answer(&now, &recorded);
    assert_eq!(clamped.values[5], DialogValue::Integer(5));
    assert_eq!(clamped.values[2], DialogValue::Number(1.5));
}

// parity: DialogMemory.CancelIsNoButtonTheDefaultCancelOrACancelId
#[test]
fn cancel_is_no_button_the_default_cancel_or_a_cancel_id() {
    let r = gradient();
    assert!(cancel_answer(&r, -1));
    assert!(!cancel_answer(&r, 0));
    assert!(cancel_answer(&r, 1));

    let mut pair = r.clone();
    pair.buttons.clear();
    pair.button_ids.clear();
    assert!(!cancel_answer(&pair, 0));
    assert!(cancel_answer(&pair, 1));

    let mut no_ids = r;
    no_ids.button_ids = vec![String::new(), String::new()];
    assert!(!cancel_answer(&no_ids, 1));
}

// parity: DialogMemory.FillByNameSkipsWhatAControlDoesNotTake
#[test]
fn fill_by_name_skips_what_a_control_does_not_take() {
    let r = gradient();
    let values: NamedDialogValues = BTreeMap::from([
        ("tags".to_owned(), DialogValue::Text("\\fs".to_owned())),
        ("accel".to_owned(), DialogValue::Number(99.0)),
        ("bord".to_owned(), DialogValue::Text("yes".to_owned())),
        ("mode".to_owned(), DialogValue::Text("syllable".to_owned())),
        ("count".to_owned(), DialogValue::Number(4.0)),
        ("gone".to_owned(), DialogValue::Boolean(true)),
    ]);
    let filled = filled_by_name(&r, initial_dialog_result(&r), &values);
    assert_eq!(filled.values[1], DialogValue::Text("\\fs".to_owned()));
    assert_eq!(filled.values[2], DialogValue::Number(10.0));
    assert_eq!(filled.values[3], DialogValue::Boolean(true));
    assert_eq!(filled.values[4], DialogValue::Text("character".to_owned()));
    assert_eq!(filled.values[5], DialogValue::Integer(4));

    let fractional = BTreeMap::from([("count".to_owned(), DialogValue::Number(4.5))]);
    assert_eq!(
        filled_by_name(&r, initial_dialog_result(&r), &fractional).values[5],
        DialogValue::Integer(3)
    );
}

// parity: DialogMemory.SafePrefillKeepsAValueTheScriptWorkedOut
#[test]
fn safe_prefill_keeps_a_value_the_script_worked_out() {
    let r = gradient();
    let last = last_dialog_answer(&r, &answered(&r));
    assert_eq!(last.pressed, 0);
    assert!(!last.initial.contains_key(""));

    assert_eq!(safe_prefill(&r, &last).values, answered(&r).values);

    let mut now = gradient();
    now.controls[1].initial = DialogValue::Text("\\1c".to_owned());
    now.controls[5].initial = DialogValue::Integer(2);
    let mut clip = control("checkbox", "clip", 1, 8);
    clip.initial = DialogValue::Boolean(true);
    now.controls.push(clip);

    let shown = safe_prefill(&now, &last);
    assert_eq!(shown.values[1], DialogValue::Text("\\1c".to_owned()));
    assert_eq!(shown.values[2], DialogValue::Number(1.6));
    assert_eq!(shown.values[3], DialogValue::Boolean(false));
    assert_eq!(shown.values[4], DialogValue::Text("line".to_owned()));
    assert_eq!(shown.values[5], DialogValue::Integer(2));
    assert_eq!(shown.values[6], DialogValue::Boolean(true));

    assert_eq!(
        safe_prefill(&r, &LastDialogAnswer::default()).values,
        initial_dialog_result(&r).values
    );
}
