#![forbid(unsafe_code)]

use std::collections::BTreeSet;

use gpui::{
    App, AppContext as _, ClipboardItem, Entity, EntityInputHandler as _, TestAppContext,
    VisualTestContext,
};
use hikari_ass::load_ass;
use hikari_document::{InvalidCommitPolicy, Selection, SubtitleDocument};
use hikari_editor::{
    EditorFocusField, EditorPanel, INSPECTOR_CONTROL_HEIGHT, InspectorSlot, InspectorStep,
    TextMenuAction, alignment_cell_grid, bind_ass_input_keys, field_label_text,
    inspector_label_font_pt, register_editor_panel,
};
use hikari_editor_core::{MarginSlot, TagButtonType, TimeCtrlForm, TimeFieldForm, TimeFieldRole};
use hikari_seams::{ServiceRegistry, Timecodes};
use hikari_settings::{Defaults, WindowId, ids};
use hikari_shell::{
    EditorFocusEntity, EditorFocusHandle, I18nEntity, I18nHandle, InlineOverlayHandle,
    InlineOverlayHost, MediaSessionEntity, MediaSessionHandle, ServiceRegistryGlobal,
    SettingsEntity, SettingsHandle, SharedSessionEntity, SharedSessionHandle, WorkspaceEntity,
    WorkspaceHandle, install_shell_globals,
};
use hikari_subtitle::{
    DocumentParts, DocumentTime, FrameRate, Line, LineId, Provenance, Record, Section, SectionKind,
    Sections, SharedLine, SubtitleFormat, TextEncoding, TimeField,
};

const STYLED_HEADER: &str = "\
[Script Info]
ScriptType: v4.00+

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1
Style: Sign,Arial,24,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,8,10,10,10,1
Style: Alpha,Arial,18,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
";

const TRANSLATION_ASS: &str = "\
[Script Info]
ScriptType: v4.00+
TLMode: Yes
TLMode Style: O

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1
Style: O,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,O,,0,0,0,,orig one
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,trans one
";

fn styled_script(events: &str) -> String {
    format!("{STYLED_HEADER}{events}")
}

fn install_globals(cx: &mut App) {
    install_shell_globals(cx);
    bind_ass_input_keys(cx);
    register_editor_panel(cx);
    cx.set_global(ServiceRegistryGlobal::new(ServiceRegistry::new()));
    let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
    cx.set_global(SettingsHandle(settings.clone()));
    let i18n = cx.new(|cx| {
        let mut entity = I18nEntity::bundled();
        entity.bind_settings(&settings, WindowId(0), cx);
        entity
    });
    cx.set_global(I18nHandle(i18n));
    let workspace = cx.new(|_| WorkspaceEntity::new());
    cx.set_global(WorkspaceHandle(workspace.clone()));
    let shared = cx.new(|cx| {
        let mut entity = SharedSessionEntity::new();
        entity.bind_workspace(&workspace, cx);
        entity
    });
    cx.set_global(SharedSessionHandle(shared));
    let media = cx.new(|_| MediaSessionEntity::new());
    cx.set_global(MediaSessionHandle(media));
    let focus = cx.new(|_| EditorFocusEntity::new());
    cx.set_global(EditorFocusHandle(focus));
    let overlay = cx.new(|_| InlineOverlayHost::new());
    cx.set_global(InlineOverlayHandle(overlay));
}

fn build_panel(cx: &mut TestAppContext) -> (Entity<EditorPanel>, &mut VisualTestContext) {
    cx.update(install_globals);
    cx.add_window_view(|window, cx| {
        let i18n = cx.global::<I18nHandle>().0.clone();
        EditorPanel::new(i18n, window, cx)
    })
}

fn open_ass(vcx: &mut VisualTestContext, script: &str, row: usize) {
    vcx.update(|_, cx| {
        let loaded = load_ass(script.as_bytes());
        let doc = SubtitleDocument::new(loaded.document);
        let ws = cx.global::<WorkspaceHandle>().0.clone();
        let doc_id = ws.update(cx, |w, cx| w.create_unsaved(doc, cx));
        if let Some(session_entity) = ws.read(cx).session_entity(doc_id) {
            let target = session_entity
                .read(cx)
                .document()
                .lines()
                .nth(row)
                .map(|l| l.id);
            if let Some(id) = target {
                session_entity.update(cx, |s, cx| {
                    s.set_selection(Selection::single(id), cx);
                });
            }
        }
    });
    vcx.run_until_parked();
}

fn open_non_ass(
    vcx: &mut VisualTestContext,
    format: SubtitleFormat,
    frame_rate: Option<FrameRate>,
    lines: Vec<Line>,
) {
    vcx.update(|_, cx| {
        let mut records = Vec::with_capacity(lines.len());
        for (i, mut line) in lines.into_iter().enumerate() {
            line.id = LineId((i + 1) as u64);
            records.push(Record::Line(SharedLine::from(line)));
        }
        let next_line_id = (records.len() + 1) as u64;
        let mut parts = DocumentParts {
            source: std::sync::Arc::from(Vec::new()),
            encoding: TextEncoding::Utf8,
            format,
            sections: Sections::default(),
            extradata: Vec::new(),
            next_line_id,
            frame_rate,
        };
        parts.sections.push(Section {
            kind: SectionKind::Events,
            header: b"[Events]".to_vec(),
            header_span: None,
            records: records.into(),
        });
        let doc = SubtitleDocument::new(parts);
        let ws = cx.global::<WorkspaceHandle>().0.clone();
        let doc_id = ws.update(cx, |w, cx| w.create_unsaved(doc, cx));
        if let Some(session_entity) = ws.read(cx).session_entity(doc_id) {
            let first = session_entity
                .read(cx)
                .document()
                .lines()
                .next()
                .map(|l| l.id);
            if let Some(id) = first {
                session_entity.update(cx, |s, cx| {
                    s.set_selection(Selection::single(id), cx);
                });
            }
        }
    });
    vcx.run_until_parked();
}

fn make_timed_line(start_ms: i64, end_ms: i64, text: &str) -> Line {
    Line {
        start: TimeField {
            lexeme: Vec::new(),
            value: DocumentTime::from_microseconds(start_ms * 1000),
        },
        end: TimeField {
            lexeme: Vec::new(),
            value: DocumentTime::from_microseconds(end_ms * 1000),
        },
        text: text.as_bytes().to_vec(),
        ..Line::default()
    }
}

fn make_frame_line(start_frame: i64, end_frame: i64, text: &str) -> Line {
    Line {
        start_frame: Some(start_frame),
        end_frame: Some(end_frame),
        text: text.as_bytes().to_vec(),
        ..Line::default()
    }
}

fn set_bool_setting(vcx: &mut VisualTestContext, id: &str, value: bool) {
    vcx.update(|_, cx| {
        let settings = cx.global::<SettingsHandle>().0.clone();
        settings.update(cx, |s, cx| {
            let _ = s.set(id, value, cx);
        });
    });
    vcx.run_until_parked();
}

fn set_int_setting(vcx: &mut VisualTestContext, id: &str, value: i64) {
    vcx.update(|_, cx| {
        let settings = cx.global::<SettingsHandle>().0.clone();
        settings.update(cx, |s, cx| {
            let _ = s.set(id, value, cx);
        });
    });
    vcx.run_until_parked();
}

fn reset_setting(vcx: &mut VisualTestContext, id: &str) {
    vcx.update(|_, cx| {
        let settings = cx.global::<SettingsHandle>().0.clone();
        settings.update(cx, |s, cx| s.reset(id, cx));
    });
    vcx.run_until_parked();
}

fn active_session(cx: &App) -> Entity<hikari_shell::DocumentSessionEntity> {
    cx.global::<WorkspaceHandle>()
        .0
        .read(cx)
        .active_session_entity()
        .expect("active session")
}

// parity: ShellTest::lineFieldsRoundTripThroughTheDraft
#[gpui::test]
fn line_fields_round_trip_through_the_draft(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(
        vcx,
        &styled_script(
            "Dialogue: 1,0:00:01.00,0:00:02.50,Sign,Ann,0,0,0,Banner;0,first\n\
             Dialogue: 0,0:00:03.00,0:00:04.00,Default,Bob,0,0,0,,second\n",
        ),
        0,
    );

    let steps = vcx.update(|_, cx| {
        let p = panel.read(cx);
        assert_eq!(p.original_input().read(cx).content(), "first");
        assert_eq!(p.number_field(0).text, "1");
        assert_eq!(p.time_field(TimeFieldRole::Duration).text, "0:00:01.50");
        assert!(!p.state().comment());
        assert_eq!(p.state().style_names(), &["Alpha", "Default", "Sign"]);
        assert_eq!(p.state().style(), "Sign");
        assert_eq!(p.actor_edit_text(), "Ann");
        assert_eq!(p.effect_edit_text(), "Banner;0");
        assert_eq!(p.state().actors(), &["Ann", "Bob"]);
        assert_eq!(p.state().effects(), &["Banner;0"]);
        active_session(cx).read(cx).session().history_size()
    });

    vcx.update(|_, cx| {
        panel.update(cx, |p, cx| {
            p.type_into_number_field(0, "4", cx);
            p.type_into_number_field(1, "12", cx);
        });
        let session = active_session(cx);
        let s = session.read(cx).session();
        let line0 = s.document().lines().next().unwrap();
        assert_eq!(line0.layer.value, 1);
        assert!(s.draft_line().is_some());

        panel.update(cx, |p, cx| {
            p.commit_from_field(false, cx);
        });
    });
    vcx.run_until_parked();

    vcx.update(|window, cx| {
        let session = active_session(cx);
        let s = session.read(cx).session();
        let line0 = s.document().lines().next().unwrap();
        assert_eq!(line0.layer.value, 4);
        assert_eq!(line0.margin_left.value, 12);
        assert_eq!(s.history_size(), steps + 1);
        assert_eq!(panel.read(cx).original_input().read(cx).content(), "second");

        assert!(panel.update(cx, |p, cx| p.undo_in_editor(window, cx)));
    });
    vcx.run_until_parked();

    vcx.update(|_, cx| {
        let session = active_session(cx);
        let line0 = session.read(cx).document().lines().next().unwrap();
        assert_eq!(line0.layer.value, 1);
        assert_eq!(line0.margin_left.value, 0);

        panel.update(cx, |p, cx| {
            p.next_line(1, cx);
            p.set_actor_edit_text("Cy,", cx);
        });
        assert_eq!(panel.read(cx).state().actor(), "Cy");
        let line1 = session.read(cx).document().lines().nth(1).unwrap();
        assert_eq!(line1.actor.as_slice(), b"Bob");

        panel.update(cx, |p, cx| {
            p.commit_from_field(false, cx);
        });
    });
    vcx.run_until_parked();

    vcx.update(|_, cx| {
        let session = active_session(cx);
        let line1 = session.read(cx).document().lines().nth(1).unwrap();
        assert_eq!(line1.actor.as_slice(), b"Cy");
        assert_eq!(panel.read(cx).state().actors(), &["Ann", "Cy"]);

        let first_id = session.read(cx).document().lines().next().unwrap().id;
        session.update(cx, |s, cx| {
            s.set_selection(Selection::single(first_id), cx);
        });
    });
    vcx.run_until_parked();

    vcx.update(|window, cx| {
        let session = active_session(cx);
        assert_eq!(panel.read(cx).original_input().read(cx).content(), "first");
        let before_comment = session.read(cx).session().history_size();
        panel.update(cx, |p, cx| {
            p.toggle_comment(cx);
        });
        let s = session.read(cx).session();
        assert!(s.document().lines().next().unwrap().comment);
        assert_eq!(s.history_size(), before_comment + 1);
        assert!(panel.read(cx).state().comment());
        assert_eq!(panel.read(cx).state().chars_text(), "");
        assert_eq!(panel.read(cx).state().cps_text(), "");

        assert!(panel.update(cx, |p, cx| p.undo_in_editor(window, cx)));
        assert!(!panel.read(cx).state().comment());

        panel.update(cx, |p, cx| {
            assert!(p.choose_style("Alpha", cx));
            assert!(p.choose_effect("Banner;0", cx));
        });
        let line0 = session.read(cx).document().lines().next().unwrap();
        assert_eq!(line0.style.as_slice(), b"Alpha");
        assert_eq!(panel.read(cx).state().style(), "Alpha");
        assert_eq!(line0.effect.as_slice(), b"Banner;0");
    });
}

