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

#[test]
fn runs_score_above_scattered_letters() {
    assert!(
        fuzzy_match("save", "Save subtitles").unwrap().score
            > fuzzy_match("save", "Select all video events")
                .unwrap()
                .score
    );
}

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

#[test]
fn the_whole_name_ranks_above_longer_ones_and_recent_ones() {
    let mut model = QuickPickModel::new();
    let mut last = QuickPickItem::new("last", "Shift times with the last values");
    last.rank = Some(0);
    model.set_items(vec![last, QuickPickItem::new("window", "Shift times…")]);
    let repeat = "Shift times with the last values";
    model.set_filter("shift times");
    assert_eq!(row_labels(&model), ["Shift times…", repeat]);
    model.set_filter("shift");
    assert_eq!(row_labels(&model), [repeat, "Shift times…"]);
}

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
    assert_eq!(
        model.rows()[2],
        QuickPickRow::Item {
            item_index: 0,
            label_match: Vec::new(),
            description_match: vec![0, 1, 2, 3],
        }
    );
}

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

#[test]
fn the_current_row_can_be_disabled() {
    let mut model = QuickPickModel::new();
    let mut split = QuickPickItem::new("a", "Split");
    split.disabled = "Needs a selection".into();
    model.set_items(vec![split, QuickPickItem::new("b", "Save")]);
    assert_eq!(model.current_id(), Some("a"));
    assert_eq!(model.item_at(0).unwrap().disabled, "Needs a selection");
}
