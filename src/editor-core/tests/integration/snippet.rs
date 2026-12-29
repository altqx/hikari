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

#[test]
fn a_press_outside_the_snippet_is_not_covered() {
    let f = Field::new("ab", "x${1:y}z", "cd");
    let walk = f.walk.as_ref().unwrap();
    assert!(walk.covers(2));
    assert!(walk.covers(5));
    assert!(!walk.covers(1));
    assert!(!walk.covers(6));
}

#[test]
fn unclosed_defaults_stay_as_text_without_repeated_parsing() {
    let open = "${1:".repeat(64);
    let e = expand(&format!("{open}a ${{2:b}} $3"));
    assert_eq!(e.text, format!("{open}a b "));
    let numbers: Vec<i32> = e.stops.iter().map(|stop| stop.number).collect();
    assert_eq!(numbers, [2, 3, 0]);
}