// parity: ShellTest::lineFieldsWaitBehindAnInvalidTime
#[gpui::test]
fn line_fields_wait_behind_an_invalid_time(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(
        vcx,
        &styled_script(
            "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,first\n\
             Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,second\n",
        ),
        0,
    );

    vcx.update(|_, cx| {
        panel.update(cx, |p, cx| {
            p.type_into_number_field(0, "2", cx);
            p.time_field_mut(TimeFieldRole::End).select_all();
            p.type_into_time_field(TimeFieldRole::End, "0:00:00.50", cx);
            assert!(!p.commit_from_field(true, cx));
        });
        assert_eq!(
            panel.read(cx).editor_problem_text(cx),
            "End time is before start time."
        );
        let session = active_session(cx);
        assert_eq!(
            session
                .read(cx)
                .document()
                .lines()
                .next()
                .unwrap()
                .layer
                .value,
            0
        );
        assert!(session.read(cx).draft_line().is_some());

        session.update(cx, |s, _| {
            s.set_invalid_commit_policy(InvalidCommitPolicy::Legacy);
        });
        assert!(panel.update(cx, |p, cx| p.commit(false, cx)));
        let line0 = session.read(cx).document().lines().next().unwrap();
        assert_eq!(line0.layer.value, 2);
        assert_eq!(line0.end.value.microseconds(), 500_000);
    });
}

// parity: ShellTest::enterInTheTimeFieldsFollowsTheOption
#[gpui::test]
fn enter_in_the_time_fields_follows_the_option(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(
        vcx,
        &styled_script(
            "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,first\n\
             Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,second\n\
             Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,third\n",
        ),
        0,
    );
    set_bool_setting(vcx, ids::EDITOR_DONT_GO_TO_NEXT_LINE_ON_TIMES_EDIT, true);

    let (first, second, third) = vcx.update(|_, cx| {
        let s = active_session(cx);
        let ids: Vec<LineId> = s.read(cx).document().lines().map(|l| l.id).collect();
        (ids[0], ids[1], ids[2])
    });

    vcx.update(|_, cx| {
        panel.update(cx, |p, cx| {
            p.time_field_mut(TimeFieldRole::Start).select_all();
            p.type_into_time_field(TimeFieldRole::Start, "0:00:01.50", cx);
            p.commit_from_field(true, cx);
        });
        let s = active_session(cx);
        assert_eq!(
            s.read(cx)
                .document()
                .lines()
                .next()
                .unwrap()
                .start
                .value
                .microseconds(),
            1_500_000
        );
        assert_eq!(s.read(cx).selection().active, Some(first));

        panel.update(cx, |p, cx| {
            p.type_into_number_field(3, "5", cx);
            p.apply_changes(cx);
        });
        assert_eq!(
            s.read(cx)
                .document()
                .lines()
                .next()
                .unwrap()
                .margin_vertical
                .value,
            5
        );
        assert_eq!(s.read(cx).selection().active, Some(first));

        panel.update(cx, |p, cx| {
            p.type_into_number_field(0, "3", cx);
            p.commit_from_field(false, cx);
        });
        assert_eq!(s.read(cx).document().lines().next().unwrap().layer.value, 3);
        assert_eq!(s.read(cx).selection().active, Some(second));
    });

    set_bool_setting(vcx, ids::EDITOR_DONT_GO_TO_NEXT_LINE_ON_TIMES_EDIT, false);
    vcx.update(|_, cx| {
        panel.update(cx, |p, cx| {
            p.time_field_mut(TimeFieldRole::End).select_all();
            p.type_into_time_field(TimeFieldRole::End, "0:00:04.50", cx);
            p.commit_from_field(true, cx);
        });
        let s = active_session(cx);
        assert_eq!(
            s.read(cx)
                .document()
                .lines()
                .nth(1)
                .unwrap()
                .end
                .value
                .microseconds(),
            4_500_000
        );
        assert_eq!(s.read(cx).selection().active, Some(third));
    });
}

// parity: ShellTest::timesPastTheFieldCapStayUntilEdited
#[gpui::test]
fn times_past_the_field_cap_stay_until_edited(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(
        vcx,
        &styled_script("Dialogue: 0,123:00:00.00,124:00:00.00,Default,,0,0,0,,first\n"),
        0,
    );
    set_bool_setting(vcx, ids::EDITOR_DONT_GO_TO_NEXT_LINE_ON_TIMES_EDIT, true);

    vcx.update(|_, cx| {
        assert_eq!(
            panel.read(cx).time_field(TimeFieldRole::Start).text,
            "99:59:59.99"
        );
        assert_eq!(
            panel.read(cx).time_field(TimeFieldRole::End).text,
            "99:59:59.99"
        );

        panel.update(cx, |p, cx| {
            p.focus_field(EditorFocusField::Start, None, cx);
            p.commit_from_field(true, cx);
            p.focus_field(EditorFocusField::End, None, cx);
            p.commit_from_field(true, cx);
            p.type_into_number_field(0, "3", cx);
            p.commit_from_field(false, cx);
        });

        let s = active_session(cx);
        let line = s.read(cx).document().lines().next().unwrap();
        assert_eq!(line.layer.value, 3);
        assert_eq!(line.start.value.microseconds(), 442_800_000_000);
        assert_eq!(line.end.value.microseconds(), 446_400_000_000);
    });
}

// parity: ShellTest::durationMovesTheEndWhateverLiveEditing
#[gpui::test]
fn duration_moves_the_end_whatever_live_editing(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(
        vcx,
        &styled_script("Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,first\n"),
        0,
    );
    set_bool_setting(vcx, ids::EDITOR_DONT_GO_TO_NEXT_LINE_ON_TIMES_EDIT, true);

    vcx.update(|_, cx| {
        panel.update(cx, |p, cx| {
            p.time_field_mut(TimeFieldRole::Duration).select_all();
            p.type_into_time_field(TimeFieldRole::Duration, "0:00:03.25", cx);
        });
        assert_eq!(
            panel.read(cx).time_field(TimeFieldRole::End).text,
            "0:00:04.25"
        );
        let s = active_session(cx);
        assert_eq!(
            s.read(cx)
                .document()
                .lines()
                .next()
                .unwrap()
                .end
                .value
                .microseconds(),
            2_000_000
        );
        panel.update(cx, |p, cx| {
            p.commit_from_field(true, cx);
        });
        assert_eq!(
            s.read(cx)
                .document()
                .lines()
                .next()
                .unwrap()
                .end
                .value
                .microseconds(),
            4_250_000
        );
        assert_eq!(
            panel.read(cx).time_field(TimeFieldRole::End).text,
            "0:00:04.25"
        );
    });

    set_bool_setting(vcx, ids::VIDEO_DISABLE_LIVE_EDITING, true);
    vcx.update(|_, cx| {
        panel.update(cx, |p, cx| {
            p.time_field_mut(TimeFieldRole::Duration).select_all();
            p.type_into_time_field(TimeFieldRole::Duration, "0:00:01.00", cx);
        });
        assert_eq!(
            panel.read(cx).time_field(TimeFieldRole::End).text,
            "0:00:04.25"
        );
        let s = active_session(cx);
        assert!(s.read(cx).draft_line().is_none());

        panel.update(cx, |p, cx| {
            p.commit_from_field(true, cx);
        });
        assert_eq!(
            s.read(cx)
                .document()
                .lines()
                .next()
                .unwrap()
                .end
                .value
                .microseconds(),
            2_000_000
        );
        assert_eq!(
            panel.read(cx).time_field(TimeFieldRole::End).text,
            "0:00:02.00"
        );
        assert_eq!(
            panel.read(cx).time_field(TimeFieldRole::Duration).text,
            "0:00:01.00"
        );

        panel.update(cx, |p, cx| {
            p.time_field_mut(TimeFieldRole::Start).select_all();
            p.type_into_time_field(TimeFieldRole::Start, "0:00:01.50", cx);
            p.time_field_mut(TimeFieldRole::Duration).select_all();
            p.type_into_time_field(TimeFieldRole::Duration, "0:00:02.00", cx);
            p.blur_editor_fields(cx);
        });
        let draft = s.read(cx).draft_record().expect("draft record");
        assert_eq!(draft.start.value.microseconds(), 1_500_000);
        assert_eq!(draft.end.value.microseconds(), 3_500_000);
        assert_eq!(
            panel.read(cx).time_field(TimeFieldRole::End).text,
            "0:00:03.50"
        );
        assert_eq!(
            s.read(cx)
                .document()
                .lines()
                .next()
                .unwrap()
                .end
                .value
                .microseconds(),
            2_000_000
        );
        assert!(panel.update(cx, |p, cx| p.commit(false, cx)));
        let line0 = s.read(cx).document().lines().next().unwrap();
        assert_eq!(line0.start.value.microseconds(), 1_500_000);
        assert_eq!(line0.end.value.microseconds(), 3_500_000);
    });
}

// parity: ShellTest::timeFieldsApplyAsTheyAreTyped
#[gpui::test]
fn time_fields_apply_as_they_are_typed(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(
        vcx,
        &styled_script(
            "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,first\\Nfirst\\Nfirst\n\
             Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,second\n",
        ),
        0,
    );

    vcx.update(|_, cx| {
        assert_eq!(panel.read(cx).state().cps_text(), "15/15");
        panel.update(cx, |p, cx| {
            p.time_field_mut(TimeFieldRole::Start).select_all();
            p.type_into_time_field(TimeFieldRole::Start, "0:00:01.50", cx);
        });
        let p = panel.read(cx);
        assert_eq!(p.focused_field(), EditorFocusField::Start);
        assert_eq!(p.time_field(TimeFieldRole::Start).text, "0:00:01.50");
        assert_eq!(p.time_field(TimeFieldRole::Duration).text, "0:00:00.50");
        assert_eq!(p.state().cps_text(), "30/15");
        let s = active_session(cx);
        assert_eq!(
            s.read(cx)
                .draft_record()
                .unwrap()
                .start
                .value
                .microseconds(),
            1_500_000
        );
        assert_eq!(
            s.read(cx)
                .document()
                .lines()
                .next()
                .unwrap()
                .start
                .value
                .microseconds(),
            1_000_000
        );
        assert!(!p.state().start_warning());

        panel.update(cx, |p, cx| {
            p.time_field_mut(TimeFieldRole::End).select_all();
            p.type_into_time_field(TimeFieldRole::End, "0:00:01.20", cx);
        });
        assert!(panel.read(cx).state().end_warning());
        assert!(!panel.read(cx).state().start_warning());
        assert!(panel.read(cx).field_is_warning(EditorFocusField::End));
        assert_eq!(
            panel.read(cx).time_field(TimeFieldRole::Duration).text,
            "0:00:00.00"
        );

        panel.update(cx, |p, cx| {
            p.time_field_mut(TimeFieldRole::End).select_all();
            p.type_into_time_field(TimeFieldRole::End, "0:00:03.00", cx);
        });
        assert!(!panel.read(cx).state().end_warning());
        assert_eq!(
            panel.read(cx).time_field(TimeFieldRole::Duration).text,
            "0:00:01.50"
        );

        panel.update(cx, |p, cx| {
            p.time_field_mut(TimeFieldRole::Start).select_all();
            p.type_into_time_field(TimeFieldRole::Start, "0:00:04.00", cx);
        });
        assert!(panel.read(cx).state().start_warning());
        panel.update(cx, |p, cx| {
            p.commit(false, cx);
        });
        assert!(!panel.read(cx).state().start_warning());
        panel.update(cx, |p, cx| p.discard(cx));

        panel.update(cx, |p, cx| {
            p.time_field_mut(TimeFieldRole::End).select_all();
            p.type_into_time_field(TimeFieldRole::End, "0:00:00.50", cx);
        });
        assert!(panel.read(cx).state().end_warning());
        panel.update(cx, |p, cx| {
            p.time_field_mut(TimeFieldRole::End).select_all();
            p.type_into_time_field(TimeFieldRole::End, "0:00:03.00", cx);
        });
        assert!(panel.read(cx).state().end_warning());
        panel.update(cx, |p, cx| {
            p.commit(false, cx);
            p.next_line(1, cx);
        });
        assert_eq!(panel.read(cx).original_input().read(cx).content(), "second");
        assert!(!panel.read(cx).state().end_warning());
        assert_eq!(
            s.read(cx)
                .document()
                .lines()
                .next()
                .unwrap()
                .end
                .value
                .microseconds(),
            3_000_000
        );
    });

    set_bool_setting(vcx, ids::VIDEO_DISABLE_LIVE_EDITING, true);
    vcx.update(|_, cx| {
        panel.update(cx, |p, cx| {
            p.time_field_mut(TimeFieldRole::Start).select_all();
            p.type_into_time_field(TimeFieldRole::Start, "0:00:03.50", cx);
        });
        assert_eq!(
            panel.read(cx).time_field(TimeFieldRole::Duration).text,
            "0:00:01.00"
        );
        assert!(active_session(cx).read(cx).draft_line().is_none());
        panel.update(cx, |p, cx| {
            p.time_field_mut(TimeFieldRole::End).select_all();
            p.type_into_time_field(TimeFieldRole::End, "0:00:01.00", cx);
        });
        assert!(!panel.read(cx).state().end_warning());
    });
}

