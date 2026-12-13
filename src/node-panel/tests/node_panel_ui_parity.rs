mod add {
    use std::fs;
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    use hikari_ass::load_ass;
    use hikari_document::DocumentSession;
    use hikari_i18n::I18n;
    use hikari_node_panel::{
        AddNodePopupState, AddPopupMode, AddPopupRowKind, DroppedWireOrigin, NodeEffectsController,
        NodeLibraryDialogState,
    };
    use hikari_seams::{TextExtents, TextMeasurePort, TextMeasureStyle};

    const KARAOKE_ASS: &str = "\
[Script Info]
ScriptType: v4.00+
PlayResX: 1280
PlayResY: 720

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,0,2,20,20,20,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,karaoke,{\\k50}Hel{\\k50}lo {\\k100}world
";

    struct FakeMeasure;
    impl TextMeasurePort for FakeMeasure {
        fn measure(&self, style: &TextMeasureStyle, text: &str) -> Option<TextExtents> {
            Some(TextExtents {
                width: text.chars().count() as f64 * (style.font_size * 0.5),
                height: style.font_size,
                descent: style.font_size * 0.2,
                ext_lead: 0.0,
            })
        }
    }

    fn temp_dir(prefix: &str) -> PathBuf {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("hikari-node-add-{prefix}-{ts}-{n}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn setup() -> (DocumentSession, NodeEffectsController, PathBuf) {
        let dir = temp_dir("lib");
        let mut session = DocumentSession::from_loaded(load_ass(KARAOKE_ASS.as_bytes()));
        let mut ctrl = NodeEffectsController::new();
        ctrl.set_editable(true);
        ctrl.set_i18n(I18n::bundled());
        ctrl.set_measure(Some(Arc::new(FakeMeasure)));
        ctrl.set_library_folder(dir.join("user"));
        ctrl.set_shown(true, Some(&mut session));
        assert!(ctrl.new_graph(&mut session));
        (session, ctrl, dir)
    }

    // parity: NodeAddTests::anEmptyQueryListsRecentThenEveryCategoryOpen
    #[test]
    fn an_empty_query_lists_recent_then_every_category_open() {
        let (session, mut ctrl, dir) = setup();
        let _ = ctrl.add_node("math.random", 0.0, 0.0, None, None, &session);
        let mut popup = AddNodePopupState::default();
        popup.open_at((40.0, 40.0), None, "", &ctrl);
        let rows = popup.rows(&ctrl);
        assert_eq!(rows[0].kind, AddPopupRowKind::Heading);
        assert_eq!(rows[0].title, "Recently added");
        assert_eq!(rows[1].node_type.as_deref(), Some("math.random"));
        let headings = rows
            .iter()
            .filter(|r| r.kind == AddPopupRowKind::Heading)
            .count();
        assert!(headings >= 6);
        assert_eq!(popup.current(&ctrl).unwrap().title, rows[1].title);
        assert_eq!(popup.preview(&ctrl).unwrap().title, rows[1].title);
        assert_eq!(popup.lead_text(&ctrl), "Adds at the pointer");
        assert!(popup.shows_keys_hint());
        popup.move_down(&ctrl);
        assert_eq!(popup.current(&ctrl).unwrap().kind, AddPopupRowKind::Node);
        let _ = fs::remove_dir_all(dir);
    }

    // parity: NodeAddTests::chipsFilterAndTabMovesToTheNextOne
    #[test]
    fn chips_filter_and_tab_moves_to_the_next_one() {
        let (_session, ctrl, dir) = setup();
        let mut popup = AddNodePopupState::default();
        popup.open_at((0.0, 0.0), None, "", &ctrl);
        popup.set_chip("colour", &ctrl);
        assert_eq!(popup.chip, "colour");
        assert_eq!(popup.current(&ctrl).unwrap().kind, AddPopupRowKind::Node);
        for r in popup.rows(&ctrl) {
            if r.kind == AddPopupRowKind::Node {
                assert_eq!(r.category, "colours");
            }
        }
        popup.next_chip(&ctrl);
        assert_eq!(popup.chip, "tags");
        assert_eq!(popup.current(&ctrl).unwrap().kind, AddPopupRowKind::Node);
        popup.prev_chip(&ctrl);
        assert_eq!(popup.chip, "colour");
        let _ = fs::remove_dir_all(dir);
    }

    // parity: NodeAddTests::typingFindsNodesByNameOrSummary
    #[test]
    fn typing_finds_nodes_by_name_or_summary() {
        let (_session, ctrl, dir) = setup();
        let mut popup = AddNodePopupState::default();
        popup.open_at((0.0, 0.0), None, "", &ctrl);
        popup.set_query("fade", &ctrl);
        let count = popup.result_count(&ctrl);
        assert!(count > 0);
        for r in popup.rows(&ctrl) {
            assert!(
                r.title.to_ascii_lowercase().contains("fade")
                    || r.summary.to_ascii_lowercase().contains("fade")
            );
        }
        assert!(popup.lead_text(&ctrl).starts_with(&count.to_string()));
        let _ = fs::remove_dir_all(dir);
    }

    // parity: NodeAddTests::aSummaryShowsItsCodeAsCodeAndReadsWithoutBackticks
    #[test]
    fn a_summary_shows_its_code_as_code_and_reads_without_backticks() {
        let (_session, ctrl, dir) = setup();
        let mut popup = AddNodePopupState::default();
        popup.open_at((0.0, 0.0), None, "", &ctrl);
        popup.set_query("transform", &ctrl);
        let preview = popup.preview(&ctrl).unwrap();
        assert_eq!(preview.title, "Transform");
        assert!(!preview.summary_plain.contains('`'));
        let code_spans = preview
            .summary_segments
            .iter()
            .filter(|s| s.is_code)
            .count();
        assert!(code_spans >= 1);
        assert!(preview.summary_plain.contains("\\t"));
        let _ = fs::remove_dir_all(dir);
    }

    // parity: NodeAddTests::aNameMatchRanksAboveADescriptionOnlyMatch
    #[test]
    fn a_name_match_ranks_above_a_description_only_match() {
        let (_session, ctrl, dir) = setup();
        let mut popup = AddNodePopupState::default();
        popup.open_at((0.0, 0.0), None, "", &ctrl);
        popup.set_query("ran", &ctrl);
        let rows = popup.rows(&ctrl);
        let is_named = |r: &hikari_node_panel::AddPopupRow| {
            r.title.to_ascii_lowercase().contains("ran")
                || r.node_type
                    .as_deref()
                    .is_some_and(|t| t.to_ascii_lowercase().contains("ran"))
        };
        let first_unnamed = rows.iter().position(|r| !is_named(r)).unwrap();
        assert!(first_unnamed > 0);
        assert!(rows[first_unnamed..].iter().all(|r| !is_named(r)));
        assert!(is_named(&popup.current(&ctrl).unwrap()));
        assert!(
            rows[first_unnamed..]
                .iter()
                .all(|r| r.trailing_hint.ends_with("in its description"))
        );
        let _ = fs::remove_dir_all(dir);
    }

    // parity: NodeAddTests::aDroppedWireKeepsTheNodesThatTakeIt
    #[test]
    fn a_dropped_wire_keeps_the_nodes_that_take_it() {
        let (session, mut ctrl, dir) = setup();
        let random = ctrl
            .add_node("math.random", 0.0, 0.0, None, None, &session)
            .unwrap();
        let mut popup = AddNodePopupState::default();
        popup.open_at(
            (300.0, 200.0),
            Some(DroppedWireOrigin {
                from_node: random.clone(),
                from_port: "value".to_owned(),
                port_type: "Number".to_owned(),
            }),
            "",
            &ctrl,
        );
        let rows = popup.rows(&ctrl);
        assert_eq!(
            rows[0].title,
            format!("Nodes with a Number input, for {random} › value")
        );
        let fits = ctrl.inputs_taking("Number");
        for r in &rows[1..] {
            assert!(fits.contains_key(r.node_type.as_deref().unwrap()));
        }
        assert!(!popup.shows_chips());
        let before_nodes = ctrl.nodes().len();
        let before_wires = ctrl.wires().len();
        assert!(popup.accept(false, &mut ctrl, &session).is_some());
        assert!(!popup.open);
        assert_eq!(ctrl.nodes().len(), before_nodes + 1);
        assert_eq!(ctrl.wires().len(), before_wires + 1);
        let _ = fs::remove_dir_all(dir);
    }

    // parity: NodeAddTests::insertingIntoAWireKeepsTheNodesThatFitBothEnds
    #[test]
    fn inserting_into_a_wire_keeps_the_nodes_that_fit_both_ends() {
        let (session, mut ctrl, dir) = setup();
        let random = ctrl
            .add_node("math.random", 0.0, 0.0, None, None, &session)
            .unwrap();
        let transform = ctrl
            .add_node("tags.transform", 300.0, 0.0, None, None, &session)
            .unwrap();
        assert!(
            ctrl.connect_ports(&random, "value", &transform, "accel", &session)
                .is_none()
        );
        let wire = ctrl
            .wires()
            .into_iter()
            .find(|w| w.from_node == random)
            .unwrap();
        let mut popup = AddNodePopupState::default();
        popup.open_for_insert((200.0, 100.0), wire, &ctrl);
        let rows = popup.rows(&ctrl);
        assert_eq!(
            rows[0].title,
            format!("Nodes that fit {random} › value → {transform} › accel")
        );
        let feeding = ctrl.outputs_feeding(&transform, "accel");
        assert!(rows.len() > 1);
        for r in &rows[1..] {
            assert!(feeding.contains_key(r.node_type.as_deref().unwrap()));
        }
        assert!(matches!(popup.mode, AddPopupMode::InsertIntoWire(_)));
        assert!(popup.accept(true, &mut ctrl, &session).is_some());
        assert!(!popup.open);
        let _ = fs::remove_dir_all(dir);
    }

    // parity: NodeAddTests::shiftEnterAddsAndKeepsThePopupOpen
    #[test]
    fn shift_enter_adds_and_keeps_the_popup_open() {
        let (session, mut ctrl, dir) = setup();
        let mut popup = AddNodePopupState::default();
        popup.open_at((100.0, 100.0), None, "", &ctrl);
        popup.set_query("random", &ctrl);
        let before = ctrl.nodes().len();
        assert!(popup.accept(true, &mut ctrl, &session).is_some());
        assert_eq!(ctrl.nodes().len(), before + 1);
        assert!(popup.open);
        assert!(popup.query.is_empty());
        assert_eq!(popup.at, (124.0, 124.0));
        popup.set_query("random", &ctrl);
        assert!(popup.accept(false, &mut ctrl, &session).is_some());
        assert!(!popup.open);
        assert_eq!(ctrl.nodes().len(), before + 2);
        let _ = fs::remove_dir_all(dir);
    }

    // parity: NodeAddTests::aSnippetGoesInAsOneGroup
    #[test]
    fn a_snippet_goes_in_as_one_group() {
        let (mut session, mut ctrl, dir) = setup();
        let _ = ctrl.add_node("math.random", 0.0, 0.0, None, None, &session);
        ctrl.commit(&mut session);
        assert!(ctrl.rename_graph("Sparkle", &mut session));
        assert!(ctrl.save_to_library("user", &mut session));
        assert!(ctrl.new_graph(&mut session));
        let before = ctrl.nodes().len();

        let mut popup = AddNodePopupState::default();
        popup.open_at((100.0, 100.0), None, "", &ctrl);
        popup.set_query("sparkle", &ctrl);
        assert_eq!(popup.current(&ctrl).unwrap().kind, AddPopupRowKind::Snippet);
        assert_eq!(popup.preview(&ctrl).unwrap().title, "Sparkle");
        assert!(popup.accept(false, &mut ctrl, &session).is_some());
        assert!(!popup.open);
        assert_eq!(ctrl.selection(), &["Sparkle".to_owned()]);
        assert_eq!(ctrl.nodes().len(), before + 1);
        let _ = fs::remove_dir_all(dir);
    }

    // parity: NodeAddTests::manageLibraryShowsBothTiersAndAMoveClashOffersRename
    #[test]
    fn manage_library_shows_both_tiers_and_a_move_clash_offers_rename() {
        let (mut session, mut ctrl, dir) = setup();
        let proj_root = dir.join("project-root");
        fs::create_dir_all(&proj_root).unwrap();
        ctrl.set_project_folder(Some(&proj_root));
        let _ = ctrl.add_node("math.random", 0.0, 0.0, None, None, &session);
        ctrl.commit(&mut session);
        assert!(ctrl.rename_graph("Sparkle", &mut session));
        assert!(ctrl.save_to_library("user", &mut session));
        assert!(ctrl.save_to_library("project", &mut session));
        assert!(ctrl.rename_graph("Rain", &mut session));
        assert!(ctrl.save_to_library("user", &mut session));

        let mut dlg = NodeLibraryDialogState::default();
        assert_eq!(dlg.rows(&ctrl).len(), 3);
        dlg.select("user", "Sparkle");
        assert_eq!(dlg.move_button_label(), "Move to project");
        assert!(!dlg.move_selected(&ctrl));
        assert_eq!(
            dlg.problem.as_deref(),
            Some("This project already has “Sparkle”. Rename one of them, then move it.")
        );
        assert!(dlg.offer_rename);
        dlg.begin_rename();
        assert!(dlg.renaming);
        assert!(ctrl.library_holds("user", "Sparkle"));

        dlg.select("user", "Rain");
        assert!(dlg.move_selected(&ctrl));
        assert!(ctrl.library_holds("project", "Rain"));
        assert!(!ctrl.library_holds("user", "Rain"));
        let _ = fs::remove_dir_all(dir);
    }

    // parity: NodeAddTests::aSnippetsPreviewSaysWhereItIsAndHowManyNodes
    #[test]
    fn a_snippets_preview_says_where_it_is_and_how_many_nodes() {
        let (mut session, mut ctrl, dir) = setup();
        let _ = ctrl.add_node("math.random", 0.0, 0.0, None, None, &session);
        ctrl.commit(&mut session);
        assert!(ctrl.rename_graph("Sparkle", &mut session));
        assert!(ctrl.save_to_library("user", &mut session));
        let nodes = ctrl.snippet_node_count("user", "Sparkle");
        assert!(nodes > 1);
        let mut popup = AddNodePopupState::default();
        popup.open_at((0.0, 0.0), None, "", &ctrl);
        popup.set_query("sparkle", &ctrl);
        let preview = popup.preview(&ctrl).unwrap();
        assert_eq!(
            preview.summary_plain,
            format!("Saved in your library. Its {nodes} nodes go in as one group.")
        );
        let _ = fs::remove_dir_all(dir);
    }

    // parity: NodeAddTests::aTallPreviewScrollsInsideThePopup
    #[test]
    fn a_tall_preview_scrolls_inside_the_popup() {
        let (_session, ctrl, dir) = setup();
        let mut popup = AddNodePopupState::default();
        popup.open_at((0.0, 0.0), None, "", &ctrl);
        popup.set_query("particles", &ctrl);
        assert_eq!(
            popup.current(&ctrl).unwrap().node_type.as_deref(),
            Some("units.particles")
        );
        let preview = popup.preview(&ctrl).unwrap();
        assert!(preview.scrolls());
        assert!(preview.content_height > preview.viewport_height);
        let _ = fs::remove_dir_all(dir);
    }

    // parity: NodeAddTests::insertingSaysWhereTheNodeGoes
    #[test]
    fn inserting_says_where_the_node_goes() {
        let (session, mut ctrl, dir) = setup();
        let random = ctrl
            .add_node("math.random", 0.0, 0.0, None, None, &session)
            .unwrap();
        let transform = ctrl
            .add_node("tags.transform", 300.0, 0.0, None, None, &session)
            .unwrap();
        assert!(
            ctrl.connect_ports(&random, "value", &transform, "accel", &session)
                .is_none()
        );
        let wire = ctrl
            .wires()
            .into_iter()
            .find(|w| w.from_node == random)
            .unwrap();
        let mut popup = AddNodePopupState::default();
        popup.open_for_insert((200.0, 100.0), wire, &ctrl);
        assert_eq!(
            popup.lead_text(&ctrl),
            format!("Inserts between {random} › value and {transform} › accel")
        );
        let _ = fs::remove_dir_all(dir);
    }
}

mod canvas {
    use std::sync::{Arc, Mutex};

    use gpui::{Keystroke, Modifiers};
    use hikari_ass::load_ass;
    use hikari_document::DocumentSession;
    use hikari_i18n::I18n;
    use hikari_node_panel::{
        CARD_TITLE_HEIGHT, CanvasWireItem, ContextMenuKind, FrameResizeEdge, MINIMAP_HEIGHT,
        MINIMAP_WIDTH, NodeCanvasState, NodeEffectsController, RectF, TRUST_BAR_HEIGHT,
        card_height, card_rect, card_width, frame_rect, output_point, wire_ends, wire_point,
    };
    use hikari_seams::{TextExtents, TextMeasurePort, TextMeasureStyle};
    use serde_json::json;

    const KARAOKE_ASS: &str = "\
[Script Info]
ScriptType: v4.00+
PlayResX: 1280
PlayResY: 720

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,0,2,20,20,20,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,karaoke,{\\k50}Hel{\\k50}lo {\\k100}world
";

    struct FakeMeasure;
    impl TextMeasurePort for FakeMeasure {
        fn measure(&self, style: &TextMeasureStyle, text: &str) -> Option<TextExtents> {
            Some(TextExtents {
                width: text.chars().count() as f64 * (style.font_size * 0.5),
                height: style.font_size,
                descent: style.font_size * 0.2,
                ext_lead: 0.0,
            })
        }
    }

    fn setup() -> (DocumentSession, NodeEffectsController, NodeCanvasState) {
        let mut session = DocumentSession::from_loaded(load_ass(KARAOKE_ASS.as_bytes()));
        let mut ctrl = NodeEffectsController::new();
        ctrl.set_editable(true);
        ctrl.set_i18n(I18n::bundled());
        ctrl.set_measure(Some(Arc::new(FakeMeasure)));
        ctrl.set_shown(true, Some(&mut session));
        assert!(ctrl.new_graph(&mut session));
        (session, ctrl, NodeCanvasState::default())
    }

    fn ks(key: &str, control: bool, shift: bool) -> Keystroke {
        Keystroke {
            modifiers: Modifiers {
                control,
                shift,
                alt: false,
                platform: false,
                function: false,
            },
            key: key.to_owned(),
            key_char: None,
        }
    }

    fn pos_of(ctrl: &NodeEffectsController, id: &str) -> Option<(f64, f64)> {
        ctrl.nodes()
            .into_iter()
            .find(|n| n.id == id)
            .map(|n| (n.x, n.y))
    }

    fn wire_into(ctrl: &NodeEffectsController, node: &str, port: &str) -> Option<CanvasWireItem> {
        ctrl.wires()
            .into_iter()
            .find(|w| w.to_node == node && w.to_port == port)
    }

    fn wire_two(
        session: &mut DocumentSession,
        ctrl: &mut NodeEffectsController,
        canvas: &mut NodeCanvasState,
    ) -> (String, String) {
        let from = ctrl
            .add_node("values.number", 4500.0, 5000.0, None, None, session)
            .unwrap();
        let to = ctrl
            .add_node("math.calculate", 5000.0, 5000.0, None, None, session)
            .unwrap();
        assert!(
            ctrl.connect_ports(&from, "value", &to, "a", session)
                .is_none()
        );
        ctrl.commit(session);
        canvas.zoom = 1.0;
        canvas.centre_on(&to, ctrl);
        (from, to)
    }

    fn near(a: (f64, f64), b: (f64, f64)) -> bool {
        ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt() <= 2.0
    }

    // parity: NodeCanvasTests::boundKeysAreClaimedAheadOfGlobalShortcuts
    #[test]
    fn bound_keys_are_claimed_ahead_of_global_shortcuts() {
        let (_session, ctrl, canvas) = setup();
        assert!(canvas.claims_key(&ks("g", true, false), &ctrl));
        assert!(canvas.claims_key(&ks("left", false, false), &ctrl));
        assert!(canvas.claims_key(&ks("home", false, false), &ctrl));
        assert!(!canvas.claims_key(&ks("s", true, false), &ctrl));
        assert!(!canvas.claims_key(&ks("escape", false, false), &ctrl));
    }

    // parity: NodeCanvasTests::selectAllGroupAndGoInAndOut
    #[test]
    fn select_all_group_and_go_in_and_out() {
        let (mut session, mut ctrl, mut canvas) = setup();
        let a = ctrl
            .add_node("math.random", 0.0, 0.0, None, None, &session)
            .unwrap();
        let b = ctrl
            .add_node("math.random", 200.0, 0.0, None, None, &session)
            .unwrap();
        ctrl.commit(&mut session);
        assert!(canvas.handle_key(&ks("a", true, false), &mut ctrl, &mut session));
        assert_eq!(ctrl.selection().len(), ctrl.nodes().len());
        assert!(ctrl.selection().contains(&a) && ctrl.selection().contains(&b));

        ctrl.set_selection(vec![a.clone(), b]);
        assert!(canvas.handle_key(&ks("g", true, false), &mut ctrl, &mut session));
        assert!(pos_of(&ctrl, &a).is_none());
        let grp = ctrl.selected().unwrap().to_owned();
        assert!(canvas.handle_key(&ks("enter", false, false), &mut ctrl, &mut session));
        assert_eq!(ctrl.path(), std::slice::from_ref(&grp));
        assert!(canvas.handle_key(&ks("backspace", false, false), &mut ctrl, &mut session));
        assert!(ctrl.path().is_empty());
    }

    // parity: NodeCanvasTests::deleteRemovesTheSelection
    #[test]
    fn delete_removes_the_selection() {
        let (mut session, mut ctrl, mut canvas) = setup();
        let a = ctrl
            .add_node("math.random", 0.0, 0.0, None, None, &session)
            .unwrap();
        ctrl.commit(&mut session);
        ctrl.set_selection(vec![a.clone()]);
        assert!(canvas.handle_key(&ks("delete", false, false), &mut ctrl, &mut session));
        assert!(pos_of(&ctrl, &a).is_none());
    }

    // parity: NodeCanvasTests::arrowsPickTheNearestNodeAndCtrlArrowsMoveIt
    #[test]
    fn arrows_pick_the_nearest_node_and_ctrl_arrows_move_it() {
        let (mut session, mut ctrl, mut canvas) = setup();
        let left = ctrl
            .add_node("math.random", 5000.0, 5000.0, None, None, &session)
            .unwrap();
        let right = ctrl
            .add_node("math.random", 5300.0, 5000.0, None, None, &session)
            .unwrap();
        ctrl.commit(&mut session);
        ctrl.set_selection(vec![left.clone()]);
        assert!(canvas.handle_key(&ks("right", false, false), &mut ctrl, &mut session));
        assert_eq!(ctrl.selected(), Some(right.as_str()));
        assert!(canvas.handle_key(&ks("left", false, false), &mut ctrl, &mut session));
        assert_eq!(ctrl.selected(), Some(left.as_str()));
        assert!(canvas.handle_key(&ks("down", true, false), &mut ctrl, &mut session));
        assert_eq!(pos_of(&ctrl, &left), Some((5000.0, 5020.0)));
    }

    // parity: NodeCanvasTests::zoomKeysFitAndFrame
    #[test]
    fn zoom_keys_fit_and_frame() {
        let (mut session, mut ctrl, mut canvas) = setup();
        let a = ctrl
            .add_node("math.random", 0.0, 0.0, None, None, &session)
            .unwrap();
        let _ = ctrl.add_node("math.random", 1600.0, 1200.0, None, None, &session);
        ctrl.commit(&mut session);
        assert!(canvas.handle_key(&ks("0", true, false), &mut ctrl, &mut session));
        assert!((canvas.zoom - 1.0).abs() < 1e-9);
        assert!(canvas.handle_key(&ks("=", true, false), &mut ctrl, &mut session));
        assert!((canvas.zoom - 1.25).abs() < 1e-9);
        assert!(canvas.handle_key(&ks("-", true, false), &mut ctrl, &mut session));
        assert!((canvas.zoom - 1.0).abs() < 1e-9);
        assert!(canvas.handle_key(&ks("home", false, false), &mut ctrl, &mut session));
        assert!(canvas.zoom < 0.5);
        ctrl.set_selection(vec![a]);
        assert!(canvas.handle_key(&ks("f", false, false), &mut ctrl, &mut session));
        assert!((canvas.zoom - 1.0).abs() < 1e-9);
    }

    // parity: NodeCanvasTests::aClickedWireIsSelectedAndDeleteDisconnectsIt
    #[test]
    fn a_clicked_wire_is_selected_and_delete_disconnects_it() {
        let (mut session, mut ctrl, mut canvas) = setup();
        let (from, to) = wire_two(&mut session, &mut ctrl, &mut canvas);
        let nodes = ctrl.nodes();
        let w = wire_into(&ctrl, &to, "a").unwrap();
        let pt = canvas.world_to_screen(wire_point(&w, &nodes, 0.15));
        assert!(canvas.click_wire(pt, &mut ctrl));
        assert!(canvas.selected_wire.is_some());
        assert!(ctrl.selection().is_empty());
        assert!(canvas.handle_key(&ks("delete", false, false), &mut ctrl, &mut session));
        assert!(wire_into(&ctrl, &to, "a").is_none());
        assert!(pos_of(&ctrl, &from).is_some());
    }

    // parity: NodeCanvasTests::thePlusOnAWirePutsTheChosenNodeInIt
    #[test]
    fn the_plus_on_a_wire_puts_the_chosen_node_in_it() {
        let (mut session, mut ctrl, mut canvas) = setup();
        let (from, to) = wire_two(&mut session, &mut ctrl, &mut canvas);
        let w = wire_into(&ctrl, &to, "a").unwrap();
        canvas.zoom = 0.15;
        canvas.hovered_wire = Some(w.clone());
        assert!(!canvas.wire_insert_plus_visible());
        canvas.zoom = 1.0;
        assert!(canvas.wire_insert_plus_visible());

        let mid = wire_point(&w, &ctrl.nodes(), 0.5);
        canvas.add_popup.open_for_insert(mid, w, &ctrl);
        canvas.add_popup.set_query("calculate", &ctrl);
        let calc = canvas.add_popup.accept(false, &mut ctrl, &session).unwrap();
        assert_eq!(wire_into(&ctrl, &calc, "a").unwrap().from_node, from);
        assert_eq!(wire_into(&ctrl, &to, "a").unwrap().from_node, calc);
    }

    // parity: NodeCanvasTests::aNodeDroppedOnAWireGoesIntoIt
    #[test]
    fn a_node_dropped_on_a_wire_goes_into_it() {
        let (mut session, mut ctrl, mut canvas) = setup();
        let (from, to) = wire_two(&mut session, &mut ctrl, &mut canvas);
        let calc = ctrl
            .add_node("math.calculate", 4850.0, 5300.0, None, None, &session)
            .unwrap();
        ctrl.commit(&mut session);
        let w = wire_into(&ctrl, &to, "a").unwrap();
        let mid = wire_point(&w, &ctrl.nodes(), 0.5);
        let cur = pos_of(&ctrl, &calc).unwrap();
        let dx = mid.0 - (cur.0 + 90.0);
        let dy = mid.1 - (cur.1 + 15.0);
        canvas.drag_selection(&calc, (dx, dy), &mut ctrl, &session);
        assert_eq!(wire_into(&ctrl, &to, "a").unwrap().from_node, calc);
        assert_eq!(wire_into(&ctrl, &calc, "a").unwrap().from_node, from);
    }

    // parity: NodeCanvasTests::rightClickOpensTheNodeMenuAndF2RenamesInPlace
    #[test]
    fn right_click_opens_the_node_menu_and_f2_renames_in_place() {
        let (mut session, mut ctrl, mut canvas) = setup();
        let (from, to) = wire_two(&mut session, &mut ctrl, &mut canvas);
        canvas.right_click_node(&to, &mut ctrl);
        assert_eq!(
            canvas.context_menu,
            ContextMenuKind::Node {
                node_id: to.clone()
            }
        );
        assert_eq!(ctrl.selection(), std::slice::from_ref(&to));
        assert!(canvas.handle_key(&ks("escape", false, false), &mut ctrl, &mut session));
        assert_eq!(canvas.context_menu, ContextMenuKind::None);

        assert!(canvas.handle_key(&ks("f2", false, false), &mut ctrl, &mut session));
        assert_eq!(canvas.renaming_node.as_deref(), Some(to.as_str()));
        canvas.set_rename_text(from.clone(), &ctrl);
        assert!(canvas.rename_problem.is_some());
        assert!(!canvas.handle_key(&ks("enter", false, false), &mut ctrl, &mut session));
        assert_eq!(canvas.renaming_node.as_deref(), Some(to.as_str()));

        canvas.set_rename_text("sum", &ctrl);
        assert!(canvas.handle_key(&ks("enter", false, false), &mut ctrl, &mut session));
        assert!(canvas.renaming_node.is_none());
        assert!(pos_of(&ctrl, "sum").is_some());
        assert_eq!(wire_into(&ctrl, "sum", "a").unwrap().from_node, from);

        assert!(canvas.begin_node_rename(&ctrl));
        assert!(canvas.handle_key(&ks("escape", false, false), &mut ctrl, &mut session));
        assert!(canvas.renaming_node.is_none());
        assert!(pos_of(&ctrl, "sum").is_some());
    }

    // parity: NodeCanvasTests::theMenuKeyOpensTheMenuForWhatIsSelected
    #[test]
    fn the_menu_key_opens_the_menu_for_what_is_selected() {
        let (mut session, mut ctrl, mut canvas) = setup();
        let (_from, to) = wire_two(&mut session, &mut ctrl, &mut canvas);
        ctrl.set_selection(Vec::new());
        assert!(canvas.handle_key(&ks("menu", false, false), &mut ctrl, &mut session));
        assert_eq!(canvas.context_menu, ContextMenuKind::Canvas);
        assert!(canvas.handle_key(&ks("escape", false, false), &mut ctrl, &mut session));
        ctrl.set_selection(vec![to.clone()]);
        assert!(canvas.handle_key(&ks("f10", false, true), &mut ctrl, &mut session));
        assert_eq!(canvas.context_menu, ContextMenuKind::Node { node_id: to });
    }

    // parity: NodeCanvasTests::aboutOpensTheGuideAtTheNode
    #[test]
    fn about_opens_the_guide_at_the_node() {
        let (mut session, mut ctrl, mut canvas) = setup();
        let opened = Arc::new(Mutex::new(String::new()));
        let opened_c = Arc::clone(&opened);
        ctrl.set_url_opener(Box::new(move |url| {
            *opened_c.lock().unwrap() = url.to_owned();
            true
        }));
        let (from, to) = wire_two(&mut session, &mut ctrl, &mut canvas);
        ctrl.set_selection(Vec::new());
        assert!(!canvas.claims_key(&ks("f1", false, false), &ctrl));
        assert!(!canvas.claims_key(&ks("f2", false, false), &ctrl));
        ctrl.set_selection(vec![from, to.clone()]);
        assert!(!canvas.claims_key(&ks("f1", false, false), &ctrl));
        assert!(!canvas.claims_key(&ks("f2", false, false), &ctrl));
        ctrl.set_selection(vec![to]);
        assert!(canvas.claims_key(&ks("f1", false, false), &ctrl));
        assert!(canvas.claims_key(&ks("f2", false, false), &ctrl));
        assert!(canvas.handle_key(&ks("f1", false, false), &mut ctrl, &mut session));
        assert!(opened.lock().unwrap().ends_with("#node-math-calculate"));
    }

    // parity: NodeCanvasTests::aBoxSelectsWhatItTouchesShiftAddsAndCtrlToggles
    #[test]
    fn a_box_selects_what_it_touches_shift_adds_and_ctrl_toggles() {
        let (mut session, mut ctrl, mut canvas) = setup();
        let a = ctrl
            .add_node("math.random", 5000.0, 5000.0, None, None, &session)
            .unwrap();
        let b = ctrl
            .add_node("math.random", 5300.0, 5000.0, None, None, &session)
            .unwrap();
        let c = ctrl
            .add_node("math.random", 5000.0, 5200.0, None, None, &session)
            .unwrap();
        ctrl.commit(&mut session);
        canvas.zoom = 1.0;
        canvas.centre_on(&a, &ctrl);
        let pan_before = (canvas.pan_x, canvas.pan_y);

        canvas.box_select(
            canvas.world_to_screen((4980.0, 4980.0)),
            canvas.world_to_screen((5310.0, 5010.0)),
            Modifiers::none(),
            &mut ctrl,
        );
        let mut sel = ctrl.selection().to_vec();
        sel.sort();
        let mut expected = vec![a.clone(), b];
        expected.sort();
        assert_eq!(sel, expected);
        assert_eq!((canvas.pan_x, canvas.pan_y), pan_before);

        canvas.box_select(
            canvas.world_to_screen((5290.0, 4980.0)),
            canvas.world_to_screen((5310.0, 5010.0)),
            Modifiers::control(),
            &mut ctrl,
        );
        assert_eq!(ctrl.selection(), std::slice::from_ref(&a));

        canvas.box_select(
            canvas.world_to_screen((4980.0, 5190.0)),
            canvas.world_to_screen((5010.0, 5210.0)),
            Modifiers::shift(),
            &mut ctrl,
        );
        let mut sel2 = ctrl.selection().to_vec();
        sel2.sort();
        let mut expected2 = vec![a, c];
        expected2.sort();
        assert_eq!(sel2, expected2);
    }

    // parity: NodeCanvasTests::middleDragAndSpaceDragPan
    #[test]
    fn middle_drag_and_space_drag_pan() {
        let (mut session, mut ctrl, mut canvas) = setup();
        let a = ctrl
            .add_node("math.random", 5000.0, 5000.0, None, None, &session)
            .unwrap();
        ctrl.commit(&mut session);
        canvas.zoom = 1.0;
        canvas.centre_on(&a, &ctrl);
        let x0 = canvas.pan_x;
        canvas.pan_by(60.0, 0.0);
        assert!((canvas.pan_x - (x0 + 60.0)).abs() < 1e-9);

        canvas.space_held = true;
        canvas.pan_by(40.0, 0.0);
        canvas.space_held = false;
        assert!((canvas.pan_x - (x0 + 100.0)).abs() < 1e-9);
        assert!(canvas.claims_key(&ks("space", false, false), &ctrl));
    }

    // parity: NodeCanvasTests::draggingASelectedNodeMovesTheSelection
    #[test]
    fn dragging_a_selected_node_moves_the_selection() {
        let (mut session, mut ctrl, mut canvas) = setup();
        let a = ctrl
            .add_node("math.random", 5000.0, 5000.0, None, None, &session)
            .unwrap();
        let b = ctrl
            .add_node("math.random", 5300.0, 5000.0, None, None, &session)
            .unwrap();
        let c = ctrl
            .add_node("math.random", 5000.0, 5400.0, None, None, &session)
            .unwrap();
        ctrl.commit(&mut session);
        ctrl.set_selection(vec![a.clone(), b.clone()]);
        canvas.drag_selection(&a, (40.0, 60.0), &mut ctrl, &session);
        assert_eq!(pos_of(&ctrl, &a), Some((5040.0, 5060.0)));
        assert_eq!(pos_of(&ctrl, &b), Some((5340.0, 5060.0)));
        assert_eq!(pos_of(&ctrl, &c), Some((5000.0, 5400.0)));

        ctrl.set_selection(vec![a.clone(), c.clone()]);
        assert!(canvas.handle_key(&ks("right", true, false), &mut ctrl, &mut session));
        assert_eq!(pos_of(&ctrl, &a), Some((5060.0, 5060.0)));
        assert_eq!(pos_of(&ctrl, &c), Some((5020.0, 5400.0)));
    }

    // parity: NodeCanvasTests::copyPasteAtThePointerAndDuplicate
    #[test]
    fn copy_paste_at_the_pointer_and_duplicate() {
        let (mut session, mut ctrl, mut canvas) = setup();
        let (from, to) = wire_two(&mut session, &mut ctrl, &mut canvas);
        ctrl.set_clipboard_text("plain text");
        assert!(!canvas.claims_key(&ks("v", true, false), &ctrl));
        ctrl.set_selection(Vec::new());
        assert!(!canvas.claims_key(&ks("c", true, false), &ctrl));

        ctrl.set_selection(vec![from.clone(), to.clone()]);
        assert!(canvas.claims_key(&ks("c", true, false), &ctrl));
        assert!(canvas.handle_key(&ks("c", true, false), &mut ctrl, &mut session));
        assert!(ctrl.can_paste());
        assert!(canvas.claims_key(&ks("v", true, false), &ctrl));

        canvas.pointer_screen = canvas.world_to_screen((5300.0, 5250.0));
        assert!(canvas.handle_key(&ks("v", true, false), &mut ctrl, &mut session));
        let pasted = ctrl.selection().to_vec();
        assert_eq!(pasted.len(), 2);
        assert!(near(pos_of(&ctrl, &pasted[0]).unwrap(), (5300.0, 5250.0)));
        assert_eq!(
            wire_into(&ctrl, &pasted[1], "a").unwrap().from_node,
            pasted[0]
        );

        assert!(canvas.handle_key(&ks("d", true, false), &mut ctrl, &mut session));
        let dup = ctrl.selection().to_vec();
        assert_eq!(dup.len(), 2);
        let p0 = pos_of(&ctrl, &pasted[0]).unwrap();
        let d0 = pos_of(&ctrl, &dup[0]).unwrap();
        assert!(near(d0, (p0.0 + 20.0, p0.1 + 20.0)));

        assert!(canvas.handle_key(&ks("x", true, false), &mut ctrl, &mut session));
        assert!(pos_of(&ctrl, &dup[0]).is_none());
    }

    // parity: NodeCanvasTests::theNodeAndCanvasMenusCopyAndPaste
    #[test]
    fn the_node_and_canvas_menus_copy_and_paste() {
        let (mut session, mut ctrl, mut canvas) = setup();
        let (_from, to) = wire_two(&mut session, &mut ctrl, &mut canvas);
        ctrl.set_selection(vec![to.clone()]);
        canvas.right_click_node(&to, &mut ctrl);
        assert!(ctrl.copy_selection());
        assert!(ctrl.can_paste());
        canvas.context_menu = ContextMenuKind::None;

        let empty = canvas.world_to_screen((5250.0, 5250.0));
        canvas.right_click_canvas(empty);
        assert_eq!(canvas.context_menu, ContextMenuKind::Canvas);
        let (wx, wy) = canvas.context_menu_world;
        let pasted = ctrl.paste(wx, wy, &session);
        assert_eq!(pasted.len(), 1);
        assert!(near(pos_of(&ctrl, &pasted[0]).unwrap(), (5250.0, 5250.0)));
    }

    // parity: NodeCanvasTests::theHeaderZoomsAndTheMinimapPans
    #[test]
    fn the_header_zooms_and_the_minimap_pans() {
        let (mut session, mut ctrl, mut canvas) = setup();
        let a = ctrl
            .add_node("math.random", 5000.0, 5000.0, None, None, &session)
            .unwrap();
        let _ = ctrl.add_node("math.random", 6000.0, 5600.0, None, None, &session);
        ctrl.commit(&mut session);
        canvas.zoom = 1.0;
        canvas.centre_on(&a, &ctrl);

        canvas.zoom_in();
        assert!((canvas.zoom - 1.25).abs() < 1e-9);
        canvas.zoom_out();
        canvas.zoom_out();
        assert!((canvas.zoom - 0.8).abs() < 1e-9);
        assert_eq!(canvas.zoom_percent_text(), "80 %");
        canvas.reset_zoom();
        assert!((canvas.zoom - 1.0).abs() < 1e-9);

        assert!(!canvas.minimap_shown);
        canvas.minimap_shown = true;
        assert_eq!((MINIMAP_WIDTH, MINIMAP_HEIGHT), (180.0, 120.0));
        let ((ox, oy), factor) = canvas.minimap_transform(&ctrl);
        let world = ((150.0 - ox) / factor, (90.0 - oy) / factor);
        canvas.click_minimap(150.0, 90.0, &ctrl);
        assert!(near(
            canvas.world_to_screen(world),
            (canvas.viewport_w * 0.5, canvas.viewport_h * 0.5)
        ));
    }

    // parity: NodeCanvasTests::cardsGrowInGridStepsToFitTheirLongestRow
    #[test]
    fn cards_grow_in_grid_steps_to_fit_their_longest_row() {
        let (mut session, mut ctrl, _canvas) = setup();
        let n = ctrl
            .add_node("values.text", 5000.0, 5000.0, None, None, &session)
            .unwrap();
        ctrl.commit(&mut session);
        let width_of =
            |c: &NodeEffectsController| card_width(c.nodes().iter().find(|x| x.id == n).unwrap());
        assert_eq!(width_of(&ctrl), 180.0);
        ctrl.set_field(
            &n,
            "value",
            &json!("a long enough value to need more room"),
            &session,
        );
        ctrl.commit(&mut session);
        let mid_w = width_of(&ctrl);
        assert!(mid_w > 180.0 && mid_w <= 260.0);
        assert_eq!(mid_w % 20.0, 0.0);
        ctrl.set_field(&n, "value", &json!("w".repeat(400)), &session);
        ctrl.commit(&mut session);
        assert_eq!(width_of(&ctrl), 260.0);
        let node = ctrl.nodes().into_iter().find(|x| x.id == n).unwrap();
        assert_eq!(output_point(&node, "value").0, 5000.0 + 260.0);
    }

    // parity: NodeCanvasTests::noPresetsCardsOverlapOnceLaidOut
    #[test]
    fn no_presets_cards_overlap_once_laid_out() {
        let (mut session, mut ctrl, _canvas) = setup();
        for idx in 0..NodeEffectsController::presets().len() {
            assert!(ctrl.add_preset(idx, &mut session));
            let rects: Vec<RectF> = ctrl.nodes().iter().map(card_rect).collect();
            for a in 0..rects.len() {
                for b in (a + 1)..rects.len() {
                    assert!(
                        !rects[a].intersects(rects[b]),
                        "preset {idx}: cards {a} and {b} overlapped: {:?} vs {:?}",
                        rects[a],
                        rects[b]
                    );
                }
            }
        }
    }

    // parity: NodeCanvasTests::theTrustBarDimsTheCanvasAndItsDetailsNameTheLuaNodes
    #[test]
    fn the_trust_bar_dims_the_canvas_and_its_details_name_the_lua_nodes() {
        let (mut session, mut ctrl, mut canvas) = setup();
        let opened = Arc::new(Mutex::new(String::new()));
        let opened_c = Arc::clone(&opened);
        ctrl.set_url_opener(Box::new(move |url| {
            *opened_c.lock().unwrap() = url.to_owned();
            true
        }));
        let lua = ctrl
            .add_node("lua.code", 5000.0, 5000.0, None, None, &session)
            .unwrap();
        ctrl.commit(&mut session);
        assert!(canvas.trust_bar_visible(&ctrl));
        assert_eq!(canvas.canvas_top_y(&ctrl), TRUST_BAR_HEIGHT);
        assert!(canvas.canvas_dimmed(&ctrl));

        canvas.trust_details_open = true;
        assert_eq!(
            canvas.trust_asking_text(&ctrl),
            format!("In this graph, Lua code runs in the node “{lua}”.")
        );
        assert!(ctrl.open_trust_guide());
        assert!(opened.lock().unwrap().ends_with("#lua-trust"));
        canvas.trust_details_open = false;

        ctrl.trust_document(Some(&session));
        assert!(!canvas.trust_bar_visible(&ctrl));
        assert!(!canvas.canvas_dimmed(&ctrl));
        assert_eq!(canvas.canvas_top_y(&ctrl), 0.0);
    }

    // parity: NodeCanvasTests::bBypassesTheSelectionAndTheCardShowsIt
    #[test]
    fn b_bypasses_the_selection_and_the_card_shows_it() {
        let (mut session, mut ctrl, mut canvas) = setup();
        let (from, to) = wire_two(&mut session, &mut ctrl, &mut canvas);
        ctrl.set_selection(Vec::new());
        assert!(!canvas.claims_key(&ks("b", false, false), &ctrl));
        ctrl.set_selection(vec![to.clone()]);
        assert!(canvas.claims_key(&ks("b", false, false), &ctrl));
        let plain_w = card_width(ctrl.nodes().iter().find(|n| n.id == to).unwrap());

        assert!(canvas.handle_key(&ks("b", false, false), &mut ctrl, &mut session));
        let to_node = ctrl.nodes().into_iter().find(|n| n.id == to).unwrap();
        assert!(to_node.bypass);
        assert!(card_width(&to_node) >= plain_w);
        assert!(
            !ctrl
                .nodes()
                .into_iter()
                .find(|n| n.id == from)
                .unwrap()
                .bypass
        );

        ctrl.set_selection(vec![from.clone(), to.clone()]);
        assert!(canvas.handle_key(&ks("b", false, false), &mut ctrl, &mut session));
        assert!(
            ctrl.nodes()
                .into_iter()
                .find(|n| n.id == from)
                .unwrap()
                .bypass
        );
        assert!(
            ctrl.nodes()
                .into_iter()
                .find(|n| n.id == to)
                .unwrap()
                .bypass
        );
        assert!(canvas.handle_key(&ks("b", false, false), &mut ctrl, &mut session));
        assert!(
            !ctrl
                .nodes()
                .into_iter()
                .find(|n| n.id == from)
                .unwrap()
                .bypass
        );
        assert!(
            !ctrl
                .nodes()
                .into_iter()
                .find(|n| n.id == to)
                .unwrap()
                .bypass
        );

        ctrl.set_editable(false);
        assert!(!canvas.claims_key(&ks("b", false, false), &ctrl));
        assert!(!canvas.claims_key(&ks("h", false, false), &ctrl));
    }

    // parity: NodeCanvasTests::hCollapsesACardToItsTitleRowWithOnePortEachSide
    #[test]
    fn h_collapses_a_card_to_its_title_row_with_one_port_each_side() {
        let (mut session, mut ctrl, mut canvas) = setup();
        let (_from, to) = wire_two(&mut session, &mut ctrl, &mut canvas);
        let open_h = card_height(ctrl.nodes().iter().find(|n| n.id == to).unwrap());
        ctrl.set_selection(vec![to.clone()]);
        assert!(canvas.handle_key(&ks("h", false, false), &mut ctrl, &mut session));
        let collapsed = ctrl.nodes().into_iter().find(|n| n.id == to).unwrap();
        assert!(collapsed.collapsed);
        assert_eq!(card_height(&collapsed), CARD_TITLE_HEIGHT);
        assert!(open_h > CARD_TITLE_HEIGHT);
        let (_, b_pt) = wire_ends(&wire_into(&ctrl, &to, "a").unwrap(), &ctrl.nodes());
        assert_eq!(b_pt, (collapsed.x, collapsed.y + 13.0));

        assert!(canvas.handle_key(&ks("h", false, false), &mut ctrl, &mut session));
        let reopened = ctrl.nodes().into_iter().find(|n| n.id == to).unwrap();
        assert!(!reopened.collapsed);
        assert_eq!(card_height(&reopened), open_h);
    }

    // parity: NodeCanvasTests::theNodeMenuBypassAndCollapseRowsAreChecked
    #[test]
    fn the_node_menu_bypass_and_collapse_rows_are_checked() {
        let (mut session, mut ctrl, mut canvas) = setup();
        let (_from, to) = wire_two(&mut session, &mut ctrl, &mut canvas);
        ctrl.set_selection(vec![to.clone()]);
        canvas.right_click_node(&to, &mut ctrl);
        assert!(
            !ctrl
                .nodes()
                .into_iter()
                .find(|n| n.id == to)
                .unwrap()
                .bypass
        );
        ctrl.set_bypassed(std::slice::from_ref(&to), true, &session);
        assert!(
            ctrl.nodes()
                .into_iter()
                .find(|n| n.id == to)
                .unwrap()
                .bypass
        );
        ctrl.set_collapsed(std::slice::from_ref(&to), true, &session);
        assert!(
            ctrl.nodes()
                .into_iter()
                .find(|n| n.id == to)
                .unwrap()
                .collapsed
        );
        ctrl.set_bypassed(std::slice::from_ref(&to), false, &session);
        assert!(
            !ctrl
                .nodes()
                .into_iter()
                .find(|n| n.id == to)
                .unwrap()
                .bypass
        );
    }

    // parity: NodeCanvasTests::ctrlJPutsTheSelectionInAFrameAndWithNothingChosenAddsOne
    #[test]
    fn ctrl_j_puts_the_selection_in_a_frame_and_with_nothing_chosen_adds_one() {
        let (mut session, mut ctrl, mut canvas) = setup();
        let (from, to) = wire_two(&mut session, &mut ctrl, &mut canvas);
        ctrl.set_selection(vec![from.clone(), to.clone()]);
        assert!(canvas.claims_key(&ks("j", true, false), &ctrl));
        assert!(canvas.handle_key(&ks("j", true, false), &mut ctrl, &mut session));
        assert_eq!(ctrl.frames().len(), 1);
        let wrapped = frame_rect(&ctrl.frames()[0]);
        assert_eq!(
            (wrapped.x, wrapped.y),
            (4500.0 - 20.0, 5000.0 - 20.0 - 24.0)
        );
        let to_rect = card_rect(ctrl.nodes().iter().find(|n| n.id == to).unwrap());
        assert_eq!(wrapped.right(), to_rect.right() + 20.0);
        assert_eq!(ctrl.frames()[0].title, "Frame");
        let mut inside = ctrl.nodes_in_frame(0);
        inside.sort();
        let mut expected = vec![from, to];
        expected.sort();
        assert_eq!(inside, expected);

        ctrl.set_selection(Vec::new());
        canvas.pointer_screen = canvas.world_to_screen((5240.0, 5200.0));
        assert!(canvas.handle_key(&ks("j", true, false), &mut ctrl, &mut session));
        assert_eq!(ctrl.frames().len(), 2);
        let second = frame_rect(&ctrl.frames()[1]);
        assert_eq!(
            second,
            RectF {
                x: 5240.0,
                y: 5200.0,
                width: 240.0,
                height: 160.0,
            }
        );
        assert!(ctrl.nodes_in_frame(1).is_empty());

        ctrl.set_editable(false);
        assert!(!canvas.claims_key(&ks("j", true, false), &ctrl));
    }

    // parity: NodeCanvasTests::aFramesTitleDragsItWithItsNodesItsEdgesResizeItAndDeleteKeepsTheNodes
    #[test]
    fn a_frames_title_drags_it_with_its_nodes_its_edges_resize_it_and_delete_keeps_the_nodes() {
        let (mut session, mut ctrl, mut canvas) = setup();
        let (from, to) = wire_two(&mut session, &mut ctrl, &mut canvas);
        ctrl.add_frame(4480.0, 4940.0, 800.0, 300.0, "Intro", &session);
        canvas.zoom = 0.5;
        let a0 = pos_of(&ctrl, &from).unwrap();
        let b0 = pos_of(&ctrl, &to).unwrap();

        canvas.drag_frame(0, (50.0, 20.0), &mut ctrl, &session);
        assert_eq!((ctrl.frames()[0].x, ctrl.frames()[0].y), (4580.0, 4980.0));
        assert_eq!(pos_of(&ctrl, &from), Some((a0.0 + 100.0, a0.1 + 40.0)));
        assert_eq!(pos_of(&ctrl, &to), Some((b0.0 + 100.0, b0.1 + 40.0)));
        assert_eq!(canvas.selected_frame, Some(0));

        canvas.resize_frame(0, FrameResizeEdge::Right, (30.0, 0.0), &mut ctrl, &session);
        assert_eq!(ctrl.frames()[0].width, 860.0);
        canvas.resize_frame(
            0,
            FrameResizeEdge::Corner,
            (-500.0, -300.0),
            &mut ctrl,
            &session,
        );
        assert_eq!(
            (ctrl.frames()[0].width, ctrl.frames()[0].height),
            (80.0, 60.0)
        );

        assert!(canvas.begin_frame_rename(0, &ctrl));
        canvas.rename_text = "Chorus".to_owned();
        assert!(canvas.handle_key(&ks("enter", false, false), &mut ctrl, &mut session));
        assert_eq!(ctrl.frames()[0].title, "Chorus");

        canvas.selected_frame = Some(0);
        assert!(canvas.handle_key(&ks("delete", false, false), &mut ctrl, &mut session));
        assert!(ctrl.frames().is_empty());
        assert!(pos_of(&ctrl, &from).is_some());
        assert!(pos_of(&ctrl, &to).is_some());
    }

    // parity: NodeCanvasTests::theMenusPutInAFrameAddAFrameAndDeleteIt
    #[test]
    fn the_menus_put_in_a_frame_add_a_frame_and_delete_it() {
        let (mut session, mut ctrl, mut canvas) = setup();
        let (_from, to) = wire_two(&mut session, &mut ctrl, &mut canvas);
        ctrl.set_selection(vec![to.clone()]);
        canvas.right_click_node(&to, &mut ctrl);
        assert!(canvas.put_in_frame(&mut ctrl, &session));
        assert_eq!(ctrl.frames().len(), 1);
        assert_eq!(ctrl.nodes_in_frame(0), vec![to.clone()]);

        ctrl.set_selection(Vec::new());
        canvas.pointer_screen = canvas.world_to_screen((5240.0, 5200.0));
        canvas.right_click_canvas(canvas.pointer_screen);
        assert!(canvas.put_in_frame(&mut ctrl, &session));
        assert_eq!(ctrl.frames().len(), 2);
        assert_eq!((ctrl.frames()[1].x, ctrl.frames()[1].y), (5240.0, 5200.0));

        canvas.right_click_frame(1);
        assert_eq!(canvas.context_menu, ContextMenuKind::Frame { index: 1 });
        ctrl.delete_frame(1, &session);
        assert_eq!(ctrl.frames().len(), 1);
        assert_eq!(ctrl.nodes_in_frame(0), vec![to]);

        canvas.selected_frame = Some(0);
        assert!(canvas.handle_key(&ks("menu", false, false), &mut ctrl, &mut session));
        assert_eq!(canvas.context_menu, ContextMenuKind::Frame { index: 0 });
    }

    // parity: NodeCanvasTests::aDoubleClickOnAWireAddsAReroutePointThatDragsAndDeletes
    #[test]
    fn a_double_click_on_a_wire_adds_a_reroute_point_that_drags_and_deletes() {
        let (mut session, mut ctrl, mut canvas) = setup();
        let (_from, to) = wire_two(&mut session, &mut ctrl, &mut canvas);
        let w = wire_into(&ctrl, &to, "a").unwrap();
        let on_wire = canvas.world_to_screen(wire_point(&w, &ctrl.nodes(), 0.25));
        assert!(canvas.double_click_wire(on_wire, &mut ctrl, &session));
        assert_eq!(wire_into(&ctrl, &to, "a").unwrap().via.len(), 1);
        assert_eq!(canvas.reroute_dot_size(&to, "a", 0), 10.0);

        let p0 = wire_into(&ctrl, &to, "a").unwrap().via[0];
        let mid = canvas.wire_middle_screen(&wire_into(&ctrl, &to, "a").unwrap(), &ctrl.nodes());
        assert!(
            ((mid.0 - canvas.world_to_screen(p0).0).powi(2)
                + (mid.1 - canvas.world_to_screen(p0).1).powi(2))
            .sqrt()
                > 11.0
        );

        ctrl.move_reroute(&to, "a", 0, p0.0, p0.1 + 80.0, &session);
        let moved = wire_into(&ctrl, &to, "a").unwrap().via[0];
        assert!(near(moved, (p0.0, p0.1 + 80.0)));
        assert_eq!(canvas.wire_at(moved, None, &ctrl).unwrap().to_node, to);

        let (_, end) = wire_ends(&wire_into(&ctrl, &to, "a").unwrap(), &ctrl.nodes());
        let second_leg = ((moved.0 + end.0) * 0.5, (moved.1 + end.1) * 0.5);
        canvas.right_click_wire(
            &wire_into(&ctrl, &to, "a").unwrap(),
            canvas.world_to_screen(second_leg),
        );
        ctrl.add_reroute(&to, "a", 1, second_leg.0, second_leg.1, &session);
        assert_eq!(wire_into(&ctrl, &to, "a").unwrap().via.len(), 2);

        assert!(!canvas.double_click_wire(canvas.world_to_screen(moved), &mut ctrl, &session));
        assert_eq!(wire_into(&ctrl, &to, "a").unwrap().via.len(), 2);
        assert!(canvas.handle_key(&ks("delete", false, false), &mut ctrl, &mut session));
        assert_eq!(wire_into(&ctrl, &to, "a").unwrap().via.len(), 1);
        assert!(wire_into(&ctrl, &to, "a").is_some());
    }

    // parity: NodeCanvasTests::showOnTheNodeEditsAnInputOnTheCard
    #[test]
    fn show_on_the_node_edits_an_input_on_the_card() {
        let (mut session, mut ctrl, mut canvas) = setup();
        let (_from, to) = wire_two(&mut session, &mut ctrl, &mut canvas);
        let h0 = card_height(ctrl.nodes().iter().find(|n| n.id == to).unwrap());

        canvas.right_click_port(&to, "b", true);
        assert!(canvas.port_menu_shows_show_on_node());
        ctrl.set_input_shown(&to, "b", true, &session);
        let b_inp = |c: &NodeEffectsController| {
            c.nodes()
                .into_iter()
                .find(|n| n.id == to)
                .unwrap()
                .inputs
                .into_iter()
                .find(|i| i.name == "b")
                .unwrap()
        };
        assert!(b_inp(&ctrl).shown);
        assert_eq!(
            card_height(ctrl.nodes().iter().find(|n| n.id == to).unwrap()),
            h0
        );

        assert!(canvas.inline_edit_type(&to, "b", "5", &mut ctrl, &session));
        assert_eq!(b_inp(&ctrl).constant, "5");
        assert!(!canvas.inline_edit_type(&to, "b", "many", &mut ctrl, &session));
        let ed = canvas.inline_editor.as_mut().unwrap();
        assert!(ed.refused());
        assert_eq!(ed.refused_edge_width(), 2);
        assert!(ed.tip_shown());
        ed.focused = false;
        assert!(!ed.tip_shown());
        ed.clear_refusal();
        assert!(!ed.refused());
        assert!(canvas.inline_edit_type(&to, "b", "7", &mut ctrl, &session));
        assert_eq!(b_inp(&ctrl).constant, "7");

        ctrl.set_editable(false);
        assert!(!canvas.inline_edit_type(&to, "b", "9", &mut ctrl, &session));
        ctrl.set_editable(true);

        ctrl.set_input_shown(&to, "b", false, &session);
        assert!(!b_inp(&ctrl).shown);

        canvas.right_click_port(&to, "result", false);
        assert!(!canvas.port_menu_shows_show_on_node());
    }

    // parity: NodeCanvasTests::unboundLettersStillOpenAddNodeWithTheLetter
    #[test]
    fn unbound_letters_still_open_add_node_with_the_letter() {
        let (mut session, mut ctrl, mut canvas) = setup();
        assert!(canvas.handle_key(&ks("q", false, false), &mut ctrl, &mut session));
        assert!(canvas.add_popup.open);
        assert_eq!(canvas.add_popup.query, "q");
        assert!(canvas.handle_key(&ks("escape", false, false), &mut ctrl, &mut session));
        assert!(!canvas.add_popup.open);
        assert!(canvas.handle_key(&ks("a", false, true), &mut ctrl, &mut session));
        assert!(canvas.add_popup.open);
        assert!(canvas.add_popup.query.is_empty());
    }

    // parity: NodeCanvasTests::buildCanvasWiringAllowsPieceTimeIntoTagsAndRefusesLoops
    #[test]
    fn build_canvas_wiring_allows_piece_time_into_tags_and_refuses_loops() {
        let (mut session, mut ctrl, mut canvas) = setup();
        let frames = ctrl
            .add_node("units.frames", 0.0, 0.0, None, None, &session)
            .unwrap();
        let build = ctrl
            .add_node("output.build", 260.0, 0.0, None, None, &session)
            .unwrap();
        let tr = ctrl
            .add_node("tags.transform", 260.0, 220.0, None, None, &session)
            .unwrap();
        let rep = ctrl
            .add_node("units.repeat", 520.0, 0.0, None, None, &session)
            .unwrap();
        let tag = ctrl
            .add_node("tags.tag", 520.0, 220.0, None, None, &session)
            .unwrap();
        assert!(
            ctrl.connect_ports("syl", "units", &frames, "units", &session)
                .is_none()
        );
        assert!(
            ctrl.connect_ports(&frames, "units", &build, "units", &session)
                .is_none()
        );
        assert!(
            ctrl.connect_ports(&build, "units", &rep, "units", &session)
                .is_none()
        );
        assert!(
            ctrl.connect_ports(&rep, "j", &tag, "value", &session)
                .is_none()
        );
        ctrl.commit(&mut session);

        assert!(canvas.connect_ports_drag(&build, "piece_start", &tr, "t1", &mut ctrl, &session));
        assert!(canvas.connect_ports_drag(&tr, "tags", &build, "tags", &mut ctrl, &session));

        assert!(!canvas.connect_ports_drag(
            &build,
            "piece_start",
            &frames,
            "start",
            &mut ctrl,
            &session
        ));
        assert!(canvas.refusal.is_some());
        assert!(wire_into(&ctrl, &frames, "start").is_none());

        assert!(!canvas.connect_ports_drag(&tag, "tags", &build, "tags", &mut ctrl, &session));
        assert!(canvas.refusal.is_some());
        assert_eq!(wire_into(&ctrl, &build, "tags").unwrap().from_node, tr);
    }
}

mod form {
    use std::collections::BTreeMap;
    use std::sync::{Arc, Mutex};

    use gpui::{AppContext as _, px, size};
    use hikari_ass::load_ass;
    use hikari_document::DocumentSession;
    use hikari_i18n::I18n;
    use hikari_node_effects::{
        FieldKind, FieldSpec, NodeSpec, PluginNode, PortSpec, PortType, document_graphs,
        graph_text, node_graph_presets, plugin_node_type, set_plugin_nodes,
    };
    use hikari_node_panel::{
        ChoiceDropdownKeyOutcome, ChoiceDropdownRowKind, ChoiceDropdownState, FIELD_CONTROL_HEIGHT,
        FieldControlKind, FormFieldRow, MAX_INSPECTOR_LABEL_WIDTH, NodeEffectsController,
        NodePanelRegistration, NodePanelView, NodeShortcutsView, NumberScrubInteraction,
        PANEL_NODE_EFFECTS, compute_inspector_layout, format_inline_code, mode_bar_problems_pill,
        plain_without_backticks,
    };
    use hikari_seams::{
        LuaNodeExecutor, NodeCall, NodeFailure, NodeRows, Point2D, TextExtents, TextMeasurePort,
        TextMeasureStyle,
    };
    use hikari_shell::{
        HotkeyWindow, I18nEntity, Keymap, PanelRegistration, VideoOverlayRegistry,
        install_shell_globals, set_active_theme,
    };
    use hikari_theme::{BuiltinTheme, ThemePicks, builtin_resolved};
    use serde_json::{Value, json};

    const KARAOKE_ASS: &str = "\
[Script Info]
ScriptType: v4.00+
PlayResX: 1280
PlayResY: 720

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,0,2,20,20,20,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,karaoke,{\\k50}Hel{\\k50}lo {\\k100}world
";

    struct FakeMeasure;
    impl TextMeasurePort for FakeMeasure {
        fn measure(&self, style: &TextMeasureStyle, text: &str) -> Option<TextExtents> {
            Some(TextExtents {
                width: text.chars().count() as f64 * (style.font_size * 0.5),
                height: style.font_size,
                descent: style.font_size * 0.2,
                ext_lead: 0.0,
            })
        }
    }

    fn setup() -> (DocumentSession, NodeEffectsController) {
        let mut session = DocumentSession::from_loaded(load_ass(KARAOKE_ASS.as_bytes()));
        let mut ctrl = NodeEffectsController::new();
        ctrl.set_editable(true);
        ctrl.set_i18n(I18n::bundled());
        ctrl.set_measure(Some(Arc::new(FakeMeasure)));
        ctrl.set_shown(true, Some(&mut session));
        assert!(ctrl.new_graph(&mut session));
        (session, ctrl)
    }

    fn form_field(
        ctrl: &NodeEffectsController,
        session: &DocumentSession,
        name: &str,
    ) -> Option<FormFieldRow> {
        ctrl.form(session.document())?
            .fields
            .into_iter()
            .find(|f| f.name == name)
    }

    fn stored_field(
        ctrl: &mut NodeEffectsController,
        session: &DocumentSession,
        node: &str,
        field: &str,
    ) -> Option<Value> {
        let kept = ctrl.selection().to_vec();
        ctrl.set_selection(vec![node.to_owned()]);
        let val = form_field(ctrl, session, field).and_then(|f| f.value);
        ctrl.set_selection(kept);
        val
    }

    static PLUGIN_LOCK: Mutex<()> = Mutex::new(());
    static GPUI_LOCK: Mutex<()> = Mutex::new(());

    // parity: NodeFormTests::calculateShowsOnlyTheInputsItsOperationReadsUnderTheirNames
    #[test]
    fn calculate_shows_only_the_inputs_its_operation_reads_under_their_names() {
        let (session, mut ctrl) = setup();
        let calc = ctrl
            .add_node("math.calculate", 0.0, 0.0, None, None, &session)
            .unwrap();
        ctrl.set_selection(vec![calc.clone()]);
        let field_names = |c: &NodeEffectsController| -> Vec<String> {
            c.form(session.document())
                .unwrap()
                .fields
                .into_iter()
                .map(|f| f.name)
                .collect()
        };
        let card_inputs = |c: &NodeEffectsController| -> Vec<String> {
            c.nodes()
                .into_iter()
                .find(|n| n.id == calc)
                .unwrap()
                .inputs
                .into_iter()
                .map(|i| i.name)
                .collect()
        };
        assert_eq!(field_names(&ctrl), vec!["op", "a", "b"]);
        assert_eq!(card_inputs(&ctrl), vec!["a", "b"]);
        assert!(form_field(&ctrl, &session, "a").unwrap().label.is_none());
        assert_eq!(
            form_field(&ctrl, &session, "op").unwrap().note.as_deref(),
            Some("A plus B.")
        );

        assert!(ctrl.set_selected_field("op", &json!("map_range"), &session));
        assert_eq!(field_names(&ctrl), vec!["op", "a", "b", "c", "d", "e"]);
        assert_eq!(
            form_field(&ctrl, &session, "b").unwrap().label.as_deref(),
            Some("from low")
        );
        let layout = compute_inspector_layout(
            &ctrl.form(session.document()).unwrap(),
            ctrl.inspector(session.document()).as_ref(),
            340.0,
            true,
        );
        let b_row = layout.fields.iter().find(|f| f.name == "b").unwrap();
        assert_eq!(b_row.display_label, "From low");
        assert!(!b_row.label_truncated);
        assert_eq!(b_row.port_badge.as_deref(), Some("b"));

        assert!(ctrl.set_selected_field("op", &json!("add"), &session));
        let info = ctrl
            .add_node("units.info", -200.0, 0.0, None, None, &session)
            .unwrap();
        assert!(
            ctrl.connect_ports(&info, "i", &calc, "c", &session)
                .is_none()
        );
        assert_eq!(card_inputs(&ctrl), vec!["a", "b", "c"]);

        let other = ctrl
            .add_node("math.calculate", 0.0, 200.0, None, None, &session)
            .unwrap();
        ctrl.set_selection(vec![other.clone()]);
        assert!(ctrl.set_selected_field("op", &json!("clamp"), &session));
        ctrl.set_selection(vec![calc, other]);
        assert_eq!(field_names(&ctrl), vec!["op", "a", "b", "c"]);
        assert!(form_field(&ctrl, &session, "b").unwrap().label.is_none());
        assert!(form_field(&ctrl, &session, "op").unwrap().note.is_none());
    }

    // parity: NodeFormTests::aFieldShowsItsRangeAndRefusesValuesOutsideIt
    #[test]
    fn a_field_shows_its_range_and_refuses_values_outside_it() {
        let (session, mut ctrl) = setup();
        let random = ctrl
            .add_node("math.random", 0.0, 0.0, None, None, &session)
            .unwrap();
        ctrl.set_selection(vec![random.clone()]);
        assert_eq!(
            form_field(&ctrl, &session, "step").unwrap().range,
            "At least 0"
        );
        assert_eq!(
            ctrl.field_refusal("step", &json!(-1)).as_deref(),
            Some("At least 0")
        );
        assert_eq!(
            ctrl.field_refusal("step", &json!("many")).as_deref(),
            Some("Enter a number")
        );
        assert!(!ctrl.set_selected_field("step", &json!(-1), &session));
        assert_eq!(
            stored_field(&mut ctrl, &session, &random, "step")
                .unwrap()
                .as_f64(),
            Some(0.0)
        );
        assert!(ctrl.set_selected_field("step", &json!("0.5"), &session));
        assert_eq!(
            stored_field(&mut ctrl, &session, &random, "step")
                .unwrap()
                .as_f64(),
            Some(0.5)
        );
    }

    // parity: NodeFormTests::alphaIsBetweenZeroAnd255AndTimeShowsMilliseconds
    #[test]
    fn alpha_is_between_zero_and_255_and_time_shows_milliseconds() {
        let (session, mut ctrl) = setup();
        let tag = ctrl
            .add_node("tags.tag", 0.0, 0.0, None, None, &session)
            .unwrap();
        ctrl.set_selection(vec![tag]);
        assert!(ctrl.set_selected_field("tag", &json!("alpha"), &session));
        assert_eq!(
            form_field(&ctrl, &session, "alpha").unwrap().range,
            "0 – 255"
        );
        assert_eq!(
            ctrl.field_refusal("alpha", &json!(300)).as_deref(),
            Some("Between 0 and 255")
        );
        assert!(ctrl.set_selected_field("tag", &json!("1c"), &session));
        assert_eq!(
            ctrl.field_refusal("colour", &json!("red")).as_deref(),
            Some("Enter a colour as #RRGGBB")
        );
        assert!(ctrl.field_refusal("colour", &json!("#A6E3E9")).is_none());

        let fade = ctrl
            .add_node("tags.fade", 0.0, 100.0, None, None, &session)
            .unwrap();
        ctrl.set_selection(vec![fade]);
        assert_eq!(form_field(&ctrl, &session, "fade_in").unwrap().unit, "ms");

        let strips = ctrl
            .add_node("units.clip_gradient", 0.0, 200.0, None, None, &session)
            .unwrap();
        ctrl.set_selection(vec![strips]);
        assert_eq!(form_field(&ctrl, &session, "padding").unwrap().unit, "px");
    }

    // parity: NodeFormTests::aChangedFieldResetsToItsDefaultInTheSameStep
    #[test]
    fn a_changed_field_resets_to_its_default_in_the_same_step() {
        let (mut session, mut ctrl) = setup();
        let fade = ctrl
            .add_node("tags.fade", 0.0, 0.0, None, None, &session)
            .unwrap();
        ctrl.set_selection(vec![fade]);
        ctrl.commit(&mut session);
        let before = session.history_size();
        assert!(!form_field(&ctrl, &session, "fade_in").unwrap().changed);
        assert!(ctrl.set_selected_field("fade_in", &json!(150), &session));
        assert!(form_field(&ctrl, &session, "fade_in").unwrap().changed);
        ctrl.reset_selected_field("fade_in", &session);
        assert!(!form_field(&ctrl, &session, "fade_in").unwrap().changed);
        assert_eq!(
            form_field(&ctrl, &session, "fade_in")
                .unwrap()
                .value
                .unwrap()
                .as_f64(),
            Some(0.0)
        );
        ctrl.commit(&mut session);
        assert_eq!(session.history_size(), before + 1);
    }

    // parity: NodeFormTests::severalNodesOfOneTypeEditTogetherAndShowMixed
    #[test]
    fn several_nodes_of_one_type_edit_together_and_show_mixed() {
        let (session, mut ctrl) = setup();
        let a = ctrl
            .add_node("tags.fade", 0.0, 0.0, None, None, &session)
            .unwrap();
        let b = ctrl
            .add_node("tags.fade", 0.0, 100.0, None, None, &session)
            .unwrap();
        ctrl.set_selection(vec![a.clone()]);
        assert!(ctrl.set_selected_field("fade_in", &json!(150), &session));
        ctrl.set_selection(vec![a.clone(), b.clone()]);
        let form = ctrl.form(session.document()).unwrap();
        assert_eq!(form.count, 2);
        assert!(form.one_type);
        assert!(form.wired.is_empty());
        assert!(form_field(&ctrl, &session, "fade_in").unwrap().mixed);
        assert!(!form_field(&ctrl, &session, "fade_out").unwrap().mixed);

        assert!(ctrl.set_selected_field("fade_in", &json!(80), &session));
        assert_eq!(
            stored_field(&mut ctrl, &session, &a, "fade_in")
                .unwrap()
                .as_f64(),
            Some(80.0)
        );
        assert_eq!(
            stored_field(&mut ctrl, &session, &b, "fade_in")
                .unwrap()
                .as_f64(),
            Some(80.0)
        );
        assert!(!form_field(&ctrl, &session, "fade_in").unwrap().mixed);
    }

    // parity: NodeFormTests::mixedTypesShowNoFields
    #[test]
    fn mixed_types_show_no_fields() {
        let (session, mut ctrl) = setup();
        let a = ctrl
            .add_node("tags.fade", 0.0, 0.0, None, None, &session)
            .unwrap();
        let b = ctrl
            .add_node("math.random", 0.0, 100.0, None, None, &session)
            .unwrap();
        ctrl.set_selection(vec![a, b]);
        let form = ctrl.form(session.document()).unwrap();
        assert!(!form.one_type);
        assert!(form.fields.is_empty());
        assert!(!ctrl.set_selected_field("fade_in", &json!(10), &session));
    }

    // parity: NodeFormTests::theNodeSummaryShowsItsCodeAsCodeAndReadsWithoutBackticks
    #[test]
    fn the_node_summary_shows_its_code_as_code_and_reads_without_backticks() {
        let (session, mut ctrl) = setup();
        let tr = ctrl
            .add_node("tags.transform", 0.0, 0.0, None, None, &session)
            .unwrap();
        ctrl.set_selection(vec![tr]);
        let insp = ctrl.inspector(session.document()).unwrap();
        let plain = plain_without_backticks(&insp.summary);
        assert!(!plain.contains('`'));
        assert!(format_inline_code(&insp.summary).iter().any(|s| s.is_code));
        assert!(plain.contains("\\t"));
    }

    // parity: NodeFormTests::aWiredFieldNamesItsSource
    #[test]
    fn a_wired_field_names_its_source() {
        let (session, mut ctrl) = setup();
        let num = ctrl
            .add_node("values.number", 0.0, 0.0, None, None, &session)
            .unwrap();
        let random = ctrl
            .add_node("math.random", 200.0, 0.0, None, None, &session)
            .unwrap();
        assert!(
            ctrl.connect_ports(&num, "value", &random, "max", &session)
                .is_none()
        );
        ctrl.set_selection(vec![random]);
        let max = form_field(&ctrl, &session, "max").unwrap();
        assert_eq!(max.from, format!("{num} › value"));
        assert_eq!(max.from_node.as_deref(), Some(num.as_str()));
        assert!(form_field(&ctrl, &session, "min").unwrap().from.is_empty());
    }

    // parity: NodeFormTests::aPointIsPickedOnTheVideoOnce
    #[test]
    fn a_point_is_picked_on_the_video_once() {
        let _guard = GPUI_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let result = hikari_test_support::run_headless(async move |session| {
            session.update(install_shell_globals);
            let i18n = session.update(|cx| cx.new(|_| I18nEntity::new(I18n::bundled())));
            let view = session.update(|cx| {
                cx.new(|cx| {
                    let mut v = NodePanelView::new(Some(i18n.clone()), cx);
                    let mut doc_session =
                        DocumentSession::from_loaded(load_ass(KARAOKE_ASS.as_bytes()));
                    v.controller_mut().set_shown(true, Some(&mut doc_session));
                    assert!(v.controller_mut().new_graph(&mut doc_session));
                    let tag = v
                        .controller_mut()
                        .add_node("tags.tag", 0.0, 0.0, None, None, &doc_session)
                        .unwrap();
                    v.controller_mut().set_selection(vec![tag]);
                    assert!(v.controller_mut().set_selected_field(
                        "tag",
                        &json!("pos"),
                        &doc_session
                    ));
                    v.set_session(doc_session);
                    v
                })
            });

            session.update(|cx| {
                view.update(cx, |v, cx| {
                    assert!(!v.begin_video_point_pick("value", cx));
                    assert!(v.controller().picking_point().is_empty());
                    assert!(v.begin_video_point_pick("point", cx));
                    assert_eq!(v.controller().picking_point(), "point");
                });
                assert!(VideoOverlayRegistry::complete_point_pick_global(
                    Point2D::new(640.0, 360.0),
                    cx
                ));
                assert!(!VideoOverlayRegistry::complete_point_pick_global(
                    Point2D::new(1.0, 2.0),
                    cx
                ));
                let v = view.read(cx);
                assert!(v.controller().picking_point().is_empty());
                let doc = v.session().unwrap().document();
                let pt = v
                    .controller()
                    .form(doc)
                    .unwrap()
                    .fields
                    .into_iter()
                    .find(|f| f.name == "point")
                    .unwrap()
                    .value
                    .unwrap();
                assert_eq!(pt, json!([640.0, 360.0]));
            });
            Ok(())
        });
        result.expect("one-shot VideoOverlayRegistry point pick should succeed");
    }

    // parity: NodeFormTests::aRefusedNodeNameSaysWhy
    #[test]
    fn a_refused_node_name_says_why() {
        let (session, mut ctrl) = setup();
        let a = ctrl
            .add_node("tags.fade", 0.0, 0.0, None, None, &session)
            .unwrap();
        let b = ctrl
            .add_node("tags.fade", 0.0, 100.0, None, None, &session)
            .unwrap();
        assert_eq!(
            ctrl.node_name_refusal(&b, &a).as_deref(),
            Some(format!("Another node is called “{a}”.").as_str())
        );
        assert_eq!(
            ctrl.node_name_refusal(&b, "a b").as_deref(),
            Some("Use only letters, digits, _ and -")
        );
        assert_eq!(
            ctrl.node_name_refusal(&b, "").as_deref(),
            Some("Enter a name")
        );
        assert!(ctrl.node_name_refusal(&b, "pop").is_none());
    }

    // parity: NodeFormTests::thePanelScrubsStepsAndRefusesTypedValues
    #[test]
    fn the_panel_scrubs_steps_and_refuses_typed_values() {
        let (session, mut ctrl) = setup();
        let random = ctrl
            .add_node("math.random", 0.0, 0.0, None, None, &session)
            .unwrap();
        ctrl.set_selection(vec![random.clone()]);
        let layout = compute_inspector_layout(
            &ctrl.form(session.document()).unwrap(),
            ctrl.inspector(session.document()).as_ref(),
            340.0,
            true,
        );
        let step_row = layout.fields.iter().find(|f| f.name == "step").unwrap();
        assert_eq!(step_row.control_height, FIELD_CONTROL_HEIGHT);

        let mut scrub = NumberScrubInteraction::new("step", false);
        assert!(scrub.step_by(1.0, &mut ctrl, &session));
        assert_eq!(
            stored_field(&mut ctrl, &session, &random, "step")
                .unwrap()
                .as_f64(),
            Some(1.0)
        );
        assert_eq!(scrub.state_text, "Changed from the default");

        assert!(scrub.scrub_drag(40.0, &mut ctrl, &session));
        assert_eq!(
            stored_field(&mut ctrl, &session, &random, "step")
                .unwrap()
                .as_f64(),
            Some(11.0)
        );

        assert!(!scrub.type_text("-3", &mut ctrl, &session));
        assert_eq!(scrub.refusal.as_deref(), Some("At least 0"));
        assert_eq!(
            stored_field(&mut ctrl, &session, &random, "step")
                .unwrap()
                .as_f64(),
            Some(11.0)
        );

        scrub.reset(&mut ctrl, &session);
        assert!(scrub.refusal.is_none());
        assert_eq!(
            stored_field(&mut ctrl, &session, &random, "step")
                .unwrap()
                .as_f64(),
            Some(0.0)
        );
    }

    // parity: NodeFormTests::noFieldLabelIsCutOff
    #[test]
    fn no_field_label_is_cut_off() {
        let (session, mut ctrl) = setup();
        for ty in ["math.random", "tags.fade"] {
            let node = ctrl.add_node(ty, 0.0, 0.0, None, None, &session).unwrap();
            ctrl.set_selection(vec![node]);
            let layout = compute_inspector_layout(
                &ctrl.form(session.document()).unwrap(),
                ctrl.inspector(session.document()).as_ref(),
                340.0,
                true,
            );
            for f in &layout.fields {
                assert!(!f.label_truncated, "{ty}: field {} truncated", f.name);
            }
        }
    }

    // parity: NodeFormTests::everyFieldOfANodeEndsAtTheSameX
    #[test]
    fn every_field_of_a_node_ends_at_the_same_x() {
        let (session, mut ctrl) = setup();
        let random = ctrl
            .add_node("math.random", 0.0, 0.0, None, None, &session)
            .unwrap();
        ctrl.set_selection(vec![random]);
        let layout = compute_inspector_layout(
            &ctrl.form(session.document()).unwrap(),
            ctrl.inspector(session.document()).as_ref(),
            340.0,
            true,
        );
        let step = layout.fields.iter().find(|f| f.name == "step").unwrap();
        let min = layout.fields.iter().find(|f| f.name == "min").unwrap();
        assert!(step.range_visible);
        assert!(!min.range_visible);
        let edge = min.control_right_x;
        assert!(edge > 0.0);
        for name in ["max", "step", "seed"] {
            let f = layout.fields.iter().find(|r| r.name == name).unwrap();
            assert_eq!(f.control_right_x, edge);
        }
    }

    // parity: NodeFormTests::thePanelSaysMixedForSeveralNodes
    #[test]
    fn the_panel_says_mixed_for_several_nodes() {
        let (session, mut ctrl) = setup();
        let a = ctrl
            .add_node("tags.fade", 0.0, 0.0, None, None, &session)
            .unwrap();
        let b = ctrl
            .add_node("tags.fade", 0.0, 100.0, None, None, &session)
            .unwrap();
        ctrl.set_selection(vec![a.clone()]);
        assert!(ctrl.set_selected_field("fade_in", &json!(150), &session));
        ctrl.set_selection(vec![a, b]);
        let form = ctrl.form(session.document()).unwrap();
        let layout = compute_inspector_layout(&form, None, 340.0, true);
        assert_eq!(layout.header_title, "2 Fade nodes");
        assert!(
            form.fields
                .iter()
                .find(|f| f.name == "fade_in")
                .unwrap()
                .mixed
        );
        assert!(layout.show_selection_actions);
        assert!(!layout.show_values_section);
    }

    // parity: NodeFormTests::aValueFromZeroToOneIsASliderWithItsNumber
    #[test]
    fn a_value_from_zero_to_one_is_a_slider_with_its_number() {
        let _guard = PLUGIN_LOCK.lock().unwrap();
        let (session, mut ctrl) = setup();
        let amount = FieldSpec {
            name: "amount".to_owned(),
            kind: FieldKind::Number,
            fallback: json!(0.5),
            summary: "How much.".to_owned(),
            choices: Vec::new(),
            choices_meta: Vec::new(),
            minimum: Some(0.0),
            maximum: Some(1.0),
            unit: String::new(),
            shown_when: None,
        };
        let spec = NodeSpec {
            id: plugin_node_type("example.mix", "mix"),
            category: "example.mix".to_owned(),
            summary: "Mix".to_owned(),
            inputs: Vec::new(),
            outputs: Vec::new(),
            fields: vec![amount],
            dynamic_ports: false,
            since: 1,
        };
        set_plugin_nodes(
            vec![PluginNode {
                plugin: "example.mix".to_owned(),
                plugin_name: "Mix".to_owned(),
                title: "Mix".to_owned(),
                code: "return {}".to_owned(),
                spec: spec.clone(),
            }],
            BTreeMap::new(),
        );
        let mix = ctrl
            .add_node(&spec.id, 0.0, 0.0, None, None, &session)
            .unwrap();
        ctrl.set_selection(vec![mix.clone()]);
        assert_eq!(
            ctrl.field_refusal("amount", &json!(1.5)).as_deref(),
            Some("Between 0 and 1")
        );
        let layout = compute_inspector_layout(
            &ctrl.form(session.document()).unwrap(),
            ctrl.inspector(session.document()).as_ref(),
            340.0,
            true,
        );
        let amt = layout.fields.iter().find(|f| f.name == "amount").unwrap();
        assert_eq!(amt.control, FieldControlKind::SliderWithNumber);
        assert_eq!(amt.control_height, FIELD_CONTROL_HEIGHT);
        assert!(ctrl.set_selected_field("amount", &json!(0.95), &session));
        assert!(
            stored_field(&mut ctrl, &session, &mix, "amount")
                .unwrap()
                .as_f64()
                .unwrap()
                > 0.9
        );
        set_plugin_nodes(Vec::new(), BTreeMap::new());
    }

    // parity: NodeFormTests::smallChoicesAreSegmented
    #[test]
    fn small_choices_are_segmented() {
        let (session, mut ctrl) = setup();
        let particles = ctrl
            .add_node("units.particles", 0.0, 0.0, None, None, &session)
            .unwrap();
        ctrl.set_selection(vec![particles.clone()]);
        let layout = compute_inspector_layout(
            &ctrl.form(session.document()).unwrap(),
            ctrl.inspector(session.document()).as_ref(),
            340.0,
            true,
        );
        let area = layout.fields.iter().find(|f| f.name == "area").unwrap();
        assert_eq!(area.control, FieldControlKind::SegmentedChoices);
        assert!(ctrl.set_selected_field("area", &json!("ellipse"), &session));
        assert_eq!(
            stored_field(&mut ctrl, &session, &particles, "area")
                .unwrap()
                .as_str(),
            Some("ellipse")
        );
    }

    // parity: NodeFormTests::smallChoicesTooWideForThePanelAreAList
    #[test]
    fn small_choices_too_wide_for_the_panel_are_a_list() {
        let (session, mut ctrl) = setup();
        let random = ctrl
            .add_node("math.random", 0.0, 0.0, None, None, &session)
            .unwrap();
        ctrl.set_selection(vec![random]);
        let layout = compute_inspector_layout(
            &ctrl.form(session.document()).unwrap(),
            ctrl.inspector(session.document()).as_ref(),
            200.0,
            true,
        );
        let scope = layout.fields.iter().find(|f| f.name == "scope").unwrap();
        assert_eq!(scope.control, FieldControlKind::ChoiceList);
        assert!(!scope.label_truncated);
    }

    // parity: NodeFormTests::noOnLineOrOutputsLabelIsCutOffAndLongNamesGetATooltip
    #[test]
    fn no_on_line_or_outputs_label_is_cut_off_and_long_names_get_a_tooltip() {
        let _guard = PLUGIN_LOCK.lock().unwrap();
        let (mut session, mut ctrl) = setup();
        assert!(ctrl.add_preset(0, &mut session));
        let calc = ctrl
            .add_node("math.calculate", 0.0, 0.0, None, None, &session)
            .unwrap();
        assert!(
            ctrl.connect_ports(&calc, "result", "emit", "layer", &session)
                .is_none()
        );
        ctrl.set_selection(vec![calc]);
        let layout = compute_inspector_layout(
            &ctrl.form(session.document()).unwrap(),
            ctrl.inspector(session.document()).as_ref(),
            340.0,
            true,
        );
        assert!(
            layout
                .output_labels
                .iter()
                .any(|(n, tr)| n == "result" && !tr)
        );

        let long_name = "very_long_output_port_name_that_exceeds_the_cap";
        let spec = NodeSpec {
            id: plugin_node_type("example.longport", "longport"),
            category: "example.longport".to_owned(),
            summary: "LongPort".to_owned(),
            inputs: Vec::new(),
            outputs: vec![PortSpec {
                name: long_name.to_owned(),
                port_type: PortType::Number,
            }],
            fields: Vec::new(),
            dynamic_ports: false,
            since: 1,
        };
        set_plugin_nodes(
            vec![PluginNode {
                plugin: "example.longport".to_owned(),
                plugin_name: "LongPort".to_owned(),
                title: "LongPort".to_owned(),
                code: "return {}".to_owned(),
                spec: spec.clone(),
            }],
            BTreeMap::new(),
        );
        let long_node = ctrl
            .add_node(&spec.id, 100.0, 0.0, None, None, &session)
            .unwrap();
        ctrl.set_selection(vec![long_node]);
        let layout2 = compute_inspector_layout(
            &ctrl.form(session.document()).unwrap(),
            ctrl.inspector(session.document()).as_ref(),
            340.0,
            true,
        );
        assert!(layout2.label_width <= MAX_INSPECTOR_LABEL_WIDTH);
        assert!(
            layout2
                .output_labels
                .iter()
                .any(|(n, tr)| n == long_name && *tr)
        );
        set_plugin_nodes(Vec::new(), BTreeMap::new());
    }

    // parity: NodeFormTests::scopeChoicesShowTheirTitlesAsAList
    #[test]
    fn scope_choices_show_their_titles_as_a_list() {
        let (session, mut ctrl) = setup();
        let expected = ["The graph’s seed", "Each line", "Each unit", "Each piece"];
        for ty in ["math.random", "units.particles", "output.build"] {
            let node = ctrl.add_node(ty, 0.0, 0.0, None, None, &session).unwrap();
            ctrl.set_selection(vec![node.clone()]);
            let scope = form_field(&ctrl, &session, "scope").unwrap();
            let labels: Vec<&str> = scope
                .choice_items
                .iter()
                .map(|c| c.label.as_str())
                .collect();
            assert_eq!(labels, expected);
            let layout = compute_inspector_layout(
                &ctrl.form(session.document()).unwrap(),
                ctrl.inspector(session.document()).as_ref(),
                340.0,
                true,
            );
            let scope_layout = layout.fields.iter().find(|f| f.name == "scope").unwrap();
            assert_eq!(scope_layout.control, FieldControlKind::ChoiceList);
            assert!(!scope_layout.label_truncated);
            assert!(
                layout
                    .fields
                    .iter()
                    .find(|f| f.name == "seed")
                    .unwrap()
                    .show_new_seed
            );
            assert!(ctrl.set_selected_field("scope", &json!("graph"), &session));
            assert_eq!(
                stored_field(&mut ctrl, &session, &node, "scope")
                    .unwrap()
                    .as_str(),
                Some("graph")
            );
        }
    }

    // parity: NodeFormTests::tagShowsOnlyTheChosenTagsEditorWithItsUnitAndRange
    #[test]
    fn tag_shows_only_the_chosen_tags_editor_with_its_unit_and_range() {
        let (session, mut ctrl) = setup();
        let tag = ctrl
            .add_node("tags.tag", 0.0, 0.0, None, None, &session)
            .unwrap();
        ctrl.set_selection(vec![tag]);
        let names = |c: &NodeEffectsController| -> Vec<String> {
            c.form(session.document())
                .unwrap()
                .fields
                .into_iter()
                .map(|f| f.name)
                .filter(|n| n != "precision")
                .collect()
        };
        assert_eq!(names(&ctrl), vec!["tag", "value"]);
        assert!(form_field(&ctrl, &session, "tag").unwrap().mono);
        assert_eq!(form_field(&ctrl, &session, "value").unwrap().range, "1 – 9");
        assert_eq!(
            ctrl.field_refusal("value", &json!(10)).as_deref(),
            Some("Between 1 and 9")
        );
        assert_eq!(
            ctrl.field_refusal("value", &json!(1.5)).as_deref(),
            Some("Enter a whole number")
        );

        assert!(ctrl.set_selected_field("tag", &json!("fscx"), &session));
        assert_eq!(form_field(&ctrl, &session, "value").unwrap().unit, "%");
        assert_eq!(
            form_field(&ctrl, &session, "value").unwrap().range,
            "At least 0"
        );

        assert!(ctrl.set_selected_field("tag", &json!("fr"), &session));
        assert_eq!(form_field(&ctrl, &session, "value").unwrap().unit, "°");

        assert!(ctrl.set_selected_field("tag", &json!("c"), &session));
        assert_eq!(names(&ctrl), vec!["tag", "colour"]);

        assert!(ctrl.set_selected_field("tag", &json!("clip"), &session));
        assert_eq!(names(&ctrl), vec!["tag", "point", "point2", "drawing"]);
        assert!(form_field(&ctrl, &session, "drawing").unwrap().mono);

        assert!(ctrl.set_selected_field("tag", &json!("fn"), &session));
        assert_eq!(names(&ctrl), vec!["tag", "text"]);
        assert_eq!(form_field(&ctrl, &session, "text").unwrap().kind, "Font");

        assert!(ctrl.set_selected_field("tag", &json!("r"), &session));
        assert_eq!(form_field(&ctrl, &session, "text").unwrap().kind, "Style");
        assert!(
            !form_field(&ctrl, &session, "text")
                .unwrap()
                .choices
                .is_empty()
        );

        assert!(ctrl.set_selected_field("tag", &json!("fade"), &session));
        assert_eq!(names(&ctrl), vec!["tag", "fade"]);
        assert_eq!(form_field(&ctrl, &session, "fade").unwrap().kind, "Fade7");

        let shape = ctrl
            .add_node("drawings.shape", 100.0, 0.0, None, None, &session)
            .unwrap();
        ctrl.set_selection(vec![shape]);
        assert!(form_field(&ctrl, &session, "shape").unwrap().mono);
    }

    // parity: NodeFormTests::severalTagsAddsRowsTogglesInputPortsAndWires
    #[test]
    fn several_tags_adds_rows_toggles_input_ports_and_wires() {
        let (session, mut ctrl) = setup();
        let num = ctrl
            .add_node("values.number", 0.0, 0.0, None, None, &session)
            .unwrap();
        let many = ctrl
            .add_node("tags.tags", 200.0, 0.0, None, None, &session)
            .unwrap();
        ctrl.set_selection(vec![many.clone()]);

        assert!(ctrl.set_selected_field(
            "tags",
            &json!([{"tag": "frz", "value": 0.0, "input": true}]),
            &session
        ));
        let rows = form_field(&ctrl, &session, "tags").unwrap().tag_rows;
        assert_eq!(rows.len(), 1);
        assert!(rows[0].input);
        assert!(
            ctrl.connect_ports(&num, "value", &many, "frz", &session)
                .is_none()
        );
        let wired_rows = form_field(&ctrl, &session, "tags").unwrap().tag_rows;
        assert_eq!(wired_rows[0].from_node.as_deref(), Some(num.as_str()));

        assert!(ctrl.set_selected_field(
            "tags",
            &json!([{"tag": "frz", "value": 0.0, "input": false}]),
            &session
        ));
        assert!(!ctrl.wires().iter().any(|w| w.to_node == many));

        assert!(ctrl.set_selected_field("tags", &json!([]), &session));
        assert!(
            form_field(&ctrl, &session, "tags")
                .unwrap()
                .tag_rows
                .is_empty()
        );
    }

    // parity: NodeFormTests::severalTagsTakesRowsFromAJavaScriptArray
    #[test]
    fn several_tags_takes_rows_from_a_java_script_array() {
        let (session, mut ctrl) = setup();
        let many = ctrl
            .add_node("tags.tags", 0.0, 0.0, None, None, &session)
            .unwrap();
        ctrl.set_selection(vec![many]);
        assert!(ctrl.set_selected_field(
            "tags",
            &json!([{"tag": "frz", "value": 30, "input": false}]),
            &session
        ));
        let rows = form_field(&ctrl, &session, "tags").unwrap().tag_rows;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].meta.tag, "frz");
    }

    // parity: NodeFormTests::movePiecesShowsPathFieldsRefusesBadPathAndShowsLuaErrorAboveTrustLine
    #[test]
    fn move_pieces_shows_path_fields_refuses_bad_path_and_shows_lua_error_above_trust_line() {
        struct SyntaxCheckLua;
        impl LuaNodeExecutor for SyntaxCheckLua {
            fn run(&self, call: &NodeCall) -> Result<NodeRows, NodeFailure> {
                if call.code.contains("u.x +") && !call.code.contains("u.x + 1") {
                    return Err(NodeFailure {
                        message: "code:1: unexpected symbol near '<eof>'".to_owned(),
                        stops_run: false,
                    });
                }
                Ok(Vec::new())
            }
        }

        let (session, mut ctrl) = setup();
        ctrl.set_lua_factory(Some(Box::new(|| Arc::new(SyntaxCheckLua))));
        let mv = ctrl
            .add_node("tags.move", 0.0, 0.0, None, None, &session)
            .unwrap();
        ctrl.set_selection(vec![mv]);
        assert!(form_field(&ctrl, &session, "from").is_some());
        assert!(form_field(&ctrl, &session, "path").is_none());

        assert!(ctrl.set_selected_field("mode", &json!("pieces"), &session));
        assert!(form_field(&ctrl, &session, "from").is_none());
        assert!(form_field(&ctrl, &session, "to").is_none());
        assert!(
            form_field(&ctrl, &session, "path")
                .unwrap()
                .placeholder
                .is_some()
        );
        assert_eq!(
            ctrl.field_refusal("path", &json!("10, 20")).as_deref(),
            Some("Enter at least two points as x1, y1, x2, y2…")
        );
        assert!(
            ctrl.field_refusal("path", &json!("10, 20, 30, 40"))
                .is_none()
        );

        let expr = form_field(&ctrl, &session, "path_expression").unwrap();
        assert!(expr.code);
        assert_eq!(
            expr.placeholder.as_deref(),
            Some("Lua, e.g. u.x + t * 80, u.y")
        );
        assert!(ctrl.set_selected_field("path_expression", &json!("u.x +"), &session));
        assert!(ctrl.has_lua());
        assert!(!ctrl.trusted());

        let layout = compute_inspector_layout(
            &ctrl.form(session.document()).unwrap(),
            ctrl.inspector(session.document()).as_ref(),
            340.0,
            ctrl.trusted(),
        );
        let expr_l = layout
            .fields
            .iter()
            .find(|f| f.name == "path_expression")
            .unwrap();
        assert!(
            expr_l
                .problem
                .as_deref()
                .unwrap()
                .starts_with("Path expression:1:")
        );
        assert_eq!(
            expr_l.trust_notice.as_deref(),
            Some(
                "Nothing runs until you trust the file’s Lua: choose Preview in the notice above."
            )
        );
        for f in &layout.fields {
            assert!(!f.label_truncated, "tags.move field {} truncated", f.name);
        }
    }

    // parity: NodeFormTests::audioPeaksShowsAnchorAndVideoFrameHint
    #[test]
    fn audio_peaks_shows_anchor_and_video_frame_hint() {
        let (session, mut ctrl) = setup();
        let peaks = ctrl
            .add_node("audio.peaks", 0.0, 0.0, None, None, &session)
            .unwrap();
        ctrl.set_selection(vec![peaks.clone()]);
        let anchor = form_field(&ctrl, &session, "anchor").unwrap();
        let labels: Vec<&str> = anchor
            .choice_items
            .iter()
            .map(|c| c.label.as_str())
            .collect();
        assert_eq!(labels, ["Span", "Start", "Middle", "End"]);

        let wide = compute_inspector_layout(
            &ctrl.form(session.document()).unwrap(),
            ctrl.inspector(session.document()).as_ref(),
            420.0,
            true,
        );
        assert_eq!(
            wide.fields
                .iter()
                .find(|f| f.name == "anchor")
                .unwrap()
                .control,
            FieldControlKind::SegmentedChoices
        );
        assert!(ctrl.set_selected_field("anchor", &json!("middle"), &session));
        assert_eq!(
            stored_field(&mut ctrl, &session, &peaks, "anchor")
                .unwrap()
                .as_str(),
            Some("middle")
        );
        assert_eq!(
            wide.fields
                .iter()
                .find(|f| f.name == "smoothing")
                .unwrap()
                .range_text,
            "At least 0"
        );

        ctrl.set_video_fps(25.0);
        assert!(ctrl.set_selected_field("smoothing", &json!(80), &session));
        assert_eq!(
            form_field(&ctrl, &session, "smoothing")
                .unwrap()
                .suffix
                .as_deref(),
            Some("≈ 2 frames")
        );
        assert!(ctrl.set_selected_field("smoothing", &json!(40), &session));
        assert_eq!(
            form_field(&ctrl, &session, "smoothing")
                .unwrap()
                .suffix
                .as_deref(),
            Some("≈ 1 frame")
        );
        ctrl.set_video_fps(0.0);
        assert!(
            form_field(&ctrl, &session, "smoothing")
                .unwrap()
                .suffix
                .is_none()
        );
    }

    // parity: NodeFormTests::relativePlacementShowsRotationAndScaleOnlyWhenChecked
    #[test]
    fn relative_placement_shows_rotation_and_scale_only_when_checked() {
        let (session, mut ctrl) = setup();
        for ty in ["units.array", "tags.move"] {
            let node = ctrl.add_node(ty, 0.0, 0.0, None, None, &session).unwrap();
            ctrl.set_selection(vec![node]);
            assert!(form_field(&ctrl, &session, "rotation").is_none());
            assert!(form_field(&ctrl, &session, "scale").is_none());
            assert!(ctrl.set_selected_field("relative", &json!(true), &session));
            let names: Vec<String> = ctrl
                .form(session.document())
                .unwrap()
                .fields
                .into_iter()
                .map(|f| f.name)
                .collect();
            let rel = names.iter().position(|n| n == "relative").unwrap();
            assert_eq!(names[rel + 1], "rotation");
            assert_eq!(names[rel + 2], "scale");
        }
    }

    // parity: NodeFormTests::problemsPillUsesWorstSeverityAndBlocksOnlyOnError
    #[test]
    fn problems_pill_uses_worst_severity_and_blocks_only_on_error() {
        let (mut session, mut ctrl) = setup();
        let audio_idx = node_graph_presets()
            .iter()
            .position(|p| p.example == "audio-pulse")
            .unwrap();
        assert!(ctrl.add_preset(audio_idx, &mut session));
        let pill1 = mode_bar_problems_pill(&ctrl);
        assert_eq!(pill1.count, 1);
        assert_eq!(pill1.label, "1 problem");
        assert_eq!(pill1.worst_severity, "warning");
        assert!(pill1.apply_enabled);
        assert!(!pill1.popup_heading.contains("Apply waits"));

        let bad = ctrl
            .add_node("math.calculate", 0.0, 0.0, None, None, &session)
            .unwrap();
        ctrl.set_field(&bad, "op", &json!("square_root"), &session);
        ctrl.set_field(&bad, "a", &json!(-1.0), &session);
        assert!(
            ctrl.connect_ports(&bad, "result", "grow", "b", &session)
                .is_none()
        );
        let pill2 = mode_bar_problems_pill(&ctrl);
        assert!(pill2.count >= 2);
        assert_eq!(pill2.worst_severity, "error");
        assert!(!pill2.apply_enabled);
        assert!(
            pill2
                .popup_heading
                .ends_with(" · Apply waits until they’re fixed")
        );
    }

    // parity: NodeFormTests::forEachShowsKeepTagsAndSourceTagsListsItsOutputs
    #[test]
    fn for_each_shows_keep_tags_and_source_tags_lists_its_outputs() {
        let (session, mut ctrl) = setup();
        let fe = ctrl
            .add_node("units.for_each", 0.0, 0.0, None, None, &session)
            .unwrap();
        ctrl.set_selection(vec![fe.clone()]);
        assert_eq!(
            stored_field(&mut ctrl, &session, &fe, "keep_tags")
                .unwrap()
                .as_bool(),
            Some(false)
        );
        assert!(ctrl.set_selected_field("keep_tags", &json!(true), &session));
        assert_eq!(
            stored_field(&mut ctrl, &session, &fe, "keep_tags")
                .unwrap()
                .as_bool(),
            Some(true)
        );

        let src = ctrl
            .add_node("units.source_tags", 0.0, 200.0, None, None, &session)
            .unwrap();
        ctrl.set_selection(vec![src]);
        assert!(ctrl.form(session.document()).unwrap().fields.is_empty());
        let outputs: Vec<String> = ctrl
            .inspector(session.document())
            .unwrap()
            .outputs
            .into_iter()
            .map(|(n, _)| n)
            .collect();
        assert_eq!(
            outputs,
            vec![
                "position",
                "origin",
                "primary",
                "secondary",
                "outline",
                "back",
                "primary_alpha",
                "secondary_alpha",
                "outline_alpha",
                "back_alpha",
                "size",
                "scale_x",
                "scale_y",
                "rotation",
                "alignment",
                "has_position",
            ]
        );
    }

    // parity: NodeFormTests::buildExportShowsDismissibleNoticeInModeBar
    #[test]
    fn build_export_shows_dismissible_notice_in_mode_bar() {
        let (mut session, mut ctrl) = setup();
        let build = ctrl
            .add_node("output.build", 220.0, 0.0, None, None, &session)
            .unwrap();
        assert!(
            ctrl.connect_ports("syl", "units", &build, "units", &session)
                .is_none()
        );
        assert!(
            ctrl.connect_ports(&build, "units", "emit", "units", &session)
                .is_none()
        );
        assert!(ctrl.export_notice().is_empty());
        let res = ctrl.export_as_template(false, &mut session);
        assert!(res.blockers.is_empty());
        assert!(!ctrl.export_notice().is_empty());
        assert!(ctrl.export_notice().contains("HikariSub’s fonts"));
        ctrl.dismiss_export_notice();
        assert!(ctrl.export_notice().is_empty());
    }

    #[test]
    fn tag_editor_screenshots() {
        let _guard = GPUI_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let result = hikari_test_support::run_headless(async move |session| {
            session.update(install_shell_globals);
            let desc = NodePanelRegistration.descriptor();
            assert_eq!(desc.name, PANEL_NODE_EFFECTS);

            let i18n = session.update(|cx| cx.new(|_| I18nEntity::new(I18n::bundled())));
            let view = session.update(|cx| {
                cx.new(|cx| {
                    let mut v = NodePanelView::new(Some(i18n.clone()), cx);
                    let mut doc_session =
                        DocumentSession::from_loaded(load_ass(KARAOKE_ASS.as_bytes()));
                    v.controller_mut().set_shown(true, Some(&mut doc_session));
                    assert!(v.controller_mut().new_graph(&mut doc_session));
                    let tag = v
                        .controller_mut()
                        .add_node("tags.tag", 80.0, 120.0, None, None, &doc_session)
                        .unwrap();
                    let many = v
                        .controller_mut()
                        .add_node("tags.tags", 320.0, 120.0, None, None, &doc_session)
                        .unwrap();
                    v.controller_mut().set_selection(vec![many]);
                    let _ = v.controller_mut().set_selected_field(
                        "tags",
                        &json!([
                            {"tag": "frz", "value": 15.0, "input": true},
                            {"tag": "1c", "value": "#40A0FF", "input": false},
                            {"tag": "pos", "value": [640.0, 360.0], "input": false},
                            {"tag": "fn", "value": "Sans", "input": false}
                        ]),
                        &doc_session,
                    );
                    v.controller_mut().set_selection(vec![tag]);
                    let _ =
                        v.controller_mut()
                            .set_selected_field("tag", &json!("frz"), &doc_session);
                    v.set_session(doc_session);
                    v
                })
            });

            let win = session
                .open_window(size(px(1366.0), px(768.0)), move |_w, _cx| view.clone())
                .await?;

            let mut corners = Vec::new();
            for builtin in [
                BuiltinTheme::Light,
                BuiltinTheme::Dark,
                BuiltinTheme::HighContrastBlack,
            ] {
                session.update(|cx| {
                    set_active_theme(
                        builtin.id(),
                        builtin_resolved(builtin, &ThemePicks::default()),
                        cx,
                    );
                });
                let frame = session.capture_frame(win)?;
                assert_eq!((frame.width, frame.height), (1366, 768));
                assert!(
                    frame.rgba.as_chunks::<4>().0.iter().any(|p| p[3] == 255),
                    "theme {:?} should render opaque pixels",
                    builtin
                );
                corners.push(frame.rgba[0..4].to_vec());
            }
            assert_ne!(corners[0], corners[1], "Light and Dark must differ");
            Ok(())
        });
        result.expect("headless NodePanelView Light/Dark/HC render should succeed");
    }

    #[test]
    fn node_graph_shortcuts_screenshots() {
        let _guard = GPUI_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let result = hikari_test_support::run_headless(async move |session| {
            session.update(install_shell_globals);
            let keymap = Keymap::with_defaults();
            let node_graph_count = keymap
                .all_bindings()
                .into_iter()
                .filter(|b| b.window == HotkeyWindow::NodeGraph)
                .count();
            assert_eq!(node_graph_count, 29);

            let view = session.update(|cx| cx.new(|cx| NodeShortcutsView::new(keymap.clone(), cx)));
            let win = session
                .open_window(size(px(1366.0), px(768.0)), {
                    let view = view.clone();
                    move |_w, _cx| view
                })
                .await?;

            let mut corners = Vec::new();
            for builtin in BuiltinTheme::ALL {
                session.update(|cx| {
                    set_active_theme(
                        builtin.id(),
                        builtin_resolved(builtin, &ThemePicks::default()),
                        cx,
                    );
                    view.update(cx, |v, cx| {
                        v.set_scope_filter(Some(HotkeyWindow::NodeGraph));
                        v.set_search("");
                        assert_eq!(v.visible_rows().len(), 29);
                        cx.notify();
                    });
                });
                let frame_scope = session.capture_frame(win)?;
                assert_eq!((frame_scope.width, frame_scope.height), (1366, 768));
                corners.push(frame_scope.rgba[0..4].to_vec());

                session.update(|cx| {
                    view.update(cx, |v, cx| {
                        v.set_scope_filter(None);
                        v.set_search("node");
                        assert!(!v.visible_rows().is_empty());
                        cx.notify();
                    });
                });
                let frame_search = session.capture_frame(win)?;
                assert_eq!((frame_search.width, frame_search.height), (1366, 768));
            }
            assert_ne!(corners[0], corners[1], "Light and Dark must differ");
            Ok(())
        });
        result.expect("headless NodeShortcutsView Light/Dark/HCW/HCB render should succeed");
    }

    fn write_rgba_png(path: &std::path::Path, width: u32, height: u32, rgba: &[u8]) {
        fn crc32(data: &[u8]) -> u32 {
            let mut crc = 0xFFFF_FFFF_u32;
            for &b in data {
                crc ^= u32::from(b);
                for _ in 0..8 {
                    let mask = (crc & 1).wrapping_neg();
                    crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
                }
            }
            !crc
        }
        fn push_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
            out.extend_from_slice(&(data.len() as u32).to_be_bytes());
            out.extend_from_slice(kind);
            out.extend_from_slice(data);
            let mut crc_buf = Vec::with_capacity(4 + data.len());
            crc_buf.extend_from_slice(kind);
            crc_buf.extend_from_slice(data);
            out.extend_from_slice(&crc32(&crc_buf).to_be_bytes());
        }

        let row_bytes = (width as usize) * 4;
        let mut raw = Vec::with_capacity((height as usize) * (row_bytes + 1));
        for y in 0..(height as usize) {
            raw.push(0);
            raw.extend_from_slice(&rgba[y * row_bytes..(y + 1) * row_bytes]);
        }

        let mut adler_a = 1_u32;
        let mut adler_b = 0_u32;
        for &b in &raw {
            adler_a = (adler_a + u32::from(b)) % 65_521;
            adler_b = (adler_b + adler_a) % 65_521;
        }
        let adler = (adler_b << 16) | adler_a;

        let mut zlib = Vec::with_capacity(raw.len() + (raw.len() / 65_535 + 1) * 5 + 6);
        zlib.push(0x78);
        zlib.push(0x01);
        let mut offset = 0;
        while offset < raw.len() {
            let end = (offset + 65_535).min(raw.len());
            let chunk = &raw[offset..end];
            let is_last = end == raw.len();
            zlib.push(u8::from(is_last));
            let len = chunk.len() as u16;
            zlib.extend_from_slice(&len.to_le_bytes());
            zlib.extend_from_slice(&(!len).to_le_bytes());
            zlib.extend_from_slice(chunk);
            offset = end;
        }
        zlib.extend_from_slice(&adler.to_be_bytes());

        let mut png = Vec::new();
        png.extend_from_slice(b"\x89PNG\r\n\x1a\n");
        let mut ihdr = Vec::with_capacity(13);
        ihdr.extend_from_slice(&width.to_be_bytes());
        ihdr.extend_from_slice(&height.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
        push_chunk(&mut png, b"IHDR", &ihdr);
        push_chunk(&mut png, b"IDAT", &zlib);
        push_chunk(&mut png, b"IEND", &[]);
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        std::fs::write(path, png).expect("write PNG screenshot");
    }

    #[test]
    fn choice_display_names_card_labels_segmented_and_grouped_dropdown() {
        let (mut session, mut ctrl) = setup();
        let fe = ctrl
            .add_node("units.for_each", 40.0, 40.0, None, None, &session)
            .unwrap();
        let calc = ctrl
            .add_node("math.calculate", 280.0, 40.0, None, None, &session)
            .unwrap();
        let grad = ctrl
            .add_node("units.clip_gradient", 520.0, 40.0, None, None, &session)
            .unwrap();
        ctrl.commit(&mut session);

        let cards = ctrl.nodes();
        let fe_card = cards.iter().find(|n| n.id == fe).unwrap();
        let skip_blank = fe_card
            .fields
            .iter()
            .find(|f| f.name == "skip_blank")
            .unwrap();
        assert_eq!(skip_blank.label, "Skip blank");
        let keep_tags = fe_card
            .fields
            .iter()
            .find(|f| f.name == "keep_tags")
            .unwrap();
        assert_eq!(keep_tags.label, "Keep tags");
        let unit_field = fe_card.fields.iter().find(|f| f.name == "unit").unwrap();
        assert_eq!(unit_field.label, "Unit");
        assert_eq!(unit_field.text, "Syllable");
        assert_eq!(unit_field.value, json!("syl"));

        let emit_card = cards.iter().find(|n| n.node_type == "output.emit").unwrap();
        let unit_text = emit_card
            .fields
            .iter()
            .find(|f| f.name == "unit_text")
            .unwrap();
        assert_eq!(unit_text.label, "Unit text");
        assert_eq!(unit_text.text, "Plain text");
        assert_eq!(unit_text.value, json!("stripped"));

        ctrl.set_selection(vec![grad.clone()]);
        let grad_form = ctrl.form(session.document()).unwrap();
        let grad_layout = compute_inspector_layout(&grad_form, None, 500.0, true);
        let dir_layout = grad_layout
            .fields
            .iter()
            .find(|f| f.name == "direction")
            .unwrap();
        assert_eq!(dir_layout.control, FieldControlKind::SegmentedChoices);
        let dir_row = grad_form
            .fields
            .iter()
            .find(|f| f.name == "direction")
            .unwrap();
        assert_eq!(dir_row.choice_items[0].id, "across");
        assert_eq!(dir_row.choice_items[0].label, "Across (left to right)");
        assert_eq!(dir_row.choice_items[1].id, "down");
        assert_eq!(dir_row.choice_items[1].label, "Down (top to bottom)");
        assert!(ctrl.set_selected_field("direction", &json!("down"), &session));
        assert_eq!(
            stored_field(&mut ctrl, &session, &grad, "direction"),
            Some(json!("down"))
        );

        ctrl.set_selection(vec![calc.clone()]);
        let calc_form = ctrl.form(session.document()).unwrap();
        let op_row = calc_form.fields.iter().find(|f| f.name == "op").unwrap();
        let mut dd = ChoiceDropdownState::default();
        dd.open(
            "op",
            op_row.value.as_ref().and_then(|v| v.as_str()),
            &op_row.choice_items,
        );
        let all_rows = dd.rows(&op_row.choice_items);
        assert!(
            all_rows
                .iter()
                .any(|r| r.kind == ChoiceDropdownRowKind::GroupHeading && r.label == "Arithmetic")
        );
        assert!(all_rows.iter().any(|r| {
            r.kind == ChoiceDropdownRowKind::GroupHeading && r.label == "Curves & mapping"
        }));
        assert!(
            all_rows
                .iter()
                .filter(|r| r.kind == ChoiceDropdownRowKind::Option)
                .all(|r| !r.label.is_empty() && r.tooltip_id.as_deref() == Some(r.id.as_str()))
        );

        dd.set_search("Map range", &op_row.choice_items);
        assert_eq!(
            dd.highlighted_option(&op_row.choice_items).map(|r| r.id),
            Some("map_range".to_owned())
        );
        dd.set_search("map_range", &op_row.choice_items);
        assert_eq!(
            dd.highlighted_option(&op_row.choice_items).map(|r| r.label),
            Some("Map range".to_owned())
        );

        dd.set_search("nonexistent_op_xyz", &op_row.choice_items);
        assert!(dd.rows(&op_row.choice_items).is_empty());

        dd.set_search("", &op_row.choice_items);
        let first_hl = dd.highlighted_option(&op_row.choice_items).unwrap().id;
        assert_eq!(
            dd.handle_key("down", None, &op_row.choice_items),
            ChoiceDropdownKeyOutcome::Updated
        );
        let second_hl = dd.highlighted_option(&op_row.choice_items).unwrap().id;
        assert_ne!(first_hl, second_hl);
        assert_eq!(
            dd.handle_key("up", None, &op_row.choice_items),
            ChoiceDropdownKeyOutcome::Updated
        );
        assert_eq!(
            dd.highlighted_option(&op_row.choice_items).unwrap().id,
            first_hl
        );

        dd.set_search("map_range", &op_row.choice_items);
        assert_eq!(
            dd.handle_key("enter", None, &op_row.choice_items),
            ChoiceDropdownKeyOutcome::Confirmed("map_range".to_owned())
        );
        assert!(!dd.is_open_for("op"));
        assert!(ctrl.set_selected_field("op", &json!("map_range"), &session));
        ctrl.commit(&mut session);
        assert_eq!(
            stored_field(&mut ctrl, &session, &calc, "op"),
            Some(json!("map_range"))
        );
        let calc_card = ctrl.nodes().into_iter().find(|n| n.id == calc).unwrap();
        let op_card = calc_card.fields.iter().find(|f| f.name == "op").unwrap();
        assert_eq!(op_card.label, "Op");
        assert_eq!(op_card.text, "Map range");
        assert_eq!(op_card.value, json!("map_range"));
    }

    #[test]
    fn choice_dropdown_screenshots_light_dark_hc_1366x768() {
        let _guard = GPUI_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let result = hikari_test_support::run_headless(async move |session| {
            let i18n = session.update(|cx| {
                install_shell_globals(cx);
                cx.new(|_| I18nEntity::new(I18n::bundled()))
            });
            let doc_session = {
                let mut s = DocumentSession::from_loaded(load_ass(KARAOKE_ASS.as_bytes()));
                let mut c = NodeEffectsController::new();
                c.set_editable(true);
                c.set_i18n(I18n::bundled());
                c.set_shown(true, Some(&mut s));
                assert!(c.new_graph(&mut s));
                let _ = c.add_node("math.calculate", 260.0, 80.0, None, None, &s);
                let _ = c.add_node("units.clip_gradient", 260.0, 260.0, None, None, &s);
                c.commit(&mut s);
                s
            };

            let view = session.update(|cx| {
                cx.new(|cx| {
                    let mut v = NodePanelView::new(Some(i18n.clone()), cx);
                    v.set_inspector_width(380.0);
                    v.set_session(doc_session);
                    let calc_id = v
                        .controller()
                        .nodes()
                        .into_iter()
                        .find(|n| n.node_type == "math.calculate")
                        .unwrap()
                        .id;
                    let grad_id = v
                        .controller()
                        .nodes()
                        .into_iter()
                        .find(|n| n.node_type == "units.clip_gradient")
                        .unwrap()
                        .id;

                    v.controller_mut().set_selection(vec![grad_id.clone()]);
                    assert!(v.select_choice_option("direction", "down"));
                    {
                        let s = v.session().unwrap();
                        let form = v.controller().form(s.document()).unwrap();
                        let dir = form.fields.iter().find(|f| f.name == "direction").unwrap();
                        assert_eq!(dir.value, Some(json!("down")));
                    }

                    v.controller_mut().set_selection(vec![calc_id.clone()]);
                    assert!(v.open_choice_dropdown("op"));
                    for ch in "map_range".chars() {
                        assert!(
                            v.handle_choice_dropdown_key(&ch.to_string(), Some(&ch.to_string()))
                        );
                    }
                    assert!(v.handle_choice_dropdown_key("enter", None));
                    assert!(!v.choice_dropdown().is_open_for("op"));
                    v.commit_session();
                    {
                        let s = v.session().unwrap();
                        let g = document_graphs(s.document())
                            .into_iter()
                            .next()
                            .and_then(|dg| dg.graph.ok())
                            .unwrap();
                        let json_str = graph_text(&g);
                        assert!(
                            json_str.contains("\"map_range\""),
                            "serialized graph must keep canonical id: {json_str}"
                        );
                        assert!(
                            !json_str.contains("\"Map range\""),
                            "serialized graph must not store display label: {json_str}"
                        );
                    }

                    assert!(v.open_choice_dropdown("op"));
                    assert!(v.handle_choice_dropdown_key("down", None));
                    assert!(v.handle_choice_dropdown_key("escape", None));
                    assert!(!v.choice_dropdown().is_open_for("op"));
                    {
                        let s = v.session().unwrap();
                        let form = v.controller().form(s.document()).unwrap();
                        let op = form.fields.iter().find(|f| f.name == "op").unwrap();
                        assert_eq!(op.value, Some(json!("map_range")));
                    }

                    assert!(v.open_choice_dropdown("op"));
                    v
                })
            });

            let win = session
                .open_window(size(px(1366.0), px(768.0)), move |_w, _cx| view.clone())
                .await?;

            let save_dir = std::env::var_os("HIKARI_SAVE_1621_SHOTS").map(std::path::PathBuf::from);
            let mut corners = Vec::new();
            for (builtin, file_name) in [
                (BuiltinTheme::Light, "light.png"),
                (BuiltinTheme::Dark, "dark.png"),
                (BuiltinTheme::HighContrastBlack, "high-contrast.png"),
            ] {
                session.update(|cx| {
                    set_active_theme(
                        builtin.id(),
                        builtin_resolved(builtin, &ThemePicks::default()),
                        cx,
                    );
                });
                let frame = session.capture_frame(win)?;
                assert_eq!((frame.width, frame.height), (1366, 768));
                assert!(
                    frame.rgba.as_chunks::<4>().0.iter().any(|p| p[3] == 255),
                    "theme {:?} should render opaque pixels",
                    builtin
                );
                if let Some(dir) = &save_dir {
                    write_rgba_png(&dir.join(file_name), frame.width, frame.height, &frame.rgba);
                }
                corners.push(frame.rgba[0..4].to_vec());
            }
            assert_ne!(corners[0], corners[1], "Light and Dark must differ");
            assert_ne!(corners[1], corners[2], "Dark and High-Contrast must differ");
            Ok(())
        });
        result.expect("headless #1621 choice dropdown 1366x768 screenshots should succeed");
    }

    // parity: ShellTest::nodeGraphRenameAsksInTheInputBoxOneAtATime
    #[test]
    fn node_graph_rename_asks_in_the_input_box_one_at_a_time() {
        let _guard = GPUI_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let result = hikari_test_support::run_headless(async move |session| {
            let i18n = session.update(|cx| {
                install_shell_globals(cx);
                cx.new(|_| I18nEntity::new(I18n::bundled()))
            });
            let view = session.update(|cx| {
                cx.new(|cx| {
                    let mut v = NodePanelView::new(Some(i18n.clone()), cx);
                    v.controller_mut().set_measure(Some(Arc::new(FakeMeasure)));
                    let mut doc = DocumentSession::from_loaded(load_ass(KARAOKE_ASS.as_bytes()));
                    v.controller_mut().set_shown(true, Some(&mut doc));
                    assert!(v.controller_mut().add_preset(0, &mut doc));
                    v.set_session(doc);
                    v
                })
            });

            session.update(|cx| {
                view.update(cx, |v, cx| {
                    let original = v.controller().name().to_owned();
                    assert!(v.open_graph_rename(cx));
                    assert!(v.graph_rename().opened);
                    assert_eq!(v.graph_rename().text, original);
                    assert_eq!(v.graph_rename().prompt, "Graph name");

                    assert!(!v.accept_graph_rename("a/b"));
                    assert_eq!(v.graph_rename().severity, "error");
                    assert_eq!(
                        Some(v.graph_rename().message.clone()),
                        v.controller().graph_name_problem("a/b")
                    );
                    assert!(v.graph_rename().opened);
                    assert_eq!(v.controller().name(), original);

                    assert!(v.accept_graph_rename("glow"));
                    assert!(!v.graph_rename().opened);
                    assert_eq!(v.controller().name(), "glow");

                    assert!(v.open_graph_rename(cx));
                    assert!(v.graph_rename().opened);
                    assert!(v.graph_rename().message.is_empty());

                    v.open_quick_open();
                    assert!(v.quick_open_opened());
                    assert!(!v.graph_rename().opened);

                    assert!(v.open_graph_rename(cx));
                    assert!(v.graph_rename().opened);
                    assert!(!v.quick_open_opened());

                    v.cancel_graph_rename();
                    assert!(!v.graph_rename().opened);
                    assert_eq!(v.controller().name(), "glow");

                    v.leave_node_effects();
                    assert!(!v.controller().shown());
                });
            });
            Ok(())
        });
        result.expect("node_graph_rename_asks_in_the_input_box_one_at_a_time");
    }

    // parity: ShellTest::nodeModeBarShowsProblemsAsAPillWithAList
    #[test]
    fn node_mode_bar_shows_problems_as_a_pill_with_a_list() {
        let _guard = GPUI_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let result = hikari_test_support::run_headless(async move |session| {
            let i18n = session.update(|cx| {
                install_shell_globals(cx);
                cx.new(|_| I18nEntity::new(I18n::bundled()))
            });
            let view = session.update(|cx| {
                cx.new(|cx| {
                    let mut v = NodePanelView::new(Some(i18n.clone()), cx);
                    v.controller_mut().set_measure(Some(Arc::new(FakeMeasure)));
                    let mut doc = DocumentSession::from_loaded(load_ass(KARAOKE_ASS.as_bytes()));
                    v.controller_mut().set_shown(true, Some(&mut doc));
                    assert!(v.controller_mut().add_preset(0, &mut doc));
                    v.set_session(doc);
                    v
                })
            });

            let win = session
                .open_window(size(px(960.0), px(640.0)), {
                    let v = view.clone();
                    move |_w, _cx| v.clone()
                })
                .await?;

            session.update(|cx| {
                view.update(cx, |v, cx| {
                    let pill0 = hikari_node_panel::mode_bar_problems_pill(v.controller());
                    assert_eq!(pill0.label, "No problems");
                    assert!(!pill0.pill_enabled);
                    assert!(pill0.apply_enabled);

                    let mut doc = v.take_session().unwrap();
                    assert!(v.controller_mut().apply(false, &mut doc));
                    v.controller_mut().remove_node("emit", &doc);
                    v.set_session(doc);

                    let pill1 = hikari_node_panel::mode_bar_problems_pill(v.controller());
                    assert!(pill1.count >= 1);
                    assert!(pill1.pill_enabled);
                    assert_eq!(pill1.worst_severity, "error");
                    assert!(!pill1.apply_enabled);
                    assert!(pill1.apply_arrow_enabled);
                    assert!(pill1.apply_arrow_quiet);
                    assert!(!pill1.apply_arrow_filled);
                    assert!(
                        pill1
                            .popup_heading
                            .ends_with(" · Apply waits until it’s fixed")
                            || pill1
                                .popup_heading
                                .ends_with(" · Apply waits until they’re fixed"),
                        "heading: {}",
                        pill1.popup_heading
                    );
                    assert!(
                        pill1.rows.iter().any(|r| {
                            r.message == "The graph has no Emit node, so it writes no Line"
                                && r.icon_role == "notice-error"
                                && r.severity == "error"
                        }),
                        "rows: {:?}",
                        pill1.rows
                    );
                    assert!(v.open_problems_popup());
                    assert!(v.problems_popup_open());
                    cx.notify();
                });
            });
            let _ = session.capture_frame(win)?;

            session.update(|cx| {
                view.update(cx, |v, _cx| {
                    v.close_problems_popup();
                    assert!(!v.problems_popup_open());
                    v.leave_node_effects();
                    assert!(!v.controller().shown());
                });
            });
            Ok(())
        });
        result.expect("node_mode_bar_shows_problems_as_a_pill_with_a_list");
    }

    // parity: ShellTest::nodeGraphMenuIsAnOptionsMenuWithPlainExportRows
    #[test]
    fn node_graph_menu_is_an_options_menu_with_plain_export_rows() {
        let menu = hikari_node_panel::node_graph_menu();
        assert_eq!(menu.button_icon_role, "panel-menu");
        assert_eq!(menu.button_text, "More options");
        assert_eq!(menu.library_title, "From the library");
        assert_eq!(menu.from_library_text, "From the library");
        assert!(menu.preset_entries.len() >= 2);
        assert_eq!(menu.preset_entries[0].id, "nodeKaraokeHeading");
        assert_eq!(menu.preset_entries[0].text, "For karaoke lines");
        assert!(menu.preset_entries[0].heading);
        assert_eq!(menu.preset_entries[1].id, "nodePreset_0");
        assert!(!menu.preset_entries[1].heading);
        assert_eq!(menu.export_rows.len(), 2);
        for (expected_id, row) in ["nodeExportKaraOK", "nodeExportStock"]
            .into_iter()
            .zip(&menu.export_rows)
        {
            assert_eq!(row.id, expected_id);
            assert!(!row.checkable);
            assert_eq!(row.icon_role, "export");
        }
    }

    // parity: ShellTest::nodeEffectsPreviewRedrawsThePausedFrameAndUndoTakesBackAPendingEdit
    #[test]
    fn node_effects_preview_redraws_the_paused_frame_and_undo_takes_back_a_pending_edit() {
        let script = "[Script Info]\nScriptType: v4.00+\nPlayResX: 320\nPlayResY: 240\n\n\
            [V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, \
            OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, \
            Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
            Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\n\
            [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
            Dialogue: 0,0:00:00.00,0:00:10.00,Default,,0,0,0,,Wafer gym\n";
        let mut session = DocumentSession::from_loaded(load_ass(script.as_bytes()));
        let first_id = session.document().lines().next().unwrap().id;
        let mut sel = hikari_document::Selection::default();
        sel.selected.insert(first_id);
        sel.active = Some(first_id);
        session.set_selection(sel);

        let mut ctrl = NodeEffectsController::new();
        ctrl.set_editable(true);
        ctrl.set_i18n(I18n::bundled());
        ctrl.set_measure(Some(Arc::new(FakeMeasure)));
        ctrl.set_shown(true, Some(&mut session));

        let shake_idx = hikari_node_effects::typesetting_graphs()
            .iter()
            .position(|g| g.id == "shake")
            .expect("shake typesetting preset");
        assert!(ctrl.add_typesetting_graph(shake_idx, &mut session));
        assert!(ctrl.video_preview());
        assert_eq!(ctrl.source_number(session.document()), 2);

        let badge_outside =
            hikari_node_panel::video_node_badge_text(&ctrl, session.document(), Some(15_000))
                .expect("badge visible");
        assert!(
            badge_outside.contains("no source line here"),
            "badge: {badge_outside}"
        );
        let initial_preview: Vec<Vec<u8>> =
            ctrl.preview_lines().into_iter().map(|l| l.text).collect();
        assert!(!initial_preview.is_empty());
        ctrl.commit(&mut session);

        ctrl.set_field("amplitude", "value", &json!(80.0), &session);
        let shaken_preview: Vec<Vec<u8>> =
            ctrl.preview_lines().into_iter().map(|l| l.text).collect();
        assert_ne!(shaken_preview, initial_preview);
        ctrl.commit(&mut session);

        let read_amplitude = |s: &DocumentSession, c: &NodeEffectsController| -> f64 {
            for dg in document_graphs(s.document()) {
                if Some(dg.line) == c.current()
                    && let Ok(g) = dg.graph
                {
                    for n in &g.nodes {
                        if n.id == "amplitude" {
                            return n
                                .fields
                                .get("value")
                                .and_then(serde_json::Value::as_f64)
                                .unwrap_or(-1.0);
                        }
                    }
                }
            }
            -1.0
        };
        assert_eq!(read_amplitude(&session, &ctrl), 80.0);

        ctrl.set_field("amplitude", "value", &json!(3.0), &session);
        assert!(ctrl.undo_graph(&mut session));
        assert_eq!(read_amplitude(&session, &ctrl), 80.0);
        assert!(session.can_redo());
        ctrl.commit(&mut session);
        assert_eq!(read_amplitude(&session, &ctrl), 80.0);

        ctrl.set_shown(false, Some(&mut session));
        assert!(!ctrl.shown());
    }

    // parity: ShellTest::nodeGraphKeysActOnTheCanvasAheadOfGlobalKeys
    #[test]
    fn node_graph_keys_act_on_the_canvas_ahead_of_global_keys() {
        let keymap = Keymap::with_defaults();
        let all = keymap.all_bindings();
        let pos_of = |action: &str| {
            all.iter()
                .position(|b| b.action == action)
                .unwrap_or_else(|| panic!("missing action {action}"))
        };
        assert!(pos_of("NODE_GRAPH_GROUP") > pos_of("AUDIO_TAP"));
        assert_eq!(
            keymap.shortcut_for("NODE_GRAPH_GROUP", Some(HotkeyWindow::NodeGraph)),
            Some("Ctrl-G")
        );
        assert_eq!(
            keymap.shortcut_for("GLOBAL_NODE_EFFECTS", Some(HotkeyWindow::Global)),
            Some("Ctrl-Shift-E")
        );

        let mut session = DocumentSession::from_loaded(load_ass(KARAOKE_ASS.as_bytes()));
        let mut ctrl = NodeEffectsController::new();
        ctrl.set_editable(true);
        ctrl.set_i18n(I18n::bundled());
        ctrl.set_shown(true, Some(&mut session));
        assert!(ctrl.new_graph(&mut session));
        let a = ctrl
            .add_node("math.random", 0.0, 0.0, None, None, &session)
            .unwrap();
        let b = ctrl
            .add_node("math.random", 200.0, 0.0, None, None, &session)
            .unwrap();
        ctrl.commit(&mut session);
        ctrl.set_selection(vec![a.clone(), b.clone()]);

        let mut canvas = hikari_node_panel::NodeCanvasState::new(keymap);
        let ctrl_g = gpui::Keystroke {
            modifiers: gpui::Modifiers {
                control: true,
                ..Default::default()
            },
            key: "g".to_owned(),
            key_char: None,
        };
        assert!(canvas.claims_key(&ctrl_g, &ctrl));
        assert!(canvas.handle_key(&ctrl_g, &mut ctrl, &mut session));
        assert!(ctrl.nodes().iter().all(|n| n.id != a));

        let enter = gpui::Keystroke {
            modifiers: gpui::Modifiers::default(),
            key: "enter".to_owned(),
            key_char: None,
        };
        assert!(canvas.handle_key(&enter, &mut ctrl, &mut session));
        assert_eq!(ctrl.path().len(), 1);

        let backspace = gpui::Keystroke {
            modifiers: gpui::Modifiers::default(),
            key: "backspace".to_owned(),
            key_char: None,
        };
        assert!(canvas.handle_key(&backspace, &mut ctrl, &mut session));
        assert!(ctrl.path().is_empty());

        ctrl.set_shown(false, Some(&mut session));
        assert!(!ctrl.shown());
    }

    // parity: ShellTest::nodeCompareWithTheSourceWorksFromGraphAndVideo
    #[test]
    fn node_compare_with_the_source_works_from_graph_and_video() {
        let _guard = GPUI_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let result = hikari_test_support::run_headless(async move |session| {
            let i18n = session.update(|cx| {
                install_shell_globals(cx);
                cx.new(|_| I18nEntity::new(I18n::bundled()))
            });
            let view = session.update(|cx| {
                cx.new(|cx| {
                    let mut v = NodePanelView::new(Some(i18n.clone()), cx);
                    v.controller_mut().set_measure(Some(Arc::new(FakeMeasure)));
                    let mut doc = DocumentSession::from_loaded(load_ass(KARAOKE_ASS.as_bytes()));
                    v.controller_mut().set_shown(true, Some(&mut doc));
                    assert!(v.controller_mut().add_preset(0, &mut doc));
                    v.controller_mut().commit(&mut doc);
                    v.set_session(doc);
                    v
                })
            });

            session.update(|cx| {
                view.update(cx, |v, _cx| {
                    assert!(v.controller().video_preview());
                    assert!(!v.controller().comparing_source());

                    assert!(v.handle_compare_key());
                    assert!(v.controller().comparing_source());
                    let badge = hikari_node_panel::video_node_badge_text(
                        v.controller(),
                        v.session().unwrap().document(),
                        Some(1_500),
                    )
                    .expect("badge text");
                    assert!(badge.contains("Source"), "badge: {badge}");
                    assert!(v.handle_compare_key());
                    assert!(!v.controller().comparing_source());

                    assert!(v.handle_compare_key());
                    assert!(v.controller().comparing_source());
                    assert!(v.handle_compare_key());
                    assert!(!v.controller().comparing_source());

                    assert!(v.click_compare_badge());
                    assert!(v.controller().comparing_source());
                    assert!(v.click_compare_badge());
                    assert!(!v.controller().comparing_source());

                    v.leave_node_effects();
                    assert!(!v.controller().shown());
                    assert!(!v.handle_compare_key());
                    assert!(!v.controller().comparing_source());
                });
            });
            Ok(())
        });
        result.expect("node_compare_with_the_source_works_from_graph_and_video");
    }
}
