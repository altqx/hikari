use hikari_editor_core::{
    PluginSnippet, ProviderRow, SnippetWalk, TAG_ENTRIES, TAG_LIST_MAX_VISIBLE, TagCompletion,
    TagListController, TagListOptions, TagListPut,
};
use hikari_seams::EditorField;

fn core_rows(completion: &TagCompletion) -> Vec<String> {
    completion
        .list()
        .map(|l| {
            l.shown_entries()
                .into_iter()
                .map(|i| TAG_ENTRIES[i].tag.to_owned())
                .collect()
        })
        .unwrap_or_default()
}

fn provider_row(
    label: &str,
    insert: &str,
    detail: &str,
    source: &str,
    from: usize,
    to: usize,
    snippet: bool,
) -> ProviderRow {
    ProviderRow {
        label: label.into(),
        insert: insert.into(),
        detail: detail.into(),
        source: source.into(),
        from,
        to,
        snippet,
    }
}

#[test]
fn without_answers_the_tag_list_is_the_cores_own() {
    for wired in [false, true] {
        let mut c = TagListController::new();
        let mut core = TagCompletion::new();
        let text = "{\\b";
        let (acted1, q1) = c.typed("{\\", 2, '\\', EditorField::Text, wired, &['\\']);
        assert!(acted1);
        assert!(core.typed("{\\", 2, '\\', TagListOptions::NONE));
        let (acted2, q2) = c.typed(text, 3, 'b', EditorField::Text, wired, &['\\']);
        assert!(acted2);
        assert!(core.typed(text, 3, 'b', TagListOptions::NONE));
        let mut asked = 0usize;
        if let Some(q) = q1 {
            asked += 1;
            c.deliver_completions(q.request_id, vec![]);
        }
        if let Some(q) = q2 {
            asked += 1;
            c.deliver_completions(q.request_id, vec![]);
        }
        assert_eq!(c.row_labels(), core_rows(&core));
        assert_eq!(c.tag_rows(), core.list().unwrap().count());
        assert!(c.move_selection(-1));
        assert!(core.move_selection(-1));
        assert_eq!(c.selection(), core.list().unwrap().selection());
        assert_eq!(c.scroll_position(), core.list().unwrap().scroll_position());
        let put = c.put(text, 3).unwrap();
        let core_put = core.put(text, 3).unwrap();
        assert_eq!(put.text, core_put.text);
        assert_eq!(put.caret, core_put.caret);
        assert!(!c.open());
        assert_eq!(asked, usize::from(wired));
    }
}

#[test]
fn provider_rows_follow_the_tag_rows_and_replace_their_range() {
    let mut c = TagListController::new();
    let (acted, query) = c.typed("{\\", 2, '\\', EditorField::Translation, true, &['\\']);
    assert!(acted);
    let q = query.unwrap();
    assert_eq!(q.field, EditorField::Translation);
    assert_eq!(q.trigger, Some('\\'));
    let tags = c.tag_rows();
    assert!(tags > 0);
    assert!(c.deliver_completions(
        q.request_id,
        vec![
            provider_row(
                "\\fad",
                "\\fad(${1:200},${2:200})",
                "Fade",
                "Tags",
                1,
                2,
                true,
            ),
            provider_row("\\fn", "", "", "Tags", 1, 2, false),
        ],
    ));
    assert_eq!(c.row_labels().len(), tags + 2);
    assert_eq!(c.row_labels()[tags], "\\fad");
    assert_eq!(c.provider_details(), vec!["Fade · Tags", "Tags"]);
    assert_eq!(c.selection(), 0);
    assert!(c.move_selection(-1));
    assert_eq!(c.selection(), (tags + 1) as isize);
    assert!(c.move_selection(-1));
    assert_eq!(c.selection(), tags as isize);
    assert!(
        c.scroll_position() <= tags as isize
            && (tags as isize) < c.scroll_position() + TAG_LIST_MAX_VISIBLE as isize
    );
    let selected = c.selected_provider_row().unwrap();
    assert_eq!(selected.label, "\\fad");
    assert_eq!(c.provider_details()[0], "Fade · Tags");
    let put = c.put("{\\}", 2).unwrap();
    assert_eq!(put.text, "{\\fad(200,200)}");
    assert_eq!(put.caret, 6);
    assert!(!c.open());
}

