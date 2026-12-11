use hikari_editor_core::{
    TAG_ENTRIES, TagCompletion, TagList, TagListOptions, TagType, shown_by_options,
};

struct Field {
    text: String,
    caret: usize,
    completion: TagCompletion,
    options: TagListOptions,
}

impl Field {
    fn new(text: &str, caret: usize, options: u8) -> Self {
        Self {
            text: text.to_owned(),
            caret,
            completion: TagCompletion::new(),
            options: TagListOptions::from_bits(options),
        }
    }

    fn type_str(&mut self, typed: &str) {
        for ch in typed.chars() {
            let mut units: Vec<u16> = self.text.encode_utf16().collect();
            let mut buf = [0u16; 2];
            let encoded = ch.encode_utf16(&mut buf);
            units.splice(self.caret..self.caret, encoded.iter().copied());
            self.text = String::from_utf16_lossy(&units);
            self.caret += encoded.len();
            self.completion
                .typed(&self.text, self.caret, ch, self.options);
        }
    }

    fn enter(&mut self) -> bool {
        let Some(put) = self.completion.put(&self.text, self.caret) else {
            return false;
        };
        self.text = put.text;
        self.caret = put.caret;
        true
    }
}

fn shown_tags(list: &TagList) -> Vec<&'static str> {
    list.shown_entries()
        .into_iter()
        .map(|i| TAG_ENTRIES[i].tag)
        .collect()
}

// parity: TagList.SeventySevenEntriesInLegacyOrder
#[test]
fn seventy_seven_entries_in_legacy_order() {
    assert_eq!(TAG_ENTRIES.len(), 77);
    assert_eq!(TAG_ENTRIES.first().unwrap().tag, "1a");
    assert_eq!(TAG_ENTRIES[20].tag, "a");
    assert_eq!(TAG_ENTRIES[48].tag, "k");
    assert_eq!(TAG_ENTRIES[49].tag, "K");
    assert_eq!(TAG_ENTRIES.last().unwrap().tag, "z");
    let normal = TAG_ENTRIES
        .iter()
        .filter(|e| e.tag_type == TagType::Normal)
        .count();
    let visual = TAG_ENTRIES
        .iter()
        .filter(|e| e.tag_type == TagType::UsedInVisual)
        .count();
    let vsfilter = TAG_ENTRIES
        .iter()
        .filter(|e| e.tag_type == TagType::VsFilterMod)
        .count();
    let brackets = TAG_ENTRIES.iter().filter(|e| e.need_brackets).count();
    assert_eq!(normal, 20);
    assert_eq!(visual, 30);
    assert_eq!(vsfilter, 27);
    assert_eq!(brackets, 26);
}

// parity: TagList.OptionsDecideWhichEntriesShow
#[test]
fn options_decide_which_entries_show() {
    let expected = [20, 50, 47, 77, 20, 50, 47, 77];
    for options in 0u8..8 {
        let opts = TagListOptions::from_bits(options);
        let list = TagList::new(opts);
        assert_eq!(list.count(), expected[options as usize]);
        assert_eq!(
            list.show_description(),
            opts.contains(TagListOptions::SHOW_DESCRIPTION)
        );
    }
    let none = TagList::new(TagListOptions::NONE);
    assert_eq!(*shown_tags(&none).first().unwrap(), "alpha");
    assert_eq!(*shown_tags(&none).last().unwrap(), "yshad");
}

// parity: TagList.EveryEntryUnderEveryOptionCompletes
#[test]
fn every_entry_under_every_option_completes() {
    for options in 0u8..8 {
        let opts = TagListOptions::from_bits(options);
        let mut row = 0isize;
        for (e, &entry) in TAG_ENTRIES.iter().enumerate() {
            let shown = shown_by_options(entry, opts);
            assert_eq!(
                shown,
                entry.tag_type == TagType::Normal || ((entry.tag_type as u8) & options) != 0
            );
            if !shown {
                continue;
            }
            let mut field = Field::new("ab", 1, options);
            field.type_str("{\\");
            assert!(field.completion.open());
            assert!(field.completion.list().unwrap().popup_shown());
            for _ in 0..row {
                field.completion.move_selection(1);
            }
            let list = field.completion.list().unwrap();
            assert_eq!(list.entry_at(list.selection()), Some(e));
            assert!(field.enter());
            let written = if entry.need_brackets {
                format!("{}()", entry.tag)
            } else {
                entry.tag.to_owned()
            };
            assert_eq!(field.text, format!("a{{\\{written}b"));
            assert_eq!(
                field.caret,
                3 + entry.tag.len() + usize::from(entry.need_brackets)
            );
            assert!(!field.completion.open());
            row += 1;
        }
    }
}