// parity: ShellTest::timeFieldsFollowTheMouse
#[gpui::test]
fn time_fields_follow_the_mouse(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(
        vcx,
        &styled_script("Dialogue: 0,0:00:01.00,0:00:05.00,Default,,0,0,0,,first\n"),
        0,
    );

    vcx.update(|_, cx| {
        panel.update(cx, |p, cx| {
            p.right_press_time_field(TimeFieldRole::Start, 6, 100, 100, cx);
        });
        assert_eq!(panel.read(cx).focused_field(), EditorFocusField::Start);
        assert_eq!(
            panel
                .read(cx)
                .time_field(TimeFieldRole::Start)
                .cursor_utf16(),
            6
        );

        panel.update(cx, |p, cx| {
            p.right_move_time_field(TimeFieldRole::Start, 100, 93, cx);
        });
        assert_eq!(
            panel.read(cx).time_field(TimeFieldRole::Start).text,
            "0:00:01.00"
        );

        panel.update(cx, |p, cx| {
            p.right_move_time_field(TimeFieldRole::Start, 100, 92, cx);
        });
        assert_eq!(
            panel.read(cx).time_field(TimeFieldRole::Start).text,
            "0:00:02.00"
        );
        assert_eq!(
            panel
                .read(cx)
                .time_field(TimeFieldRole::Start)
                .cursor_utf16(),
            6
        );

        panel.update(cx, |p, cx| {
            p.right_move_time_field(TimeFieldRole::Start, 100, 84, cx);
        });
        assert_eq!(
            panel.read(cx).time_field(TimeFieldRole::Start).text,
            "0:00:03.00"
        );

        panel.update(cx, |p, cx| {
            p.right_move_time_field(TimeFieldRole::Start, 100, 92, cx);
        });
        assert_eq!(
            panel.read(cx).time_field(TimeFieldRole::Start).text,
            "0:00:02.00"
        );

        panel.update(cx, |p, cx| {
            p.right_move_time_field(TimeFieldRole::Start, 110, 92, cx);
        });
        assert_eq!(
            panel.read(cx).time_field(TimeFieldRole::Start).text,
            "0:00:12.00"
        );
        assert_eq!(
            panel.read(cx).editor_problem_text(cx),
            "End time is before start time."
        );

        panel.update(cx, |p, cx| {
            p.right_move_time_field(TimeFieldRole::Start, 98, 92, cx);
        });
        assert_eq!(
            panel.read(cx).time_field(TimeFieldRole::Start).text,
            "0:00:02.00"
        );
        assert_eq!(
            active_session(cx)
                .read(cx)
                .draft_record()
                .unwrap()
                .start
                .value
                .microseconds(),
            2_000_000
        );
        assert!(panel.read(cx).editor_problem_text(cx).is_empty());

        let opened = panel.update(cx, |p, cx| {
            p.right_release_time_field(TimeFieldRole::Start, cx)
        });
        assert!(!opened);
        assert!(!panel.read(cx).context_menu().open);

        panel.update(cx, |p, cx| {
            p.right_move_time_field(TimeFieldRole::Start, 100, 60, cx);
        });
        assert_eq!(
            panel.read(cx).time_field(TimeFieldRole::Start).text,
            "0:00:02.00"
        );

        let opened_click = panel.update(cx, |p, cx| {
            p.right_press_time_field(TimeFieldRole::Start, 6, 100, 100, cx);
            p.right_release_time_field(TimeFieldRole::Start, cx)
        });
        assert!(opened_click);
        assert!(panel.read(cx).context_menu().open);
        assert_eq!(
            panel.read(cx).time_field(TimeFieldRole::Start).text,
            "0:00:02.00"
        );
        panel.update(cx, |p, cx| p.close_context_menu(cx));

        panel.update(cx, |p, cx| {
            p.focus_field(EditorFocusField::Start, None, cx);
            p.open_field_context_menu(cx);
        });
        assert!(panel.read(cx).context_menu().open);
        panel.update(cx, |p, cx| p.close_context_menu(cx));
    });
}

// parity: ShellTest::frameNumberFieldsTakeTheWheel
#[gpui::test]
fn frame_number_fields_take_the_wheel(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_non_ass(
        vcx,
        SubtitleFormat::MicroDvd,
        None,
        vec![
            make_frame_line(25, 50, "first"),
            make_frame_line(0, 10, "second"),
        ],
    );

    vcx.update(|_, cx| {
        assert_eq!(panel.read(cx).time_field(TimeFieldRole::Start).text, "25");
        assert_eq!(
            panel.read(cx).time_field(TimeFieldRole::Start).form,
            TimeFieldForm::Number
        );
        assert_eq!(
            panel.read(cx).time_field(TimeFieldRole::Start).mouse_form,
            TimeCtrlForm::MicroDvd
        );

        panel.update(cx, |p, cx| {
            p.wheel_time_field(TimeFieldRole::Start, 1, 1, cx);
        });
        assert_eq!(panel.read(cx).time_field(TimeFieldRole::Start).text, "26");
        assert!(panel.read(cx).state().time_modified(TimeFieldRole::Start));
        let s = active_session(cx);
        assert!(s.read(cx).draft_line().is_none());
        assert_eq!(
            s.read(cx).document().lines().next().unwrap().start_frame,
            Some(25)
        );

        panel.update(cx, |p, cx| {
            p.right_press_time_field(TimeFieldRole::Start, 1, 50, 50, cx);
            p.right_move_time_field(TimeFieldRole::Start, 50, 42, cx);
        });
        assert_eq!(panel.read(cx).time_field(TimeFieldRole::Start).text, "27");
        assert!(!panel.read(cx).state().time_modified(TimeFieldRole::Start));
        assert_eq!(s.read(cx).draft_record().unwrap().start_frame, Some(27));

        panel.update(cx, |p, cx| {
            p.right_move_time_field(TimeFieldRole::Start, 50, 34, cx);
            p.right_move_time_field(TimeFieldRole::Start, 40, 34, cx);
            p.right_release_time_field(TimeFieldRole::Start, cx);
        });
        assert_eq!(panel.read(cx).time_field(TimeFieldRole::Start).text, "18");
        assert_eq!(s.read(cx).draft_record().unwrap().start_frame, Some(18));
        assert!(panel.update(cx, |p, cx| p.commit(false, cx)));
        assert_eq!(
            s.read(cx).document().lines().next().unwrap().start_frame,
            Some(18)
        );

        panel.update(cx, |p, cx| {
            p.focus_field(EditorFocusField::LineText, None, cx);
            p.next_line(1, cx);
        });
        assert_eq!(panel.read(cx).time_field(TimeFieldRole::Start).text, "0");
        panel.update(cx, |p, cx| {
            p.wheel_time_field(TimeFieldRole::Start, 0, -1, cx);
        });
        assert_eq!(panel.read(cx).time_field(TimeFieldRole::Start).text, "0");
        assert!(!panel.read(cx).state().time_modified(TimeFieldRole::Start));

        panel.update(cx, |p, cx| {
            p.wheel_time_field(TimeFieldRole::Start, 0, 1, cx);
        });
        assert_eq!(panel.read(cx).time_field(TimeFieldRole::Start).text, "1");
        panel.update(cx, |p, cx| {
            p.wheel_time_field(TimeFieldRole::Start, 0, -1, cx);
            p.discard(cx);
        });
        assert!(!panel.read(cx).state().time_modified(TimeFieldRole::Start));

        panel.update(cx, |p, cx| {
            p.right_press_time_field(TimeFieldRole::Start, 0, 50, 50, cx);
            p.right_move_time_field(TimeFieldRole::Start, 50, 58, cx);
        });
        assert_eq!(panel.read(cx).time_field(TimeFieldRole::Start).text, "0");
        assert!(s.read(cx).draft_line().is_none());
        panel.update(cx, |p, cx| {
            p.right_move_time_field(TimeFieldRole::Start, 50, 50, cx);
            p.right_release_time_field(TimeFieldRole::Start, cx);
        });
        assert_eq!(panel.read(cx).time_field(TimeFieldRole::Start).text, "1");
        assert_eq!(s.read(cx).draft_record().unwrap().start_frame, Some(1));
        panel.update(cx, |p, cx| p.discard(cx));
        assert_eq!(panel.read(cx).time_field(TimeFieldRole::Start).text, "0");
    });
}

// parity: ShellTest::mpl2FieldsTakeTheMouse
#[gpui::test]
fn mpl2_fields_take_the_mouse(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_non_ass(
        vcx,
        SubtitleFormat::Mpl2,
        None,
        vec![make_timed_line(1200, 2500, "first")],
    );

    vcx.update(|_, cx| {
        assert_eq!(panel.read(cx).time_field(TimeFieldRole::Start).text, "12");
        assert_eq!(
            panel.read(cx).time_field(TimeFieldRole::Start).mouse_form,
            TimeCtrlForm::Mpl2
        );

        panel.update(cx, |p, cx| {
            p.wheel_time_field(TimeFieldRole::Start, 1, 1, cx);
        });
        assert_eq!(panel.read(cx).time_field(TimeFieldRole::Start).text, "13");
        assert!(panel.read(cx).state().time_modified(TimeFieldRole::Start));
        panel.update(cx, |p, cx| {
            p.wheel_time_field(TimeFieldRole::Start, 1, -1, cx);
            p.wheel_time_field(TimeFieldRole::Start, 1, -1, cx);
        });
        assert_eq!(panel.read(cx).time_field(TimeFieldRole::Start).text, "11");
        let s = active_session(cx);
        assert_eq!(
            s.read(cx)
                .document()
                .lines()
                .next()
                .unwrap()
                .start
                .value
                .microseconds(),
            1_200_000
        );
        assert!(panel.update(cx, |p, cx| p.apply_changes(cx)));
        assert_eq!(
            s.read(cx)
                .document()
                .lines()
                .next()
                .unwrap()
                .start
                .value
                .microseconds(),
            1_100_000
        );
        assert!(!panel.read(cx).state().time_modified(TimeFieldRole::Start));

        panel.update(cx, |p, cx| {
            p.right_press_time_field(TimeFieldRole::Start, 1, 50, 50, cx);
            p.right_move_time_field(TimeFieldRole::Start, 50, 42, cx);
        });
        assert_eq!(panel.read(cx).time_field(TimeFieldRole::Start).text, "12");
        assert_eq!(
            s.read(cx)
                .draft_record()
                .unwrap()
                .start
                .value
                .microseconds(),
            1_200_000
        );
        panel.update(cx, |p, cx| {
            p.right_move_time_field(TimeFieldRole::Start, 50, 34, cx);
            p.right_move_time_field(TimeFieldRole::Start, 60, 34, cx);
            p.right_release_time_field(TimeFieldRole::Start, cx);
        });
        assert_eq!(panel.read(cx).time_field(TimeFieldRole::Start).text, "23");
        assert_eq!(
            s.read(cx)
                .draft_record()
                .unwrap()
                .start
                .value
                .microseconds(),
            2_300_000
        );
        panel.update(cx, |p, cx| p.discard(cx));
        assert_eq!(panel.read(cx).time_field(TimeFieldRole::Start).text, "11");
    });
}