#[test]
fn typing_while_provider_rows_show_asks_again_and_a_late_answer_is_dropped() {
    let mut c = TagListController::new();
    let (_, q0) = c.typed(":", 1, ':', EditorField::Text, true, &[':']);
    c.deliver_completions(
        q0.unwrap().request_id,
        vec![provider_row("smile", "", "", "", 0, 1, false)],
    );
    let (_, q1) = c.typed(":s", 2, 's', EditorField::Text, true, &[':']);
    let q1 = q1.unwrap();
    assert_eq!(q1.trigger, None);
    c.close();
    assert!(!c.deliver_completions(
        q1.request_id,
        vec![provider_row("late", "", "", "", 0, 2, false)],
    ));
    assert!(!c.open());
    assert!(c.row_labels().is_empty());
}

#[test]
fn accepting_a_provider_row_replaces_what_was_typed_since_its_query() {
    let row = || provider_row("smile", "smile", "", "", 1, 2, false);
    let expected = Some(TagListPut {
        text: "{smile}".into(),
        caret: 6,
        snippet: None,
        snippet_at: None,
    });
    for answered_before_typing in [true, false] {
        let mut c = TagListController::new();
        let (_, query) = c.typed("{:}", 2, ':', EditorField::Text, true, &[':']);
        let request_id = query.unwrap().request_id;
        if answered_before_typing {
            assert!(c.deliver_completions(request_id, vec![row()]));
        }
        c.typed("{:s}", 3, 's', EditorField::Text, true, &[]);
        if !answered_before_typing {
            assert!(c.deliver_completions(request_id, vec![row()]));
        }
        assert!(c.pointer_at(c.tag_rows() as isize));
        assert_eq!(c.put("{:s}", 3), expected);
    }
}

#[test]
fn trigger_opens_the_tag_list_on_a_tag_word_and_asks_every_provider() {
    let mut c = TagListController::new();
    let (opened, q0) = c.trigger("{\\fa", 4, EditorField::Text, true);
    assert!(opened);
    assert!(c.popup_shown());
    for row in c.row_labels() {
        assert!(row.starts_with("fa"), "unexpected row {row}");
    }
    let q0 = q0.unwrap();
    assert_eq!(q0.trigger, None);
    c.close();
    let (opened2, q1) = c.trigger("word", 4, EditorField::Text, true);
    assert!(opened2);
    assert_eq!(c.tag_rows(), 0);
    assert!(q1.is_some());
}

#[test]
fn snippets_without_a_first_stop_put_the_caret_at_the_end_or_their_zero_stop() {
    let mut c = TagListController::new();
    let (_, q0) = c.typed("(", 1, '(', EditorField::Text, true, &['(']);
    c.deliver_completions(
        q0.unwrap().request_id,
        vec![provider_row("a", "x$0y\\$1", "", "", 0, 1, true)],
    );
    let put = c.put("(", 1).unwrap();
    assert_eq!(put.text, "xy$1");
    assert_eq!(put.caret, 1);

    let (_, q1) = c.typed("(", 1, '(', EditorField::Text, true, &['(']);
    c.deliver_completions(
        q1.unwrap().request_id,
        vec![provider_row("b", "plain", "", "", 0, 1, true)],
    );
    let put = c.put("(", 1).unwrap();
    assert_eq!(put.caret, 5);
}

#[test]
fn a_snippet_alone_keeps_the_popup_open_while_its_prefix_starts_with_the_typed_tag() {
    let mut c = TagListController::new();
    c.set_plugin_snippets(vec![PluginSnippet {
        plugin_id: "com.example.kit".into(),
        plugin_name: "Kit".into(),
        title: "Glow".into(),
        prefix: "\\bglow".into(),
        insert: "\\blur${1:3}\\bord2".into(),
        description: String::new(),
    }]);
    assert!(c.typed("{\\", 2, '\\', EditorField::Text, false, &[]).0);
    assert!(c.typed("{\\b", 3, 'b', EditorField::Text, false, &[]).0);
    assert!(c.tag_rows() > 0);
    assert!(c.typed("{\\bg", 4, 'g', EditorField::Text, false, &[]).0);
    assert_eq!(c.tag_rows(), 0);
    assert!(c.open());
    assert!(c.popup_shown());
    assert_eq!(c.row_labels(), vec!["Glow"]);
    assert_eq!(c.selection(), 0);
    let put = c.put("{\\bg}", 4).unwrap();
    assert_eq!(put.text, "{\\blur3\\bord2}");
    assert_eq!(put.caret, 6);

    c.typed("{\\", 2, '\\', EditorField::Text, false, &[]);
    c.typed("{\\b", 3, 'b', EditorField::Text, false, &[]);
    c.typed("{\\bg", 4, 'g', EditorField::Text, false, &[]);
    assert!(c.typed("{\\bgL", 5, 'L', EditorField::Text, false, &[]).0);
    assert!(!c.open());
    assert!(c.row_labels().is_empty());

    for text in ["\\bg", "{}\\bg", "{\\b1 \\bg("] {
        let len = text.encode_utf16().count();
        let last = text.chars().last().unwrap();
        c.typed(text, len, last, EditorField::Text, false, &[]);
        assert!(!c.row_labels().iter().any(|r| r == "Glow"));
        c.close();
    }
}