// parity: TagList.OpensForABackslashInsideABlockOnly
#[test]
fn opens_for_a_backslash_inside_a_block_only() {
    let mut in_block = Field::new("", 0, 3);
    in_block.type_str("{\\");
    assert!(in_block.completion.open());
    let list = in_block.completion.list().unwrap();
    assert_eq!(list.count(), 77);
    assert_eq!(list.selection(), 0);
    assert!(list.keyword().is_empty());

    let mut plain = Field::new("", 0, 3);
    plain.type_str("a\\");
    assert!(!plain.completion.open());

    let mut closed = Field::new("{}", 2, 3);
    closed.type_str("\\");
    assert!(!closed.completion.open());
}

// parity: TagList.TypedLettersNarrowCaseSensitively
#[test]
fn typed_letters_narrow_case_sensitively() {
    let mut field = Field::new("", 0, 3);
    field.type_str("{\\k");
    assert_eq!(
        shown_tags(field.completion.list().unwrap()),
        vec!["k", "ko", "kt"]
    );

    let mut upper = Field::new("", 0, 3);
    upper.type_str("{\\K");
    assert_eq!(shown_tags(upper.completion.list().unwrap()), vec!["K"]);

    field.type_str("o");
    assert_eq!(field.completion.list().unwrap().keyword(), "ko");
    assert_eq!(shown_tags(field.completion.list().unwrap()), vec!["ko"]);

    field.type_str("1");
    assert!(!field.completion.open());
}

// parity: TagList.OpensOnTheSecondCharacterOrBeforeABlockEnd
#[test]
fn opens_on_the_second_character_or_before_a_block_end() {
    let mut second = Field::new("{\\", 2, 0);
    second.type_str("f");
    assert!(second.completion.open());
    assert_eq!(second.completion.list().unwrap().keyword(), "f");
    assert_eq!(
        shown_tags(second.completion.list().unwrap()),
        vec!["fad", "fade", "fax", "fay", "fe", "fsp"]
    );

    let mut third = Field::new("{\\f", 3, 0);
    third.type_str("s");
    assert!(!third.completion.open());

    let mut before_end = Field::new("{\\f}", 3, 3);
    before_end.type_str("s");
    assert!(before_end.completion.open());
    assert_eq!(before_end.completion.list().unwrap().keyword(), "fs");
    assert_eq!(
        shown_tags(before_end.completion.list().unwrap()),
        vec!["fs", "fsc", "fscx", "fscy", "fsp", "fsvp"]
    );

    let mut before_tag = Field::new("{\\b\\i1}", 3, 3);
    before_tag.type_str("o");
    assert!(before_tag.completion.open());
    assert_eq!(before_tag.completion.list().unwrap().keyword(), "bo");
    assert_eq!(
        shown_tags(before_tag.completion.list().unwrap()),
        vec!["bord"]
    );

    let mut no_tag = Field::new("{a}", 2, 3);
    no_tag.type_str("b");
    assert!(no_tag.completion.open());
    assert_eq!(no_tag.completion.list().unwrap().keyword(), "ab");
    assert!(!no_tag.completion.list().unwrap().popup_shown());
}

// parity: TagList.AListWithoutAPopupSwallowsEnterAndClosesOnTheNextCharacter
#[test]
fn a_list_without_a_popup_swallows_enter_and_closes_on_the_next_character() {
    let mut field = Field::new("}", 0, 3);
    field.type_str("{");
    assert!(field.completion.open());
    assert!(!field.completion.list().unwrap().popup_shown());
    assert_eq!(field.completion.list().unwrap().selection(), -1);
    assert!(field.completion.move_selection(1));
    assert!(!field.enter());
    assert!(field.completion.open());
    field.type_str("a");
    assert!(!field.completion.open());
}

