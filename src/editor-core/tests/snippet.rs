use hikari_editor_core::snippet::{Place, Stop, Walk, WalkAfter, expand};

fn between(text: &str, place: Place) -> String {
    let units: Vec<u16> = text.encode_utf16().collect();
    String::from_utf16_lossy(&units[place.from..place.to])
}

struct Field {
    text: String,
    caret: usize,
    walk: Option<Walk>,
}

impl Field {
    fn new(before: &str, insert: &str, after: &str) -> Self {
        let expansion = expand(insert);
        let text = format!("{before}{}{after}", expansion.text);
        let at = before.encode_utf16().count();
        let walk = Walk::begin(&text, at, &expansion);
        let caret = walk.as_ref().map_or(0, |w| w.current().to);
        Self { text, caret, walk }
    }

    fn selected(&self) -> String {
        between(&self.text, self.walk.as_ref().unwrap().current())
    }

    fn replace(&mut self, from: usize, to: usize, with: &str) -> WalkAfter {
        let mut units: Vec<u16> = self.text.encode_utf16().collect();
        let with_u16: Vec<u16> = with.encode_utf16().collect();
        units.splice(from..to, with_u16.iter().copied());
        self.text = String::from_utf16_lossy(&units);
        self.caret = from + with_u16.len();
        let after = self.walk.as_mut().unwrap().edited(&self.text, self.caret);
        if after == WalkAfter::Mirrored {
            let walk = self.walk.as_ref().unwrap();
            self.text = walk.text();
            self.caret = walk.caret();
        }
        if after == WalkAfter::Ended {
            self.walk = None;
        }
        after
    }

    fn type_over_selection(&mut self, with: &str) -> WalkAfter {
        let place = self.walk.as_ref().unwrap().current();
        self.replace(place.from, place.to, with)
    }
}

// parity: Snippet.DefaultsFillTheirStopsAndTheWalkEndsAtZero
#[test]
fn defaults_fill_their_stops_and_the_walk_ends_at_zero() {
    let e = expand("\\fad(${1:200},${2:300})$0");
    assert_eq!(e.text, "\\fad(200,300)");
    assert_eq!(e.stops.len(), 3);
    assert_eq!(
        e.stops[0],
        Stop {
            number: 1,
            places: vec![Place::new(5, 8)],
        }
    );
    assert_eq!(
        e.stops[1],
        Stop {
            number: 2,
            places: vec![Place::new(9, 12)],
        }
    );
    assert_eq!(
        e.stops[2],
        Stop {
            number: 0,
            places: vec![Place::new(13, 13)],
        }
    );
}

// parity: Snippet.WithoutAZeroStopTheWalkEndsAtTheEnd
#[test]
fn without_a_zero_stop_the_walk_ends_at_the_end() {
    let e = expand("\\move($2,$1)");
    assert_eq!(e.text, "\\move(,)");
    assert_eq!(e.stops.len(), 3);
    assert_eq!(
        e.stops[0],
        Stop {
            number: 1,
            places: vec![Place::new(7, 7)],
        }
    );
    assert_eq!(
        e.stops[1],
        Stop {
            number: 2,
            places: vec![Place::new(6, 6)],
        }
    );
    assert_eq!(
        e.stops[2],
        Stop {
            number: 0,
            places: vec![Place::new(8, 8)],
        }
    );
}

// parity: Snippet.EscapesAndDollarsThatStartNoStopStayText
#[test]
fn escapes_and_dollars_that_start_no_stop_stay_text() {
    let e = expand("\\$1 a$ b${x} ${1:a\\}b} ${2:open");
    assert_eq!(e.text, "$1 a$ b${x} a}b ${2:open");
    assert_eq!(e.stops.len(), 2);
    assert_eq!(
        e.stops[0],
        Stop {
            number: 1,
            places: vec![Place::new(12, 15)],
        }
    );
    assert_eq!(
        expand("plain").stops,
        vec![Stop {
            number: 0,
            places: vec![Place::new(5, 5)],
        }]
    );
}

