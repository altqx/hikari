use hikari_workspace::quick_pick::{
    QuickPickItem, QuickPickMatchField, QuickPickModel, QuickPickRow, fuzzy_match,
};

fn row_labels(model: &QuickPickModel) -> Vec<String> {
    model
        .rows()
        .iter()
        .map(|row| match row {
            QuickPickRow::Heading { label, .. } => format!("# {label}"),
            QuickPickRow::Item { item_index, .. } => model.items()[*item_index].label.clone(),
        })
        .collect()
}

// parity: QuickPickModelTests::lettersMatchInOrderButNotNextToEachOther
#[test]
fn letters_match_in_order_but_not_next_to_each_other() {
    assert!(fuzzy_match("spfr", "sprite-fright.ass").is_some());
    assert!(fuzzy_match("JT", "Jump to").is_some());
    assert!(fuzzy_match("tj", "Jump to").is_none());
    assert!(fuzzy_match("jumpx", "Jump to").is_none());
    assert_eq!(fuzzy_match("", "anything").unwrap().score, 0);
}

// parity: QuickPickModelTests::spacesInTheQueryAreIgnored
#[test]
fn spaces_in_the_query_are_ignored() {
    assert!(fuzzy_match("jump to", "Jumpto").is_some());
}

// parity: QuickPickModelTests::theMatchPrefersWordStarts
#[test]
fn the_match_prefers_word_starts() {
    let m = fuzzy_match("jt", "Jump to").expect("match");
    assert_eq!(m.positions, vec![0, 5]);
    let camel = fuzzy_match("fr", "spriteFright").expect("camel match");
    assert_eq!(camel.positions, vec![6, 7]);
    assert!(
        fuzzy_match("jt", "Jump to").unwrap().score > fuzzy_match("jt", "Adjust").unwrap().score
    );
}

// parity: QuickPickModelTests::runsScoreAboveScatteredLetters
#[test]
fn runs_score_above_scattered_letters() {
    assert!(
        fuzzy_match("save", "Save subtitles").unwrap().score
            > fuzzy_match("save", "Select all video events")
                .unwrap()
                .score
    );
}

// parity: QuickPickModelTests::groupsShowHeadingsUntilTheUserTypes
#[test]
fn groups_show_headings_until_the_user_types() {
    let mut model = QuickPickModel::new();
    let mut a = QuickPickItem::new("a", "Save");
    a.group = Some("Recently used".into());
    let mut b = QuickPickItem::new("b", "Open");
    b.group = Some("All commands".into());
    let c = QuickPickItem::new("c", "Save as");
    model.set_items(vec![a, b, c]);

    assert_eq!(
        row_labels(&model),
        vec![
            "# Recently used",
            "Save",
            "# All commands",
            "Open",
            "Save as",
        ]
    );
    assert_eq!(model.count(), 3);
    assert_eq!(model.current(), Some(1));
    assert_eq!(
        model.rows()[0],
        QuickPickRow::Heading {
            label: "Recently used".into(),
            first_heading: true,
        }
    );
    assert_eq!(
        model.rows()[2],
        QuickPickRow::Heading {
            label: "All commands".into(),
            first_heading: false,
        }
    );

    model.set_filter("sa");
    assert_eq!(row_labels(&model), vec!["Save", "Save as"]);
    assert_eq!(model.current_id(), Some("a"));
}

// parity: QuickPickModelTests::separatorsStartGroups
#[test]
fn separators_start_groups() {
    let mut model = QuickPickModel::new();
    model.set_items(vec![
        QuickPickItem::new("main", "Main"),
        QuickPickItem::separator("Signs"),
        QuickPickItem::new("sign", "Sign"),
    ]);
    assert_eq!(row_labels(&model), vec!["Main", "# Signs", "Sign"]);
}

// parity: QuickPickModelTests::theNameRanksAboveTheDescriptionAndRankBreaksTies
#[test]
fn the_name_ranks_above_the_description_and_rank_breaks_ties() {
    let mut model = QuickPickModel::new();
    model.set_match_on(vec![QuickPickMatchField::Description]);
    let mut zoom = QuickPickItem::new("zoom", "Zoom in");
    zoom.description = "Automation > Video".into();
    let old = QuickPickItem::new("old", "Automation manager");
    let mut new_item = QuickPickItem::new("new", "Automation manager");
    new_item.rank = Some(0);
    model.set_items(vec![zoom, old, new_item]);

    model.set_filter("auto");
    assert_eq!(model.count(), 3);
    assert_eq!(model.item_at(0).unwrap().id, "new");
    assert_eq!(model.item_at(1).unwrap().id, "old");
    assert_eq!(model.item_at(2).unwrap().id, "zoom");
    assert_eq!(model.description_markup(2), "<b>Auto</b>mation &gt; Video");
}

// parity: QuickPickModelTests::withoutMatchOnTheDescriptionIsNotSearched
#[test]
fn without_match_on_the_description_is_not_searched() {
    let mut model = QuickPickModel::new();
    let mut zoom = QuickPickItem::new("zoom", "Zoom in");
    zoom.description = "Video".into();
    model.set_items(vec![zoom]);
    model.set_filter("video");
    assert_eq!(model.count(), 0);
}