// parity: ShellTest::framesFieldsTakeTheMouse
#[gpui::test]
fn frames_fields_take_the_mouse(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(
        vcx,
        &styled_script("Dialogue: 0,0:00:01.00,0:00:01.50,Default,,0,0,0,,first\n"),
        0,
    );

    vcx.update(|_, cx| {
        let media = cx.global::<MediaSessionHandle>().0.clone();
        media.update(cx, |m, cx| {
            m.update_timeline(
                |tl| {
                    tl.set_timecodes(Timecodes::Cfr {
                        fps_num: 24,
                        fps_den: 1,
                        frame_count: 100,
                    });
                },
                cx,
            );
        });
    });
    vcx.run_until_parked();

    vcx.update(|_, cx| {
        assert!(panel.read(cx).state().frames_available());
        panel.update(cx, |p, cx| p.set_show_frames(true, cx));
        assert_eq!(panel.read(cx).time_field(TimeFieldRole::Start).text, "24");
        assert!(panel.read(cx).time_field(TimeFieldRole::Start).frames);

        panel.update(cx, |p, cx| {
            p.focus_field(EditorFocusField::LineText, None, cx);
            p.wheel_time_field(TimeFieldRole::Start, 0, 1, cx);
        });
        assert_eq!(panel.read(cx).time_field(TimeFieldRole::Start).text, "25");
        assert!(panel.read(cx).state().time_modified(TimeFieldRole::Start));
        let s = active_session(cx);
        assert_eq!(
            s.read(cx)
                .document()
                .lines()
                .next()
                .unwrap()
                .start
                .value
                .microseconds(),
            1_000_000
        );
        assert!(panel.update(cx, |p, cx| p.apply_changes(cx)));
        assert_eq!(
            s.read(cx)
                .document()
                .lines()
                .next()
                .unwrap()
                .start
                .value
                .microseconds(),
            1_020_000
        );
        assert!(!panel.read(cx).state().time_modified(TimeFieldRole::Start));
        assert_eq!(panel.read(cx).time_field(TimeFieldRole::Start).text, "25");

        panel.update(cx, |p, cx| {
            p.right_press_time_field(TimeFieldRole::Start, 1, 50, 50, cx);
            p.right_move_time_field(TimeFieldRole::Start, 50, 58, cx);
        });
        assert_eq!(panel.read(cx).time_field(TimeFieldRole::Start).text, "24");
        assert_eq!(
            s.read(cx)
                .draft_record()
                .unwrap()
                .start
                .value
                .microseconds(),
            980_000
        );

        panel.update(cx, |p, cx| {
            p.right_move_time_field(TimeFieldRole::Start, 50, 50, cx);
        });
        assert_eq!(panel.read(cx).time_field(TimeFieldRole::Start).text, "25");
        panel.update(cx, |p, cx| {
            p.right_move_time_field(TimeFieldRole::Start, 60, 50, cx);
            p.right_release_time_field(TimeFieldRole::Start, cx);
        });
        assert_eq!(panel.read(cx).time_field(TimeFieldRole::Start).text, "35");
        panel.update(cx, |p, cx| p.discard(cx));
        assert_eq!(panel.read(cx).time_field(TimeFieldRole::Start).text, "25");
    });
}

// parity: ShellTest::wheelStepsAFieldUntilSent
#[gpui::test]
fn wheel_steps_a_field_until_sent(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(
        vcx,
        &styled_script(
            "Dialogue: 0,0:00:01.00,0:00:05.00,Default,,0,0,0,,first\n\
             Dialogue: 0,0:00:06.00,0:00:08.00,Default,,0,0,0,,second\n",
        ),
        0,
    );

    let pending_text = "Changed, not applied to the line yet";
    vcx.update(|window, cx| {
        let s = active_session(cx);
        assert!(
            panel
                .read(cx)
                .field_a11y_description(EditorFocusField::Start, cx)
                .is_empty()
        );

        panel.update(cx, |p, cx| {
            p.wheel_time_field(TimeFieldRole::Start, 6, 1, cx);
        });
        assert_eq!(
            panel.read(cx).time_field(TimeFieldRole::Start).text,
            "0:00:02.00"
        );
        assert_ne!(panel.read(cx).focused_field(), EditorFocusField::Start);
        assert!(panel.read(cx).state().time_modified(TimeFieldRole::Start));
        assert!(s.read(cx).draft_line().is_none());
        assert_eq!(
            s.read(cx)
                .document()
                .lines()
                .next()
                .unwrap()
                .start
                .value
                .microseconds(),
            1_000_000
        );
        assert_eq!(
            panel.read(cx).time_field(TimeFieldRole::Duration).text,
            "0:00:04.00"
        );
        assert!(panel.read(cx).field_is_warning(EditorFocusField::Start));
        assert!(!panel.read(cx).field_is_warning(EditorFocusField::End));
        assert_eq!(
            panel
                .read(cx)
                .field_a11y_description(EditorFocusField::Start, cx),
            pending_text
        );
        assert_eq!(
            panel.read(cx).field_tooltip(EditorFocusField::Start, cx),
            format!("Line start time\n{pending_text}")
        );

        let steps = s.read(cx).session().history_size();
        assert!(panel.update(cx, |p, cx| p.apply_changes(cx)));
        assert_eq!(
            s.read(cx)
                .document()
                .lines()
                .next()
                .unwrap()
                .start
                .value
                .microseconds(),
            2_000_000
        );
        assert_eq!(s.read(cx).session().history_size(), steps + 1);
        assert!(!panel.read(cx).state().time_modified(TimeFieldRole::Start));
        assert!(!panel.read(cx).field_is_warning(EditorFocusField::Start));
        assert!(
            panel
                .read(cx)
                .field_a11y_description(EditorFocusField::Start, cx)
                .is_empty()
        );
        assert_eq!(
            panel.read(cx).field_tooltip(EditorFocusField::Start, cx),
            "Line start time"
        );
        assert!(panel.update(cx, |p, cx| p.undo_in_editor(window, cx)));
        assert_eq!(
            s.read(cx)
                .document()
                .lines()
                .next()
                .unwrap()
                .start
                .value
                .microseconds(),
            1_000_000
        );
    });

    set_bool_setting(vcx, ids::VIDEO_DISABLE_LIVE_EDITING, true);
    vcx.update(|_, cx| {
        panel.update(cx, |p, cx| {
            p.wheel_time_field(TimeFieldRole::End, 6, 1, cx);
        });
        assert_eq!(
            panel.read(cx).time_field(TimeFieldRole::End).text,
            "0:00:06.00"
        );
        assert!(active_session(cx).read(cx).draft_line().is_none());
        assert!(panel.update(cx, |p, cx| p.commit(false, cx)));
        assert_eq!(
            active_session(cx)
                .read(cx)
                .document()
                .lines()
                .next()
                .unwrap()
                .end
                .value
                .microseconds(),
            6_000_000
        );
    });

    set_bool_setting(vcx, ids::VIDEO_DISABLE_LIVE_EDITING, false);
    vcx.update(|_, cx| {
        panel.update(cx, |p, cx| {
            p.wheel_time_field(TimeFieldRole::Start, 6, 1, cx);
            p.wheel_number_field(0, 2, cx);
        });
        assert_eq!(panel.read(cx).number_field(0).text, "2");
        assert!(panel.read(cx).state().number_modified(0));
        assert!(panel.read(cx).field_is_warning(EditorFocusField::Layer));
        assert_eq!(
            panel
                .read(cx)
                .field_a11y_description(EditorFocusField::Layer, cx),
            pending_text
        );

        panel.update(cx, |p, cx| {
            p.next_line(1, cx);
        });
        assert_eq!(
            panel.read(cx).time_field(TimeFieldRole::Start).text,
            "0:00:06.00"
        );
        assert_eq!(panel.read(cx).number_field(0).text, "0");
        assert!(!panel.read(cx).state().time_modified(TimeFieldRole::Start));
        assert!(!panel.read(cx).state().number_modified(0));

        panel.update(cx, |p, cx| p.next_line(-1, cx));
        assert_eq!(
            panel.read(cx).time_field(TimeFieldRole::Start).text,
            "0:00:01.00"
        );

        panel.update(cx, |p, cx| {
            p.wheel_time_field(TimeFieldRole::Start, 6, 1, cx);
        });
        assert!(panel.read(cx).field_is_warning(EditorFocusField::Start));
        panel.update(cx, |p, cx| p.discard(cx));
        assert_eq!(
            panel.read(cx).time_field(TimeFieldRole::Start).text,
            "0:00:01.00"
        );
        assert!(!panel.read(cx).field_is_warning(EditorFocusField::Start));

        panel.update(cx, |p, cx| {
            p.wheel_time_field(TimeFieldRole::End, 6, -1, cx);
            p.wheel_number_field(1, 3, cx);
            p.type_into_number_field(2, "7", cx);
            p.commit_from_field(false, cx);
        });
        let s = active_session(cx);
        let line0 = s.read(cx).document().lines().next().unwrap();
        assert_eq!(line0.end.value.microseconds(), 5_000_000);
        assert_eq!(line0.margin_left.value, 3);
        assert_eq!(line0.margin_right.value, 7);

        panel.update(cx, |p, cx| p.next_line(-1, cx));

        panel.update(cx, |p, cx| {
            p.focus_field(EditorFocusField::Start, None, cx);
            p.wheel_time_field(TimeFieldRole::End, 6, 1, cx);
        });
        assert_eq!(
            panel.read(cx).time_field(TimeFieldRole::End).text,
            "0:00:06.00"
        );
        assert!(!panel.read(cx).state().time_modified(TimeFieldRole::End));
        assert_eq!(
            s.read(cx).draft_record().unwrap().end.value.microseconds(),
            6_000_000
        );
        panel.update(cx, |p, cx| p.discard(cx));

        panel.update(cx, |p, cx| {
            p.focus_field(EditorFocusField::Duration, None, cx);
            p.wheel_time_field(TimeFieldRole::End, 6, 1, cx);
        });
        assert_eq!(
            panel.read(cx).time_field(TimeFieldRole::End).text,
            "0:00:05.00"
        );
        panel.update(cx, |p, cx| {
            p.wheel_time_field(TimeFieldRole::Start, 6, 1, cx);
        });
        assert!(panel.read(cx).state().time_modified(TimeFieldRole::Start));
        panel.update(cx, |p, cx| p.discard(cx));

        panel.update(cx, |p, cx| {
            p.focus_field(EditorFocusField::LineText, None, cx);
            p.wheel_time_field(TimeFieldRole::Start, 6, 1, cx);
            p.wheel_time_field(TimeFieldRole::End, 6, 3, cx);
            p.wheel_time_field(TimeFieldRole::Duration, 6, 1, cx);
            assert!(p.apply_changes(cx));
        });
        let line0 = s.read(cx).document().lines().next().unwrap();
        assert_eq!(line0.start.value.microseconds(), 2_000_000);
        assert_eq!(line0.end.value.microseconds(), 7_000_000);

        panel.update(cx, |p, cx| {
            p.right_press_number_field(0, 50, 50, cx);
            p.right_move_number_field(0, 50, 42, cx);
            p.right_move_number_field(0, 60, 42, cx);
            let opened = p.right_release_number_field(0, cx);
            assert!(!opened);
        });
        assert_eq!(panel.read(cx).number_field(0).text, "11");
        assert!(!panel.read(cx).state().number_modified(0));
        assert!(panel.read(cx).field_is_warning(EditorFocusField::Layer));
        panel.update(cx, |p, cx| p.commit_from_field(false, cx));
        assert_eq!(
            s.read(cx).document().lines().next().unwrap().layer.value,
            11
        );
    });
}