// parity: Snippet.NestedStopsSitInsideTheirParentsDefault
#[test]
fn nested_stops_sit_inside_their_parents_default() {
    let e = expand("\\t(${1:${2:0},${3:500},}${4:\\blur2})");
    assert_eq!(e.text, "\\t(0,500,\\blur2)");
    assert_eq!(e.stops.len(), 5);
    assert_eq!(
        e.stops[0],
        Stop {
            number: 1,
            places: vec![Place::new(3, 9)],
        }
    );
    assert_eq!(
        e.stops[1],
        Stop {
            number: 2,
            places: vec![Place::new(3, 4)],
        }
    );
    assert_eq!(
        e.stops[2],
        Stop {
            number: 3,
            places: vec![Place::new(5, 8)],
        }
    );
    assert_eq!(
        e.stops[3],
        Stop {
            number: 4,
            places: vec![Place::new(9, 15)],
        }
    );
}

// parity: Snippet.MirrorsShowTheFirstDefaultWhereverItIs
#[test]
fn mirrors_show_the_first_default_wherever_it_is() {
    let e = expand("\\1c&H$1& \\3c&H${1:FFFFFF}&");
    assert_eq!(e.text, "\\1c&HFFFFFF& \\3c&HFFFFFF&");
    assert_eq!(e.stops.len(), 2);
    assert_eq!(
        e.stops[0],
        Stop {
            number: 1,
            places: vec![Place::new(18, 24), Place::new(5, 11)],
        }
    );
}

// parity: Snippet.OnlyAZeroStopHasNothingToWalk
#[test]
fn only_a_zero_stop_has_nothing_to_walk() {
    assert!(Walk::begin("x", 0, &expand("x$0")).is_none());
    assert!(Walk::begin("plain", 0, &expand("plain")).is_none());
}

// parity: Snippet.TabAndShiftTabWalkTheStopsInOrder
#[test]
fn tab_and_shift_tab_walk_the_stops_in_order() {
    let mut f = Field::new("{", "\\fad(${1:200},${2:300})", "}");
    assert!(f.walk.is_some());
    assert_eq!(f.selected(), "200");
    assert!(!f.walk.as_ref().unwrap().at_last());
    let next = f.walk.as_mut().unwrap().next_stop();
    assert_eq!(between(&f.text, next), "300");
    let prev = f.walk.as_mut().unwrap().previous_stop();
    assert_eq!(between(&f.text, prev), "200");
    let prev2 = f.walk.as_mut().unwrap().previous_stop();
    assert_eq!(between(&f.text, prev2), "200");
    f.walk.as_mut().unwrap().next_stop();
    assert_eq!(f.walk.as_mut().unwrap().next_stop(), Place::new(14, 14));
    assert!(f.walk.as_ref().unwrap().at_last());
    assert_eq!(f.walk.as_mut().unwrap().next_stop(), Place::new(14, 14));
}

// parity: Snippet.TypingInAStopKeepsTheLaterStopsInPlace
#[test]
fn typing_in_a_stop_keeps_the_later_stops_in_place() {
    let mut f = Field::new("{", "\\fad(${1:200},${2:300})$0", "}");
    assert_eq!(f.type_over_selection("1"), WalkAfter::Followed);
    let caret = f.caret;
    assert_eq!(f.replace(caret, caret, "50"), WalkAfter::Followed);
    assert_eq!(f.text, "{\\fad(150,300)}");
    assert_eq!(f.selected(), "150");
    let next = f.walk.as_mut().unwrap().next_stop();
    assert_eq!(between(&f.text, next), "300");
    let cur = f.walk.as_ref().unwrap().current();
    assert_eq!(f.replace(cur.from, cur.to, ""), WalkAfter::Followed);
    let caret = f.caret;
    assert_eq!(f.replace(caret, caret, "1000"), WalkAfter::Followed);
    assert_eq!(f.text, "{\\fad(150,1000)}");
    assert_eq!(f.walk.as_mut().unwrap().next_stop(), Place::new(15, 15));
}

// parity: Snippet.TypingOverTheWholeSnippetsOnlyStopKeepsTheWalk
#[test]
fn typing_over_the_whole_snippets_only_stop_keeps_the_walk() {
    let mut f = Field::new("", "${1:abc}", "");
    assert_eq!(f.type_over_selection("x"), WalkAfter::Followed);
    assert_eq!(f.selected(), "x");
    assert_eq!(f.walk.as_mut().unwrap().next_stop(), Place::new(1, 1));
}