// parity: QuickPickModelTests::matchedLettersAreBoldAndTextIsNeverMarkup
#[test]
fn matched_letters_are_bold_and_text_is_never_markup() {
    let mut model = QuickPickModel::new();
    model.set_items(vec![QuickPickItem::new("x", "<i>Jump</i> to")]);
    model.set_filter("jt");
    assert_eq!(
        model.label_markup(0),
        "&lt;i&gt;<b>J</b>ump&lt;/i&gt; <b>t</b>o"
    );
}

// parity: QuickPickModelTests::keepOrderAndAlwaysShow
#[test]
fn keep_order_and_always_show() {
    let mut model = QuickPickModel::new();
    model.set_keep_order(true);
    let mut always = QuickPickItem::new("3", "New…");
    always.always_show = true;
    model.set_items(vec![
        QuickPickItem::new("1", "abc x"),
        QuickPickItem::new("2", "x"),
        always,
    ]);
    model.set_filter("x");
    assert_eq!(row_labels(&model), vec!["abc x", "x", "New…"]);
}

// parity: QuickPickModelTests::withoutFilteringItemsShowAsGiven
#[test]
fn without_filtering_items_show_as_given() {
    let mut model = QuickPickModel::new();
    model.set_filtering(false);
    model.set_items(vec![
        QuickPickItem::new("1", "One"),
        QuickPickItem::new("2", "Two"),
    ]);
    model.set_filter("zzz");
    assert_eq!(model.count(), 2);
}

// parity: QuickPickModelTests::arrowsWrapAndSkipHeadingsWhilePagesStop
#[test]
fn arrows_wrap_and_skip_headings_while_pages_stop() {
    let mut model = QuickPickModel::new();
    let items: Vec<QuickPickItem> = (0..5)
        .map(|i| {
            let mut item = QuickPickItem::new(i.to_string(), format!("Item {i}"));
            item.group = Some(if i < 2 { "A" } else { "B" }.into());
            item
        })
        .collect();
    model.set_items(items);
    assert_eq!(model.current_id(), Some("0"));
    model.move_by(-1);
    assert_eq!(model.current_id(), Some("4"));
    model.move_by(1);
    assert_eq!(model.current_id(), Some("0"));
    model.move_by(2);
    assert_eq!(model.current_id(), Some("2"));
    model.page(1, 12);
    assert_eq!(model.current_id(), Some("4"));
    model.page(-1, 12);
    assert_eq!(model.current_id(), Some("0"));
    model.last();
    assert_eq!(model.current_id(), Some("4"));
}

// parity: QuickPickModelTests::theCurrentRowCanBeDisabled
#[test]
fn the_current_row_can_be_disabled() {
    let mut model = QuickPickModel::new();
    let mut split = QuickPickItem::new("a", "Split");
    split.disabled = "Needs a selection".into();
    model.set_items(vec![split, QuickPickItem::new("b", "Save")]);
    assert_eq!(model.current_id(), Some("a"));
    assert_eq!(model.item_at(0).unwrap().disabled, "Needs a selection");
}

// parity: QuickPickModelTests::pickingSeveral
#[test]
fn picking_several() {
    let mut model = QuickPickModel::new();
    model.set_many(true);
    let mut a = QuickPickItem::new("a", "Alpha");
    a.picked = true;
    let b = QuickPickItem::new("b", "Beta");
    let mut c = QuickPickItem::new("c", "Gamma");
    c.disabled = "No".into();
    let d = QuickPickItem::new("d", "Delta");
    model.set_items(vec![a, b, c, d]);

    assert_eq!(model.picked_ids(), vec!["a"]);
    model.toggle(1);
    model.toggle(0);
    model.toggle(2);
    assert_eq!(model.picked_ids(), vec!["b"]);
    model.set_filter("ta");
    model.pick_all_shown();
    assert_eq!(model.picked_ids(), vec!["b", "d"]);
    assert_eq!(model.picked_count(), 2);
    assert!(model.picked_change_count() >= 3);
}

// parity: QuickPickModelTests::togglingNeedsMany
#[test]
fn toggling_needs_many() {
    let mut model = QuickPickModel::new();
    model.set_items(vec![QuickPickItem::new("a", "Alpha")]);
    model.toggle(0);
    assert!(model.picked_ids().is_empty());
}

// parity: QuickPickModelTests::anEmptyListHasNoCurrentRow
#[test]
fn an_empty_list_has_no_current_row() {
    let mut model = QuickPickModel::new();
    model.set_items(vec![QuickPickItem::new("a", "Alpha")]);
    model.set_filter("zz");
    assert_eq!(model.current(), None);
    assert_eq!(model.current_id(), None);
    model.move_by(1);
    assert_eq!(model.current(), None);
}

// parity: QuickPickModelTests::newItemsKeepTheCurrentIdOrStartAtTheTop
#[test]
fn new_items_keep_the_current_id_or_start_at_the_top() {
    let mut model = QuickPickModel::new();
    model.set_items(vec![
        QuickPickItem::new("a", "Alpha"),
        QuickPickItem::new("b", "Beta"),
        QuickPickItem::new("c", "Gamma"),
    ]);
    model.last();
    assert_eq!(model.current_id(), Some("c"));
    model.set_items(vec![QuickPickItem::new("x", "Other")]);
    assert_eq!(model.current_id(), Some("x"));
    model.set_items(vec![
        QuickPickItem::new("y", "Why"),
        QuickPickItem::new("x", "Other"),
    ]);
    assert_eq!(model.current_id(), Some("x"));
}