// parity: ShellTest::escDropsWhatTheFieldsHold
#[gpui::test]
fn esc_drops_what_the_fields_hold(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(
        vcx,
        &styled_script(
            "Dialogue: 0,0:00:01.00,0:00:05.00,Default,,0,0,0,,first\n\
             Dialogue: 0,0:00:06.00,0:00:08.00,Default,,0,0,0,,second\n",
        ),
        0,
    );

    for live in [true, false] {
        set_bool_setting(vcx, ids::VIDEO_DISABLE_LIVE_EDITING, !live);
        vcx.update(|_, cx| {
            panel.update(cx, |p, cx| {
                p.time_field_mut(TimeFieldRole::Duration).select_all();
                p.type_into_time_field(TimeFieldRole::Duration, "0:00:02.00", cx);
                if !live {
                    p.blur_editor_fields(cx);
                }
            });
            let s = active_session(cx);
            assert_eq!(
                s.read(cx).draft_record().unwrap().end.value.microseconds(),
                3_000_000
            );
            panel.update(cx, |p, cx| p.discard(cx));
            assert!(s.read(cx).draft_line().is_none());
            assert_eq!(
                panel.read(cx).time_field(TimeFieldRole::End).text,
                "0:00:05.00"
            );
            assert_eq!(
                panel.read(cx).time_field(TimeFieldRole::Duration).text,
                "0:00:04.00"
            );
        });
    }

    vcx.update(|_, cx| {
        panel.update(cx, |p, cx| {
            p.right_press_time_field(TimeFieldRole::Start, 6, 50, 50, cx);
            p.right_move_time_field(TimeFieldRole::Start, 50, 42, cx);
            p.right_release_time_field(TimeFieldRole::Start, cx);
        });
        assert_eq!(
            panel.read(cx).time_field(TimeFieldRole::Start).text,
            "0:00:02.00"
        );
        assert!(panel.read(cx).time_field(TimeFieldRole::Start).modified);
        assert!(panel.read(cx).field_is_warning(EditorFocusField::Start));
        panel.update(cx, |p, cx| p.discard(cx));
        assert_eq!(
            panel.read(cx).time_field(TimeFieldRole::Start).text,
            "0:00:01.00"
        );
        assert!(!panel.read(cx).time_field(TimeFieldRole::Start).modified);

        panel.update(cx, |p, cx| {
            p.right_press_number_field(0, 50, 50, cx);
            p.right_move_number_field(0, 50, 42, cx);
            p.right_release_number_field(0, cx);
        });
        assert_eq!(panel.read(cx).number_field(0).text, "1");
        assert!(panel.read(cx).field_is_warning(EditorFocusField::Layer));
        panel.update(cx, |p, cx| p.discard(cx));
        assert_eq!(panel.read(cx).number_field(0).text, "0");
        assert!(!panel.read(cx).number_field(0).modified);
    });
}

// parity: ShellTest::applyWithNothingToSendDoesNothing
#[gpui::test]
fn apply_with_nothing_to_send_does_nothing(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(
        vcx,
        &styled_script("Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,first\n"),
        0,
    );

    vcx.update(|_, cx| {
        let s = active_session(cx);
        let steps = s.read(cx).session().history_size();
        let revision = s.read(cx).session().revision();
        assert!(s.read(cx).draft_line().is_none());
        assert!(!panel.update(cx, |p, cx| p.apply_changes(cx)));
        assert_eq!(s.read(cx).session().history_size(), steps);
        assert_eq!(s.read(cx).session().revision(), revision);
    });
}

// parity: ShellTest::timeFieldsKeepTheirForm
#[gpui::test]
fn time_fields_keep_their_form(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(
        vcx,
        &styled_script("Dialogue: 0,0:00:01.00,9:00:00.00,Default,,0,0,0,,first\n"),
        0,
    );
    set_bool_setting(vcx, ids::EDITOR_DONT_GO_TO_NEXT_LINE_ON_TIMES_EDIT, true);

    vcx.update(|_, cx| {
        assert_eq!(
            panel.read(cx).time_field(TimeFieldRole::Start).form,
            TimeFieldForm::Ass
        );

        panel.update(cx, |p, cx| {
            p.focus_field(EditorFocusField::Start, None, cx);
            p.time_field_mut(TimeFieldRole::Start).select(0, 0);
            p.type_into_time_field(TimeFieldRole::Start, "0:00:03.25", cx);
        });
        assert_eq!(
            panel.read(cx).time_field(TimeFieldRole::Start).text,
            "0:00:03.25"
        );
        assert_eq!(
            panel
                .read(cx)
                .time_field(TimeFieldRole::Start)
                .cursor_utf16(),
            10
        );
        assert_eq!(panel.read(cx).time_field(TimeFieldRole::Start).bells, 3);
        let s = active_session(cx);
        assert_eq!(
            s.read(cx)
                .draft_record()
                .unwrap()
                .start
                .value
                .microseconds(),
            3_250_000
        );

        panel.update(cx, |p, cx| {
            p.type_into_time_field(TimeFieldRole::Start, "1", cx);
        });
        assert_eq!(
            panel.read(cx).time_field(TimeFieldRole::Start).text,
            "0:00:03.25"
        );
        assert_eq!(panel.read(cx).time_field(TimeFieldRole::Start).bells, 4);

        panel.update(cx, |p, cx| {
            p.time_field_mut(TimeFieldRole::Start).select(4, 4);
            p.type_into_time_field(TimeFieldRole::Start, "9", cx);
        });
        assert_eq!(
            panel.read(cx).time_field(TimeFieldRole::Start).text,
            "0:00:53.25"
        );
        assert_eq!(
            panel
                .read(cx)
                .time_field(TimeFieldRole::Start)
                .cursor_utf16(),
            6
        );

        panel.update(cx, |p, cx| {
            p.time_field_mut(TimeFieldRole::Start).select(2, 7);
            p.type_into_time_field(TimeFieldRole::Start, "1", cx);
        });
        assert_eq!(
            panel.read(cx).time_field(TimeFieldRole::Start).text,
            "0:10:00.25"
        );
        assert_eq!(
            panel
                .read(cx)
                .time_field(TimeFieldRole::Start)
                .cursor_utf16(),
            3
        );

        panel.update(cx, |p, cx| {
            p.time_field_mut(TimeFieldRole::Start).select(10, 10);
            p.backspace_time_field(TimeFieldRole::Start, false, cx);
        });
        assert_eq!(
            panel.read(cx).time_field(TimeFieldRole::Start).text,
            "0:10:00.20"
        );
        assert_eq!(
            panel
                .read(cx)
                .time_field(TimeFieldRole::Start)
                .cursor_utf16(),
            9
        );

        panel.update(cx, |p, cx| {
            p.backspace_time_field(TimeFieldRole::Start, false, cx);
        });
        assert_eq!(
            panel.read(cx).time_field(TimeFieldRole::Start).text,
            "0:10:00.00"
        );
        assert_eq!(
            panel
                .read(cx)
                .time_field(TimeFieldRole::Start)
                .cursor_utf16(),
            7
        );

        panel.update(cx, |p, cx| {
            p.time_field_mut(TimeFieldRole::Start).select(2, 4);
            p.backspace_time_field(TimeFieldRole::Start, false, cx);
        });
        assert_eq!(
            panel.read(cx).time_field(TimeFieldRole::Start).text,
            "0:00:00.00"
        );
        assert_eq!(
            panel
                .read(cx)
                .time_field(TimeFieldRole::Start)
                .cursor_utf16(),
            1
        );

        panel.update(cx, |p, cx| {
            p.time_field_mut(TimeFieldRole::Start).select(0, 0);
            p.delete_in_time_field(TimeFieldRole::Start, cx);
            p.time_field_mut(TimeFieldRole::Start).select(2, 7);
            p.delete_in_time_field(TimeFieldRole::Start, cx);
        });
        assert_eq!(
            panel.read(cx).time_field(TimeFieldRole::Start).text,
            "0:00:00.00"
        );
        assert_eq!(panel.read(cx).time_field(TimeFieldRole::Start).bells, 4);

        panel.update(cx, |p, cx| {
            p.time_field_mut(TimeFieldRole::Start).select(3, 3);
            p.paste_into_time_field(TimeFieldRole::Start, "1:02:03.04", cx);
        });
        assert_eq!(
            panel.read(cx).time_field(TimeFieldRole::Start).text,
            "1:02:03.04"
        );
        assert_eq!(
            panel
                .read(cx)
                .time_field(TimeFieldRole::Start)
                .selected_text(),
            "1:02:03.04"
        );
        assert_eq!(
            s.read(cx)
                .draft_record()
                .unwrap()
                .start
                .value
                .microseconds(),
            3_723_040_000
        );

        for refused in ["1:02:03", "01:02:03,040", "1:62:03.04", "soon"] {
            panel.update(cx, |p, cx| {
                p.paste_into_time_field(TimeFieldRole::Start, refused, cx);
            });
            assert_eq!(
                panel.read(cx).time_field(TimeFieldRole::Start).text,
                "1:02:03.04"
            );
        }
        assert_eq!(panel.read(cx).time_field(TimeFieldRole::Start).bells, 8);

        let copied = panel.update(cx, |p, _| {
            p.time_field_mut(TimeFieldRole::Start).select(2, 4);
            p.time_field(TimeFieldRole::Start).copy_text()
        });
        assert_eq!(copied, "1:02:03.04");
        let cut = panel.update(cx, |p, _| {
            p.time_field_mut(TimeFieldRole::Start).select(2, 4);
            p.time_field_mut(TimeFieldRole::Start).cut_key()
        });
        assert_eq!(cut, "1:02:03.04");
        assert_eq!(
            panel.read(cx).time_field(TimeFieldRole::Start).text,
            "1:02:03.04"
        );

        panel.update(cx, |p, cx| {
            p.time_field_mut(TimeFieldRole::Start).select(10, 10);
            p.backspace_time_field(TimeFieldRole::Start, true, cx);
        });
        assert_eq!(
            panel.read(cx).time_field(TimeFieldRole::Start).text,
            "1:02:03.04"
        );
        assert_eq!(panel.read(cx).time_field(TimeFieldRole::Start).bells, 9);

        panel.update(cx, |p, cx| p.commit_from_field(true, cx));
        assert_eq!(
            s.read(cx)
                .document()
                .lines()
                .next()
                .unwrap()
                .start
                .value
                .microseconds(),
            3_723_040_000
        );
        assert!(panel.read(cx).editor_problem_text(cx).is_empty());
        assert!(panel.read(cx).state().attempted().is_empty());
    });
}

// parity: ShellTest::timeFieldsPutBackEditsTheMaskDoesNotMake
#[gpui::test]
fn time_fields_put_back_edits_the_mask_does_not_make(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(
        vcx,
        &styled_script("Dialogue: 0,0:00:01.00,9:00:00.00,Default,,0,0,0,,first\n"),
        0,
    );
    set_bool_setting(vcx, ids::EDITOR_DONT_GO_TO_NEXT_LINE_ON_TIMES_EDIT, true);

    vcx.update(|_, cx| {
        assert_eq!(
            panel.read(cx).time_field(TimeFieldRole::Start).text,
            "0:00:01.00"
        );
        panel.update(cx, |p, cx| {
            p.reject_unmasked_time_edit(TimeFieldRole::Start, cx);
            p.reject_unmasked_time_edit(TimeFieldRole::Start, cx);
            p.paste_into_time_field(TimeFieldRole::Start, "7", cx);
            p.reject_unmasked_time_edit(TimeFieldRole::Start, cx);
        });
        let tf = panel.read(cx).time_field(TimeFieldRole::Start);
        assert_eq!(tf.text, "0:00:01.00");
        assert_eq!(tf.bells, 4);
        assert_eq!(tf.typed_count, 0);
        assert!(active_session(cx).read(cx).draft_line().is_none());

        panel.update(cx, |p, cx| {
            p.time_field_mut(TimeFieldRole::Start).select_all();
            p.paste_into_time_field(TimeFieldRole::Start, "0:00:02.50", cx);
        });
        let tf = panel.read(cx).time_field(TimeFieldRole::Start);
        assert_eq!(tf.text, "0:00:02.50");
        assert_eq!(tf.bells, 4);
        assert_eq!(tf.typed_count, 1);
        assert_eq!(
            active_session(cx)
                .read(cx)
                .draft_record()
                .unwrap()
                .start
                .value
                .microseconds(),
            2_500_000
        );
    });
}