// parity: TagList.ChoosingReplacesThePartialTagUpToTheCaret
#[test]
fn choosing_replaces_the_partial_tag_up_to_the_caret() {
    let mut field = Field::new("{\\f}", 3, 3);
    field.type_str("s");
    for _ in 0..4 {
        field.completion.move_selection(1);
    }
    assert!(field.enter());
    assert_eq!(field.text, "{\\fsp}");
    assert_eq!(field.caret, 5);

    let mut brackets = Field::new("", 0, 3);
    brackets.type_str("{\\po");
    assert!(brackets.completion.open());
    assert_eq!(shown_tags(brackets.completion.list().unwrap()), vec!["pos"]);
    assert!(brackets.enter());
    assert_eq!(brackets.text, "{\\pos()");
    assert_eq!(brackets.caret, 6);
}

// parity: TagList.SelectionWrapsAndKeepsTenRowsInView
#[test]
fn selection_wraps_and_keeps_ten_rows_in_view() {
    let mut field = Field::new("", 0, 3);
    field.type_str("{\\");
    field.completion.move_selection(-1);
    assert_eq!(field.completion.list().unwrap().selection(), 76);
    assert_eq!(field.completion.list().unwrap().scroll_position(), 67);
    field.completion.move_selection(1);
    assert_eq!(field.completion.list().unwrap().selection(), 0);
    assert_eq!(field.completion.list().unwrap().scroll_position(), 0);
    for _ in 0..10 {
        field.completion.move_selection(1);
    }
    assert_eq!(field.completion.list().unwrap().selection(), 10);
    assert_eq!(field.completion.list().unwrap().scroll_position(), 1);
    field.type_str("f");
    assert_eq!(field.completion.list().unwrap().selection(), 0);
    assert_eq!(field.completion.list().unwrap().scroll_position(), 0);
}

// parity: TagList.OptionsChangedFromTheMenuDropTheKeywordNarrowing
#[test]
fn options_changed_from_the_menu_drop_the_keyword_narrowing() {
    let mut field = Field::new("", 0, 0);
    field.type_str("{\\f");
    assert_eq!(field.completion.list().unwrap().count(), 6);
    field
        .completion
        .list_mut()
        .unwrap()
        .filter_by_options(TagListOptions::SHOW_ALL_TAGS);
    assert_eq!(field.completion.list().unwrap().count(), 50);
    assert_eq!(field.completion.list().unwrap().keyword(), "f");
    assert_eq!(field.completion.list().unwrap().selection(), 0);
    field.type_str("s");
    assert_eq!(
        shown_tags(field.completion.list().unwrap()),
        vec!["fs", "fscx", "fscy", "fsp"]
    );

    let mut empty = TagList::new(TagListOptions::NONE);
    empty.filter_by_keyword("w", true);
    empty.filter_by_options(TagListOptions::NONE);
    assert!(empty.popup_shown());
}

// parity: TagList.PointerSelectsShownRowsAfterTheFirstEvent
#[test]
fn pointer_selects_shown_rows_after_the_first_event() {
    let mut list = TagList::new(TagListOptions::from_bits(3));
    list.popup(0);
    assert!(!list.pointer_at(4));
    assert_eq!(list.selection(), 0);
    assert!(list.pointer_at(4));
    assert_eq!(list.selection(), 4);
    assert!(!list.pointer_at(10));
    assert_eq!(list.selection(), 4);
    list.scroll_by(3);
    assert_eq!(list.scroll_position(), 3);
    assert!(list.pointer_at(0));
    assert_eq!(list.selection(), 3);
    list.scroll_by(-6);
    assert_eq!(list.scroll_position(), 0);
    list.scroll_by(300);
    assert_eq!(list.scroll_position(), 67);

    let mut few = TagList::new(TagListOptions::NONE);
    few.filter_by_keyword("f", true);
    few.popup(0);
    few.scroll_by(3);
    assert_eq!(few.scroll_position(), 0);
}
