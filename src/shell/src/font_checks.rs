use std::collections::HashMap;

use gpui::{App, Context, Entity, EventEmitter, Global};

/// Families have been added that nobody has answered; [`FontFamilyChecks::take_wanted`] gives them.
#[derive(Clone, Copy, Debug)]
pub struct FontFamiliesWanted;

/// [`FontFamilyChecks::substitute`] gives other answers now.
#[derive(Clone, Copy, Debug)]
pub struct FontFamiliesAnswered;

/// Which font the subtitle renderer draws a family with, among all fonts the active document can use.
///
/// Views ask while they draw and draw again on [`FontFamiliesAnswered`]; the fonts UI answers.
#[derive(Default)]
pub struct FontFamilyChecks {
    substitutes: HashMap<String, Option<String>>,
    wanted: Vec<String>,
}

impl EventEmitter<FontFamiliesWanted> for FontFamilyChecks {}
impl EventEmitter<FontFamiliesAnswered> for FontFamilyChecks {}

pub struct FontFamilyChecksHandle(pub Entity<FontFamilyChecks>);

impl Global for FontFamilyChecksHandle {}

impl FontFamilyChecks {
    /// The font drawn instead of `family`, empty when there is none; `None` when the family is
    /// there or isn't checked yet.
    pub fn substitute(&mut self, family: &str, cx: &mut Context<Self>) -> Option<String> {
        if family.is_empty() {
            return None;
        }
        if let Some(known) = self.substitutes.get(family) {
            return known.clone();
        }
        self.substitutes.insert(family.to_owned(), None);
        self.wanted.push(family.to_owned());
        cx.emit(FontFamiliesWanted);
        None
    }

    pub fn take_wanted(&mut self) -> Vec<String> {
        std::mem::take(&mut self.wanted)
    }

    pub fn answer(
        &mut self,
        substitutes: impl IntoIterator<Item = (String, Option<String>)>,
        cx: &mut Context<Self>,
    ) {
        let mut changed = false;
        for (family, substitute) in substitutes {
            let before = self.substitutes.insert(family, substitute.clone());
            changed |= before.flatten() != substitute;
        }
        if changed {
            cx.emit(FontFamiliesAnswered);
        }
    }

    /// Asks for every family again, because other fonts can be used now.
    pub fn recheck(&mut self, cx: &mut Context<Self>) {
        self.wanted = self.substitutes.keys().cloned().collect();
        if !self.wanted.is_empty() {
            cx.emit(FontFamiliesWanted);
        }
    }
}

/// [`FontFamilyChecks::substitute`] of the installed checks; `None` without them.
pub fn font_family_substitute(family: &str, cx: &mut App) -> Option<String> {
    let checks = cx.try_global::<FontFamilyChecksHandle>()?.0.clone();
    checks.update(cx, |checks, cx| checks.substitute(family, cx))
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use gpui::{AppContext as _, TestAppContext};

    use super::*;

    #[gpui::test]
    fn a_font_that_appears_later_stops_being_reported(cx: &mut TestAppContext) {
        let checks = cx.new(|_| FontFamilyChecks::default());
        let redraws = Rc::new(Cell::new(0));
        let counted = Rc::clone(&redraws);
        let _redraw = cx.update(|cx| {
            cx.subscribe(&checks, move |_, _: &FontFamiliesAnswered, _| {
                counted.set(counted.get() + 1);
            })
        });
        let ask = |cx: &mut TestAppContext| {
            checks.update(cx, |checks, cx| checks.substitute("Sign Font", cx))
        };
        let answer = |substitute: Option<&str>, cx: &mut TestAppContext| {
            checks.update(cx, |checks, cx| {
                assert_eq!(checks.take_wanted(), ["Sign Font"]);
                checks.answer([("Sign Font".into(), substitute.map(str::to_owned))], cx);
            });
        };
        assert_eq!((ask(cx), ask(cx)), (None, None));
        answer(Some("Arial"), cx);
        assert_eq!(ask(cx).as_deref(), Some("Arial"));

        checks.update(cx, |checks, cx| checks.recheck(cx));
        assert_eq!(ask(cx).as_deref(), Some("Arial"));
        answer(None, cx);
        assert_eq!((ask(cx), redraws.get()), (None, 2));

        checks.update(cx, |checks, cx| checks.recheck(cx));
        answer(None, cx);
        assert_eq!(redraws.get(), 2);
    }
}