// parity: ShellTest::timeFieldsMaskEachFormat
#[gpui::test]
fn time_fields_mask_each_format(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    let cases = [
        (
            SubtitleFormat::Srt,
            make_timed_line(1234, 32_400_000, "first"),
            TimeFieldForm::Srt,
            "00:00:01,234",
            3usize,
            "12:34,5x67",
            "00:12:34,567",
            3u32,
            "01:02:03,456",
            "1:02:03.04",
        ),
        (
            SubtitleFormat::TmPlayer,
            make_timed_line(1000, 1000, "first"),
            TimeFieldForm::TmPlayer,
            "00:00:01",
            0usize,
            "0109x99",
            "01:09:59",
            1u32,
            "02:03:04",
            "02:03:04,000",
        ),
        (
            SubtitleFormat::Mpl2,
            make_timed_line(1200, 9_999_900, "first"),
            TimeFieldForm::Number,
            "12",
            2usize,
            "3a",
            "123",
            1u32,
            "45",
            "4.5",
        ),
        (
            SubtitleFormat::MicroDvd,
            make_frame_line(25, 99999, "first"),
            TimeFieldForm::Number,
            "25",
            2usize,
            "3:",
            "253",
            1u32,
            "7",
            "-7",
        ),
    ];

    set_bool_setting(vcx, ids::EDITOR_DONT_GO_TO_NEXT_LINE_ON_TIMES_EDIT, true);
    for (format, line, form, shown, from, keys, typed, bells, good_paste, bad_paste) in cases {
        open_non_ass(vcx, format, None, vec![line]);
        vcx.update(|_, cx| {
            panel.update(cx, |p, _| {
                p.time_field_mut(TimeFieldRole::Start).bells = 0;
            });
            assert_eq!(panel.read(cx).time_field(TimeFieldRole::Start).form, form);
            assert_eq!(panel.read(cx).time_field(TimeFieldRole::Start).text, shown);
            panel.update(cx, |p, cx| {
                p.focus_field(EditorFocusField::Start, None, cx);
                p.time_field_mut(TimeFieldRole::Start).select(from, from);
                p.type_into_time_field(TimeFieldRole::Start, keys, cx);
            });
            assert_eq!(panel.read(cx).time_field(TimeFieldRole::Start).text, typed);
            assert_eq!(panel.read(cx).time_field(TimeFieldRole::Start).bells, bells);
            panel.update(cx, |p, cx| p.commit_from_field(true, cx));
            assert!(panel.read(cx).state().attempted().is_empty());
            assert_eq!(panel.read(cx).time_field(TimeFieldRole::Start).text, typed);

            panel.update(cx, |p, cx| {
                p.time_field_mut(TimeFieldRole::Start).select_all();
                p.paste_into_time_field(TimeFieldRole::Start, bad_paste, cx);
            });
            assert_eq!(panel.read(cx).time_field(TimeFieldRole::Start).text, typed);
            assert_eq!(
                panel.read(cx).time_field(TimeFieldRole::Start).bells,
                bells + 1
            );

            panel.update(cx, |p, cx| {
                p.time_field_mut(TimeFieldRole::Start).select_all();
                p.paste_into_time_field(TimeFieldRole::Start, good_paste, cx);
            });
            assert_eq!(
                panel.read(cx).time_field(TimeFieldRole::Start).text,
                good_paste
            );

            if form == TimeFieldForm::Number {
                panel.update(cx, |p, cx| {
                    p.time_field_mut(TimeFieldRole::Start).select_all();
                    p.backspace_time_field(TimeFieldRole::Start, false, cx);
                });
                assert_eq!(panel.read(cx).time_field(TimeFieldRole::Start).text, "");
                panel.update(cx, |p, cx| p.commit_from_field(true, cx));
                assert!(panel.read(cx).state().attempted().is_empty());
                assert_eq!(panel.read(cx).time_field(TimeFieldRole::Start).text, "0");
            } else {
                panel.update(cx, |p, cx| {
                    p.time_field_mut(TimeFieldRole::Start).select(0, 0);
                    p.delete_in_time_field(TimeFieldRole::Start, cx);
                });
                assert_eq!(
                    panel.read(cx).time_field(TimeFieldRole::Start).text,
                    good_paste
                );
            }
        });
    }
}

// parity: ShellTest::countersFollowTheEditedText
#[gpui::test]
fn counters_follow_the_edited_text(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(
        vcx,
        &styled_script("Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,first\\Nsecond line\n"),
        0,
    );

    vcx.update(|window, cx| {
        let p = panel.read(cx);
        assert_eq!(p.state().chars_text(), "5/10/43");
        assert_eq!(p.state().cps_text(), "15/15");
        assert!(!p.state().cps_warning());
        assert_eq!(p.state().cps(), 15);

        let input = p.original_input().clone();
        input.update(cx, |v, cx| {
            let end = v.content().encode_utf16().count();
            v.select_utf16(end, end, Some(window), cx);
            v.replace_text_in_range(None, " more words here", window, cx);
        });
    });
    vcx.run_until_parked();

    vcx.update(|window, cx| {
        let p = panel.read(cx);
        assert_eq!(p.state().chars_text(), "5/23/43");
        assert_eq!(p.state().cps_text(), "28/15");
        assert!(p.state().cps_warning());
        assert!(!p.state().chars_warning());

        let input = p.original_input().clone();
        input.update(cx, |v, cx| {
            v.replace_text_in_range(None, " and many more words to pass the limit", window, cx);
        });
    });
    vcx.run_until_parked();

    vcx.update(|_, cx| {
        assert!(panel.read(cx).state().chars_warning());
        panel.update(cx, |p, cx| p.discard(cx));
    });

    set_int_setting(vcx, ids::GRID_CPS_WARNING, 10);
    set_int_setting(vcx, ids::GRID_CPS_ERROR, 14);
    set_int_setting(vcx, ids::GRID_LINE_LENGTH, 8);
    vcx.update(|_, cx| {
        let p = panel.read(cx);
        assert_eq!(p.state().cps_text(), "15/10");
        assert_eq!(p.state().chars_text(), "5/10/8");
        assert!(p.state().cps_error());
        assert!(p.state().chars_warning());
    });

    reset_setting(vcx, ids::GRID_CPS_WARNING);
    reset_setting(vcx, ids::GRID_CPS_ERROR);
    reset_setting(vcx, ids::GRID_LINE_LENGTH);
    vcx.update(|_, cx| {
        assert_eq!(panel.read(cx).state().cps_text(), "15/15");
    });
}

// parity: ShellTest::squeezeTheLineEditor
#[gpui::test]
fn squeeze_the_line_editor(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(
        vcx,
        &styled_script("Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,first\n"),
        0,
    );

    vcx.update(|_, cx| {
        let min_w = panel.read(cx).inspector_layout().minimum_panel_width();
        panel.update(cx, |p, cx| p.set_panel_size(10.0, 220.0, cx));
        let (w, _) = panel.read(cx).panel_size();
        assert!((w - min_w).abs() <= 1.0);
    });
}

// parity: ShellTest::lineInspectorNamesItsFields
#[gpui::test]
fn line_inspector_names_its_fields(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(
        vcx,
        &styled_script("Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,25,0,,text\n"),
        0,
    );

    vcx.update(|_, cx| {
        panel.update(cx, |p, cx| p.set_panel_size(900.0, 220.0, cx));
        let layout = panel.read(cx).inspector_layout();
        assert_eq!(layout.step, InspectorStep::Wide);

        let i18n = cx.global::<I18nHandle>().0.read(cx).runtime();
        for slot in [
            InspectorSlot::Start,
            InspectorSlot::End,
            InspectorSlot::Duration,
            InspectorSlot::Style,
            InspectorSlot::Layer,
            InspectorSlot::Actor,
            InspectorSlot::Effect,
            InspectorSlot::Margins,
        ] {
            assert!(!field_label_text(i18n, slot).is_empty());
            let p = layout.placement(slot).expect("slot placed");
            assert!(p.label_width > 0.0 && p.label_width < p.width);
        }
        let start = layout.placement(InspectorSlot::Start).unwrap();
        let style = layout.placement(InspectorSlot::Style).unwrap();
        let comment = layout.placement(InspectorSlot::Comment).unwrap();
        let margins = layout.placement(InspectorSlot::Margins).unwrap();
        assert!((start.y - style.y).abs() <= 2.0);
        assert!(comment.y > start.y + 10.0);
        assert!((comment.y - margins.y).abs() <= 2.0);

        assert_eq!(panel.read(cx).number_field(1).text, "0");
        assert!(panel.read(cx).margin_hint_visible(MarginSlot::Left));
        assert_eq!(panel.read(cx).margin_hint(MarginSlot::Left), "10");
        assert_eq!(panel.read(cx).number_field(2).text, "25");
        assert!(!panel.read(cx).margin_hint_visible(MarginSlot::Right));

        panel.update(cx, |p, cx| {
            p.focus_field(EditorFocusField::MarginLeft, None, cx)
        });
        assert!(!panel.read(cx).margin_hint_visible(MarginSlot::Left));
        panel.update(cx, |p, cx| {
            p.focus_field(EditorFocusField::LineText, None, cx)
        });
        assert!(panel.read(cx).margin_hint_visible(MarginSlot::Left));

        panel.update(cx, |p, cx| p.set_panel_size(10.0, 220.0, cx));
        let narrow = panel.read(cx).inspector_layout();
        assert_eq!(narrow.step, InspectorStep::Narrow);
        assert_eq!(
            narrow.row_orders(),
            vec![
                "start,end,duration",
                "style,actor",
                "layer,effect,comment",
                "margins"
            ]
        );
        let style_n = narrow.placement(InspectorSlot::Style).unwrap();
        let actor_n = narrow.placement(InspectorSlot::Actor).unwrap();
        assert!(style_n.width > actor_n.width);
    });
}

// parity: ShellTest::lineEditorHoldsAtItsMinimum
#[gpui::test]
fn line_editor_holds_at_its_minimum(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(
        vcx,
        &styled_script("Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,abc\n"),
        0,
    );

    vcx.update(|window, cx| {
        panel.update(cx, |p, cx| {
            let _ = p.add_tag_button(
                "Blur".into(),
                "\\blur3".into(),
                TagButtonType::AtCaret,
                String::new(),
                cx,
            );
            let _ = p.add_tag_button(
                "Fade".into(),
                "\\fad(200,200)".into(),
                TagButtonType::AtCaret,
                String::new(),
                cx,
            );
            let _ = p.add_tag_button(
                "Note".into(),
                "{note}".into(),
                TagButtonType::PlainText,
                String::new(),
                cx,
            );
            p.set_panel_size(900.0, 220.0, cx);
        });
        let wide_fold = panel.read(cx).tag_strip_fold();
        assert!(wide_fold.look_group_visible);
        assert!(wide_fold.align_group_visible);
        assert!(wide_fold.custom_group_visible);
        assert!(!wide_fold.more_button_visible);

        panel.update(cx, |p, cx| p.set_panel_size(10.0, 220.0, cx));
        let narrow_fold = panel.read(cx).tag_strip_fold();
        assert!(narrow_fold.more_button_visible);
        assert!(!narrow_fold.custom_group_visible);

        panel.update(cx, |p, cx| p.open_folded_tag_menu(cx));
        assert!(panel.read(cx).folded_menu_open());

        let input = panel.read(cx).original_input().clone();
        input.update(cx, |v, cx| {
            v.focus(window, cx);
            v.select_utf16(0, 3, Some(window), cx);
        });
        panel.update(cx, |p, cx| {
            assert!(p.trigger_folded_tag_button(0, Some(window), cx));
        });
        assert_eq!(
            panel.read(cx).original_input().read(cx).content(),
            "{\\blur3}abc{\\blur0}"
        );
        panel.update(cx, |p, cx| p.discard(cx));
    });
}

// parity: ShellTest::foldedTagButtonsActOnTheEditedField
#[gpui::test]
fn folded_tag_buttons_act_on_the_edited_field(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(vcx, TRANSLATION_ASS, 0);

    vcx.update(|window, cx| {
        assert!(panel.read(cx).state().translation_mode());
        let orig_before = panel
            .read(cx)
            .original_input()
            .read(cx)
            .content()
            .to_owned();
        let trans_before = panel
            .read(cx)
            .translation_input()
            .read(cx)
            .content()
            .to_owned();
        panel.update(cx, |p, cx| {
            let _ = p.add_tag_button(
                "Blur".into(),
                "\\blur3".into(),
                TagButtonType::AtCaret,
                String::new(),
                cx,
            );
            p.set_panel_size(10.0, 260.0, cx);
            p.focus_field(EditorFocusField::TranslationText, Some(window), cx);
        });
        let trans = panel.read(cx).translation_input().clone();
        trans.update(cx, |v, cx| v.select_all_text(window, cx));
        panel.update(cx, |p, cx| {
            p.open_folded_tag_menu(cx);
            assert!(p.trigger_folded_tag_button(0, Some(window), cx));
        });
        assert!(
            panel
                .read(cx)
                .translation_input()
                .read(cx)
                .content()
                .starts_with("{\\blur3}")
        );
        assert_eq!(
            panel.read(cx).original_input().read(cx).content(),
            orig_before
        );
        assert_ne!(
            panel.read(cx).translation_input().read(cx).content(),
            trans_before
        );
    });
}