// parity: Snippet.EditsBeforeTheSnippetMoveItAndRemovingItEndsTheWalk
#[test]
fn edits_before_the_snippet_move_it_and_removing_it_ends_the_walk() {
    let mut f = Field::new("ab ", "\\pos(${1:0},${2:0})", "");
    assert_eq!(f.replace(0, 0, "zz"), WalkAfter::Followed);
    assert_eq!(f.selected(), "0");
    assert_eq!(f.walk.as_ref().unwrap().current(), Place::new(10, 11));
    let len = f.text.encode_utf16().count();
    assert_eq!(f.replace(2, len, ""), WalkAfter::Ended);
    assert!(f.walk.is_none());
}

// parity: Snippet.DeletingAStopsTextKeepsItsPlace
#[test]
fn deleting_a_stops_text_keeps_its_place() {
    let mut f = Field::new("", "${1:ab}${2:cd}", "");
    assert_eq!(f.type_over_selection(""), WalkAfter::Followed);
    assert_eq!(f.walk.as_ref().unwrap().current(), Place::new(0, 0));
    let next = f.walk.as_mut().unwrap().next_stop();
    assert_eq!(between(&f.text, next), "cd");
}

// parity: Snippet.ReplacingAParentDropsTheStopsInIt
#[test]
fn replacing_a_parent_drops_the_stops_in_it() {
    let mut f = Field::new("", "\\t(${1:${2:0},${3:500},}\\blur${4:2})", "");
    assert_eq!(f.selected(), "0,500,");
    assert_eq!(f.type_over_selection(""), WalkAfter::Followed);
    assert_eq!(f.text, "\\t(\\blur2)");
    let next = f.walk.as_mut().unwrap().next_stop();
    assert_eq!(between(&f.text, next), "2");
    assert_eq!(f.walk.as_mut().unwrap().next_stop(), Place::new(10, 10));
}

// parity: Snippet.TypingInANestedStopGrowsItsParent
#[test]
fn typing_in_a_nested_stop_grows_its_parent() {
    let mut f = Field::new("", "${1:a${2:b}c}$0", "");
    let next = f.walk.as_mut().unwrap().next_stop();
    assert_eq!(between(&f.text, next), "b");
    assert_eq!(f.type_over_selection("xyz"), WalkAfter::Followed);
    assert_eq!(f.walk.as_ref().unwrap().text(), "axyzc");
    let prev = f.walk.as_mut().unwrap().previous_stop();
    assert_eq!(between(&f.text, prev), "axyzc");
}

// parity: Snippet.MirrorsFollowWhatIsTypedInAnyOfTheirPlaces
#[test]
fn mirrors_follow_what_is_typed_in_any_of_their_places() {
    let mut f = Field::new("{", "\\1c&H${1:FFFFFF}&\\3c&H$1&", "}");
    assert_eq!(f.type_over_selection("0"), WalkAfter::Mirrored);
    assert_eq!(f.text, "{\\1c&H0&\\3c&H0&}");
    assert_eq!(f.caret, 7);
    assert_eq!(f.replace(7, 7, "0FF"), WalkAfter::Mirrored);
    assert_eq!(f.text, "{\\1c&H00FF&\\3c&H00FF&}");
    assert_eq!(f.caret, 10);
    assert_eq!(f.replace(16, 17, ""), WalkAfter::Mirrored);
    assert_eq!(f.text, "{\\1c&H0FF&\\3c&H0FF&}");
    assert_eq!(f.walk.as_mut().unwrap().next_stop(), Place::new(19, 19));
}

// parity: Snippet.APressOutsideTheSnippetIsNotCovered
#[test]
fn a_press_outside_the_snippet_is_not_covered() {
    let f = Field::new("ab", "x${1:y}z", "cd");
    let walk = f.walk.as_ref().unwrap();
    assert!(walk.covers(2));
    assert!(walk.covers(5));
    assert!(!walk.covers(1));
    assert!(!walk.covers(6));
}