#[test]
fn every_snippet_source_starts_a_walk_through_its_stops() {
    let insert = "\\blur${1:3}\\bord${2:2}";
    let walk_check = |put: &TagListPut| {
        let mut w = SnippetWalk::new();
        let first = w
            .begin(
                &put.text,
                put.snippet_at.unwrap(),
                put.snippet.as_deref().unwrap(),
            )
            .unwrap();
        assert_eq!(put.caret, first.from);
        assert!(w.active());
        let units: Vec<u16> = put.text.encode_utf16().collect();
        let shown = |from: usize, to: usize| String::from_utf16_lossy(&units[from..to]);
        assert_eq!(shown(first.from, first.to), "3");
        let second = w.next_stop().unwrap();
        assert_eq!(shown(second.from, second.to), "2");
        let back = w.previous_stop().unwrap();
        assert_eq!(shown(back.from, back.to), "3");
        w.next_stop();
        let last = w.next_stop().unwrap();
        assert_eq!(last.from, put.text.find('}').unwrap());
        assert!(!w.active());
    };

    let mut pack = TagListController::new();
    pack.set_plugin_snippets(vec![PluginSnippet {
        plugin_id: "com.example.kit".into(),
        plugin_name: "Kit".into(),
        title: "Glow".into(),
        prefix: "\\bglow".into(),
        insert: insert.into(),
        description: String::new(),
    }]);
    pack.typed("{\\", 2, '\\', EditorField::Text, false, &[]);
    pack.typed("{\\b", 3, 'b', EditorField::Text, false, &[]);
    assert!(pack.typed("{\\bg", 4, 'g', EditorField::Text, false, &[]).0);
    assert_eq!(pack.row_labels(), vec!["Glow"]);
    let packed = pack.put("{\\bg}", 4).unwrap();
    assert_eq!(packed.text, "{\\blur3\\bord2}");
    assert_eq!(packed.snippet_at, Some(1));
    walk_check(&packed);

    for source in ["Kit", "ass-language-server"] {
        let mut c = TagListController::new();
        let (_, q) = c.typed("{:}", 2, ':', EditorField::Text, true, &[':']);
        c.deliver_completions(
            q.unwrap().request_id,
            vec![provider_row("glow", insert, "", source, 1, 2, true)],
        );
        assert!(c.pointer_at(0));
        let served = c.put("{:}", 2).unwrap();
        assert_eq!(served.text, "{\\blur3\\bord2}");
        walk_check(&served);
    }

    let mut plain = TagListController::new();
    let (_, q) = plain.typed(":", 1, ':', EditorField::Text, true, &[':']);
    plain.deliver_completions(
        q.unwrap().request_id,
        vec![provider_row("glow", insert, "", "Kit", 0, 1, false)],
    );
    assert!(plain.pointer_at(0));
    let text = plain.put(":", 1).unwrap();
    assert_eq!(text.text, insert);
    assert!(text.snippet.is_none());
}

#[test]
fn a_walk_ends_when_its_snippet_is_gone_or_a_press_lands_outside_it() {
    let mut w = SnippetWalk::new();
    let text = "ab \\pos(0,0) cd";
    assert!(w.begin(text, 3, "\\pos(${1:1},${2:0})").is_none());
    assert!(!w.active());
    let first = w.begin(text, 3, "\\pos(${1:0},${2:0})").unwrap();
    assert_eq!(first.from, 8);
    assert_eq!(w.active_changes(), 1);
    w.pressed_at(5);
    assert!(w.active());
    w.pressed_at(14);
    assert!(!w.active());

    w.begin(text, 3, "\\pos(${1:0},${2:0})");
    assert!(w.edited("ab \\pos(15,0) cd", 10).is_none());
    assert!(w.active());
    assert_eq!(w.next_stop().unwrap().from, 11);
    assert!(w.edited("ab  cd", 3).is_none());
    assert!(!w.active());

    w.begin("&H00& &H00&", 0, "&H${1:00}& &H$1&");
    let mirrored = w.edited("&HFF& &H00&", 4).unwrap();
    assert_eq!(mirrored.text, "&HFF& &HFF&");
    assert_eq!(mirrored.caret, 4);
    w.end();
    assert!(!w.active());
}