// parity: ShellTest::alignmentChoiceTagsTheText
#[gpui::test]
fn alignment_choice_tags_the_text(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(
        vcx,
        &styled_script(
            "Dialogue: 0,0:00:01.00,0:00:02.00,Sign,,0,0,0,,first\n\
             Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,{\\an4\\b1}second\n",
        ),
        0,
    );

    vcx.update(|window, cx| {
        assert_eq!(panel.read(cx).alignment_icon_role(), "alignment-8");
        assert_eq!(
            panel.read(cx).alignment_tooltip(cx),
            "Text position: Top centre (\\an8)"
        );
        assert!(alignment_cell_grid(7).1 < alignment_cell_grid(4).1);
        assert!(alignment_cell_grid(4).1 < alignment_cell_grid(1).1);
        assert!(alignment_cell_grid(1).0 < alignment_cell_grid(2).0);
        assert!(alignment_cell_grid(2).0 < alignment_cell_grid(3).0);

        panel.update(cx, |p, cx| {
            p.open_alignment_popover(false, cx);
            assert!(p.alignment_popover().open);
            assert_eq!(p.alignment_popover().highlighted, 8);
            assert!(p.click_alignment_cell(3, Some(window), cx));
        });
        let s = active_session(cx);
        assert_eq!(
            s.read(cx).draft_record().unwrap().text.as_slice(),
            b"{\\an3}first"
        );
        assert_eq!(panel.read(cx).alignment_icon_role(), "alignment-3");
        assert_eq!(panel.read(cx).focused_field(), EditorFocusField::LineText);

        panel.update(cx, |p, cx| {
            p.commit(false, cx);
            p.next_line(1, cx);
        });
        assert_eq!(panel.read(cx).alignment_icon_role(), "alignment-4");

        panel.update(cx, |p, cx| {
            assert!(p.alignment_popover_key("enter", Some(window), cx));
            assert!(p.alignment_popover().open);
            assert_eq!(p.alignment_popover().highlighted, 4);
            assert!(p.alignment_popover_key("9", Some(window), cx));
        });
        assert!(!panel.read(cx).alignment_popover().open);
        assert_eq!(
            s.read(cx).draft_record().unwrap().text.as_slice(),
            b"{\\an9\\b1}second"
        );
        panel.update(cx, |p, cx| p.discard(cx));

        panel.update(cx, |p, cx| {
            p.alignment_popover_key("space", Some(window), cx);
            assert!(p.alignment_popover().open);
            p.alignment_popover_key("escape", Some(window), cx);
        });
        assert!(!panel.read(cx).alignment_popover().open);
        assert!(s.read(cx).draft_line().is_none());

        let all_ids: BTreeSet<LineId> = s.read(cx).document().lines().map(|l| l.id).collect();
        let first_id = *all_ids.iter().next().unwrap();
        s.update(cx, |doc, cx| {
            doc.set_selection(
                Selection {
                    active: Some(first_id),
                    selected: all_ids,
                    anchor: Some(first_id),
                    extent: None,
                },
                cx,
            );
        });
    });
    vcx.run_until_parked();

    vcx.update(|window, cx| {
        assert_eq!(panel.read(cx).alignment_icon_role(), "alignment-mixed");
        assert_eq!(panel.read(cx).alignment_tooltip(cx), "Text position: mixed");
        panel.update(cx, |p, cx| {
            p.alignment_popover_key("enter", Some(window), cx);
            assert_eq!(p.alignment_popover().highlighted, 5);
            p.alignment_popover_key("left", Some(window), cx);
            p.alignment_popover_key("left", Some(window), cx);
            assert_eq!(p.alignment_popover().highlighted, 4);
            p.alignment_popover_key("down", Some(window), cx);
            assert_eq!(p.alignment_popover().highlighted, 1);
            p.alignment_popover_key("enter", Some(window), cx);
        });
        let s = active_session(cx);
        let steps = s.read(cx).history_steps();
        assert_eq!(
            steps.last().unwrap().name.as_slice(),
            b"Editing multiple lines"
        );
        let lines: Vec<_> = s.read(cx).document().lines().collect();
        assert_eq!(lines[0].text.as_slice(), b"{\\an1}first");
        assert_eq!(lines[1].text.as_slice(), b"{\\an1\\b1}second");
        assert_eq!(panel.read(cx).alignment_icon_role(), "alignment-1");

        panel.update(cx, |p, cx| {
            p.focus_field(EditorFocusField::LineText, Some(window), cx);
            p.open_alignment_popover(true, cx);
            assert!(p.alignment_popover().open);
            assert_eq!(p.focused_field(), EditorFocusField::LineText);
            p.leave_alignment_hover(cx);
            assert!(!p.alignment_popover().open);
            assert!(p.undo_in_editor(window, cx));
        });
        let all_ids: BTreeSet<LineId> = s.read(cx).document().lines().map(|l| l.id).collect();
        let second_id = *all_ids.iter().nth(1).unwrap();
        s.update(cx, |doc, cx| {
            doc.set_selection(
                Selection {
                    active: Some(second_id),
                    selected: all_ids,
                    anchor: Some(second_id),
                    extent: None,
                },
                cx,
            );
        });
    });
    vcx.run_until_parked();

    vcx.update(|_, cx| {
        assert_eq!(panel.read(cx).alignment_icon_role(), "alignment-mixed");
        panel.update(cx, |p, cx| {
            assert!(p.next_line(-1, cx));
        });
        assert_eq!(active_session(cx).read(cx).selection().selected.len(), 1);
        assert_eq!(panel.read(cx).alignment_icon_role(), "alignment-3");
    });
}

// parity: ShellTest::severalSelectedLinesTakeTheSentFields
#[gpui::test]
fn several_selected_lines_take_the_sent_fields(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(
        vcx,
        &styled_script(
            "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,first\n\
             Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,second\n\
             Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,third\n",
        ),
        0,
    );

    vcx.update(|_, cx| {
        let s = active_session(cx);
        let ids: Vec<LineId> = s.read(cx).document().lines().map(|l| l.id).collect();
        let mut selected = BTreeSet::new();
        selected.insert(ids[0]);
        selected.insert(ids[1]);
        s.update(cx, |doc, cx| {
            doc.set_selection(
                Selection {
                    active: Some(ids[0]),
                    selected,
                    anchor: Some(ids[0]),
                    extent: None,
                },
                cx,
            );
        });
    });
    vcx.run_until_parked();

    vcx.update(|_, cx| {
        let s = active_session(cx);
        let steps = s.read(cx).session().history_size();
        assert!(panel.update(cx, |p, cx| p.choose_style("Sign", cx)));
        assert_eq!(s.read(cx).session().history_size(), steps + 1);
        let lines: Vec<_> = s.read(cx).document().lines().collect();
        assert_eq!(lines[0].style.as_slice(), b"Sign");
        assert_eq!(lines[1].style.as_slice(), b"Sign");
        assert_eq!(lines[2].style.as_slice(), b"Default");
        assert_eq!(lines[1].text.as_slice(), b"second");
    });
}

// parity: ShellTest::formatsShowTheirOwnFields
#[gpui::test]
fn formats_show_their_own_fields(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_non_ass(
        vcx,
        SubtitleFormat::Srt,
        None,
        vec![make_timed_line(1234, 2500, "first")],
    );

    vcx.update(|_, cx| {
        let p = panel.read(cx);
        assert_eq!(p.time_field(TimeFieldRole::Start).text, "00:00:01,234");
        assert_eq!(p.time_field(TimeFieldRole::Duration).text, "00:00:01,266");
        assert!(!p.state().ass_fields());
        assert!(p.state().has_end());

        panel.update(cx, |p, cx| {
            p.time_field_mut(TimeFieldRole::Start).select_all();
            p.type_into_time_field(TimeFieldRole::Start, "00:00:01,500", cx);
            p.commit_from_field(true, cx);
        });
        assert_eq!(
            active_session(cx)
                .read(cx)
                .document()
                .lines()
                .next()
                .unwrap()
                .start
                .value
                .microseconds(),
            1_500_000
        );
    });
}

// parity: ShellTest::mpl2FieldsShowDeciseconds
#[gpui::test]
fn mpl2_fields_show_deciseconds(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_non_ass(
        vcx,
        SubtitleFormat::Mpl2,
        None,
        vec![make_timed_line(1200, 2500, "first")],
    );

    vcx.update(|_, cx| {
        assert_eq!(panel.read(cx).time_field(TimeFieldRole::Start).text, "12");
        assert_eq!(
            panel.read(cx).time_field(TimeFieldRole::Duration).text,
            "13"
        );
        panel.update(cx, |p, cx| {
            p.time_field_mut(TimeFieldRole::End).select_all();
            p.type_into_time_field(TimeFieldRole::End, "31", cx);
            p.commit_from_field(true, cx);
        });
        assert_eq!(
            active_session(cx)
                .read(cx)
                .document()
                .lines()
                .next()
                .unwrap()
                .end
                .value
                .microseconds(),
            3_100_000
        );
    });
}

// parity: ShellTest::framesSwitchShowsVideoFrames
#[gpui::test]
fn frames_switch_shows_video_frames(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    let mut vfr_pts = Vec::with_capacity(40);
    vfr_pts.extend_from_slice(&[0, 45, 95, 140]);
    for f in 4..21 {
        vfr_pts.push(140 + (f - 3) * 50);
    }
    vfr_pts.push(1000);
    for f in 22..30 {
        vfr_pts.push(1000 + (f - 21) * 62);
    }
    vfr_pts.push(1500);
    for f in 31..40 {
        vfr_pts.push(1500 + (f - 30) * 62);
    }

    let cases = [
        (
            Timecodes::Cfr {
                fps_num: 24,
                fps_den: 1,
                frame_count: 100,
            },
            "24",
            "35",
            "12",
            "30",
            1230i64,
        ),
        (
            Timecodes::Vfr {
                pts_ms: vfr_pts,
                default_frame_ms: 50.0,
            },
            "21",
            "29",
            "9",
            "3",
            120i64,
        ),
    ];

    for (tc, start, end, duration, typed, typed_start_ms) in cases {
        open_ass(
            vcx,
            &styled_script("Dialogue: 0,0:00:01.00,0:00:01.50,Default,,0,0,0,,first\n"),
            0,
        );
        vcx.update(|_, cx| {
            let media = cx.global::<MediaSessionHandle>().0.clone();
            media.update(cx, |m, cx| {
                m.update_timeline(|tl| tl.set_timecodes(tc), cx);
            });
        });
        vcx.run_until_parked();

        vcx.update(|_, cx| {
            assert!(panel.read(cx).state().frames_available());
            let opts = panel.read(cx).panel_options(cx);
            assert!(opts[0].radio && opts[1].radio);
            assert!(opts[0].checked && !opts[1].checked);

            panel.update(cx, |p, cx| {
                assert!(p.choose_panel_option("panelOptions_showFrames", cx));
            });
            assert!(panel.read(cx).state().show_frames());
            let opts = panel.read(cx).panel_options(cx);
            assert!(!opts[0].checked && opts[1].checked);
            assert!(
                cx.global::<SettingsHandle>()
                    .0
                    .read(cx)
                    .boolean(ids::EDITOR_TIMES_TO_FRAMES_SWITCH, WindowId(0))
            );
            assert_eq!(panel.read(cx).time_field(TimeFieldRole::Start).text, start);
            assert_eq!(panel.read(cx).time_field(TimeFieldRole::End).text, end);
            assert_eq!(
                panel.read(cx).time_field(TimeFieldRole::Duration).text,
                duration
            );
            assert_eq!(
                panel.read(cx).time_field(TimeFieldRole::Start).form,
                TimeFieldForm::Number
            );

            panel.update(cx, |p, cx| {
                p.time_field_mut(TimeFieldRole::Start).bells = 0;
                p.time_field_mut(TimeFieldRole::Start).select(0, 0);
                p.type_into_time_field(TimeFieldRole::Start, ":x", cx);
            });
            assert_eq!(panel.read(cx).time_field(TimeFieldRole::Start).text, start);
            assert_eq!(panel.read(cx).time_field(TimeFieldRole::Start).bells, 2);

            panel.update(cx, |p, cx| {
                p.time_field_mut(TimeFieldRole::Start).select_all();
                p.type_into_time_field(TimeFieldRole::Start, typed, cx);
                p.commit_from_field(true, cx);
            });
            assert_eq!(
                active_session(cx)
                    .read(cx)
                    .document()
                    .lines()
                    .next()
                    .unwrap()
                    .start
                    .value
                    .microseconds()
                    / 1000,
                typed_start_ms
            );

            panel.update(cx, |p, cx| {
                assert!(p.choose_panel_option("panelOptions_showTimes", cx));
            });
            assert!(!panel.read(cx).state().show_frames());
            assert!(
                !cx.global::<SettingsHandle>()
                    .0
                    .read(cx)
                    .boolean(ids::EDITOR_TIMES_TO_FRAMES_SWITCH, WindowId(0))
            );
        });

        set_bool_setting(vcx, ids::EDITOR_TIMES_TO_FRAMES_SWITCH, true);
        vcx.update(|_, cx| {
            assert!(panel.read(cx).state().show_frames());
            assert!(
                !panel
                    .read(cx)
                    .time_field(TimeFieldRole::Start)
                    .text
                    .contains(':')
            );
        });
        set_bool_setting(vcx, ids::EDITOR_TIMES_TO_FRAMES_SWITCH, false);
        vcx.update(|_, cx| {
            assert!(!panel.read(cx).state().show_frames());
        });
    }
}

// parity: ShellTest::enterOnTheLastLineAppendsOne
#[gpui::test]
fn enter_on_the_last_line_appends_one(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(
        vcx,
        &styled_script(
            "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,first\n\
             Dialogue: 0,0:00:02.00,0:00:04.00,Default,,0,0,0,,second\n",
        ),
        1,
    );

    vcx.update(|window, cx| {
        assert_eq!(panel.read(cx).original_input().read(cx).content(), "second");
        panel.update(cx, |p, cx| p.commit(true, cx));
        let s = active_session(cx);
        assert_eq!(s.read(cx).document().lines().count(), 3);
        assert_eq!(panel.read(cx).original_input().read(cx).content(), "");
        assert_eq!(
            panel.read(cx).time_field(TimeFieldRole::Start).text,
            "0:00:04.00"
        );
        assert_eq!(
            panel.read(cx).time_field(TimeFieldRole::End).text,
            "0:00:09.00"
        );
        assert!(panel.update(cx, |p, cx| p.undo_in_editor(window, cx)));
        assert_eq!(s.read(cx).document().lines().count(), 2);
    });
}

// parity: ShellTest::enterOnTheLastMicroDvdLineCountsFrames
#[gpui::test]
fn enter_on_the_last_micro_dvd_line_counts_frames(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    for with_rate in [true, false] {
        let rate = with_rate.then_some(FrameRate {
            numerator: 24000,
            denominator: 1001,
            provenance: Provenance::Exact,
        });
        open_non_ass(
            vcx,
            SubtitleFormat::MicroDvd,
            rate,
            vec![
                make_frame_line(10, 20, "abc|def"),
                make_frame_line(30, 40, "x"),
            ],
        );

        vcx.update(|_, cx| {
            panel.update(cx, |p, cx| {
                p.next_line(1, cx);
                p.commit(true, cx);
            });
            let s = active_session(cx);
            let lines: Vec<_> = s.read(cx).document().lines().collect();
            assert_eq!(lines.len(), 3);
            assert_eq!(lines[2].start_frame, Some(40));
            assert_eq!(lines[2].end_frame, if with_rate { Some(160) } else { None });
        });
    }
}

// parity: ShellTest::lineEditorTabsThroughEveryFieldWithoutScrolling
#[gpui::test]
fn line_editor_tabs_through_every_field_without_scrolling(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(vcx, TRANSLATION_ASS, 0);

    vcx.update(|window, cx| {
        panel.update(cx, |p, cx| {
            p.focus_field(EditorFocusField::Start, Some(window), cx);
        });
        let mut reached = vec![EditorFocusField::Start.name()];
        for _ in 0..30 {
            let next = panel.update(cx, |p, cx| p.tab_next(Some(window), cx));
            if next == EditorFocusField::Start {
                break;
            }
            reached.push(next.name());
        }
        for name in [
            "layerField",
            "endField",
            "durationField",
            "styleChoice",
            "styleEditButton",
            "commentBox",
            "actorBox",
            "marginLeftField",
            "marginRightField",
            "marginVerticalField",
            "effectBox",
        ] {
            assert!(reached.contains(&name), "missing {name} in {reached:?}");
        }

        panel.update(cx, |p, cx| {
            p.focus_field(EditorFocusField::Start, Some(window), cx);
            let prev = p.tab_prev(Some(window), cx);
            assert_eq!(prev, EditorFocusField::TranslationText);
        });
        let min_h = panel.read(cx).minimum_panel_height();
        assert!(min_h > 90.0);
        panel.update(cx, |p, cx| p.set_panel_size(900.0, min_h, cx));
        assert!(panel.read(cx).panel_size().1 >= min_h - 0.5);
    });
}

// parity: ShellTest::lineEditorShowsEveryFieldAtEachStepsMinimum
#[gpui::test]
fn line_editor_shows_every_field_at_each_steps_minimum(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    for translation in [false, true] {
        let script = if translation {
            TRANSLATION_ASS.to_owned()
        } else {
            styled_script(
                "Dialogue: 0,0:01:12.48,0:01:16.02,Default,Mika,0,0,0,,The last train leaves at noon.\n",
            )
        };
        open_ass(vcx, &script, 0);

        for (step_name, expected_rows) in [("wide", 2usize), ("medium", 3usize), ("narrow", 4usize)]
        {
            vcx.update(|_, cx| {
                let probe = panel.read(cx).inspector_layout();
                let target_w = match step_name {
                    "wide" => probe.wide_minimum + 16.0,
                    "medium" => probe.medium_minimum + 16.0,
                    _ => probe.narrow_minimum + 16.0,
                };
                panel.update(cx, |p, cx| p.set_panel_size(target_w, 10.0, cx));
                let layout = panel.read(cx).inspector_layout();
                assert_eq!(layout.step.as_str(), step_name);
                let orders = layout.row_orders();
                assert_eq!(orders.len(), expected_rows);
                if step_name == "wide" {
                    assert_eq!(
                        orders,
                        vec![
                            "start,end,duration,style",
                            "comment,layer,actor,effect,margins"
                        ]
                    );
                }
                if step_name == "narrow" {
                    assert_eq!(
                        orders,
                        vec![
                            "start,end,duration",
                            "style,actor",
                            "layer,effect,comment",
                            "margins"
                        ]
                    );
                }
                for p in &layout.placements {
                    assert!(p.height >= INSPECTOR_CONTROL_HEIGHT - 0.5);
                }
            });
        }
    }
}

// parity: ShellTest::lineEditorRowsAtTheDefaultSizes
#[gpui::test]
fn line_editor_rows_at_the_default_sizes(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(
        vcx,
        &styled_script("Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,first\n"),
        0,
    );

    vcx.update(|_, cx| {
        panel.update(cx, |p, cx| p.set_panel_size(1366.0, 260.0, cx));
        let layout = panel.read(cx).inspector_layout();
        assert_eq!(layout.step, InspectorStep::Wide);
        for p in &layout.placements {
            assert!((p.height - 24.0).abs() < 0.01);
        }
        let body = 13.0_f32;
        assert!((inspector_label_font_pt(body) - 12.0).abs() < 0.01);
        assert!((inspector_label_font_pt(8.0) - 8.0).abs() < 0.01);
    });
}

// parity: ShellTest::lineEditorMinimumFitsEveryPreset
#[gpui::test]
fn line_editor_minimum_fits_every_preset(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    for translation in [false, true] {
        let script = if translation {
            TRANSLATION_ASS.to_owned()
        } else {
            styled_script("Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,first\n")
        };
        open_ass(vcx, &script, 0);

        for preset_width in [1280.0_f32, 920.0, 640.0, 520.0, 420.0] {
            vcx.update(|_, cx| {
                panel.update(cx, |p, cx| p.set_panel_size(preset_width, 320.0, cx));
                let (w, h) = panel.read(cx).panel_size();
                let min_w = panel.read(cx).inspector_layout().minimum_panel_width();
                let min_h = panel.read(cx).minimum_panel_height();
                assert!(w >= min_w - 0.5 && h >= min_h - 0.5);
                let step = panel.read(cx).inspector_layout().step;
                assert!(matches!(
                    step,
                    InspectorStep::Wide | InspectorStep::Medium | InspectorStep::Narrow
                ));
            });
        }
    }
}

// parity: ShellTest::tabMovesOutOfTheLineEditorTextFields
#[gpui::test]
fn tab_moves_out_of_the_line_editor_text_fields(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(vcx, TRANSLATION_ASS, 0);

    vcx.update(|window, cx| {
        let orig_before = panel
            .read(cx)
            .original_input()
            .read(cx)
            .content()
            .to_owned();
        let trans_before = panel
            .read(cx)
            .translation_input()
            .read(cx)
            .content()
            .to_owned();

        panel.update(cx, |p, cx| {
            p.focus_field(EditorFocusField::LineText, Some(window), cx);
            assert_eq!(
                p.tab_next(Some(window), cx),
                EditorFocusField::TranslationText
            );
            assert_eq!(p.tab_next(Some(window), cx), EditorFocusField::Start);
            assert_eq!(
                p.tab_prev(Some(window), cx),
                EditorFocusField::TranslationText
            );
            assert_eq!(p.tab_prev(Some(window), cx), EditorFocusField::LineText);
        });

        assert_eq!(
            panel.read(cx).original_input().read(cx).content(),
            orig_before
        );
        assert_eq!(
            panel.read(cx).translation_input().read(cx).content(),
            trans_before
        );
    });
}

// parity: ShellTest::editableComboBoxesUseTheTextMenu
#[gpui::test]
fn editable_combo_boxes_use_the_text_menu(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(
        vcx,
        &styled_script("Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,first\n"),
        0,
    );

    vcx.update(|window, cx| {
        panel.update(cx, |p, cx| {
            p.focus_field(EditorFocusField::Actor, None, cx);
            p.open_field_context_menu(cx);
        });
        assert!(panel.read(cx).context_menu().open);
        panel.update(cx, |p, cx| p.close_context_menu(cx));
        assert!(!panel.read(cx).context_menu().open);

        cx.write_to_clipboard(ClipboardItem::new_string(String::new()));
        panel.update(cx, |p, cx| {
            p.set_actor_edit_text("Narrator", cx);
            p.open_field_context_menu(cx);
            p.trigger_text_menu_action(TextMenuAction::Copy, window, cx);
        });
        assert_eq!(
            cx.read_from_clipboard()
                .and_then(|item| item.text())
                .as_deref(),
            Some("Narrator")
        );
    });
}

// parity: ShellTest::lineInspectorBoxesTakeTypingAfterAClick
#[gpui::test]
fn line_inspector_boxes_take_typing_after_a_click(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(
        vcx,
        &styled_script("Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,first\n"),
        0,
    );

    vcx.update(|_, cx| {
        panel.update(cx, |p, cx| {
            p.click_combo_arrow(EditorFocusField::Actor, cx);
            assert!(p.combo_dropdown_open(EditorFocusField::Actor));
            assert_eq!(p.focused_field(), EditorFocusField::Actor);
            p.set_actor_edit_text("Mika", cx);
        });
        assert_eq!(panel.read(cx).actor_edit_text(), "Mika");

        panel.update(cx, |p, cx| {
            p.click_combo_arrow(EditorFocusField::Effect, cx);
            assert!(p.combo_dropdown_open(EditorFocusField::Effect));
            assert_eq!(p.focused_field(), EditorFocusField::Effect);
            p.set_effect_edit_text("Banner;0", cx);
        });
        assert_eq!(panel.read(cx).effect_edit_text(), "Banner;0");
    });
}
