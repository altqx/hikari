use std::cell::Cell;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Owner {
    Page,
    App,
    AnotherWindow,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Memory {
    #[default]
    NotOurs,
    OnThePage,
    LeftFromThePage,
}

/// The system gives the keyboard to the app's window when the user comes back to it, also when
/// they left it from the page.
#[derive(Default)]
pub(crate) struct KeyboardMemory(Cell<Memory>);

impl KeyboardMemory {
    pub(crate) fn forget(&self) {
        self.0.set(Memory::NotOurs);
    }

    /// Takes note of who has the keyboard now, and answers whether it belongs back on the page.
    pub(crate) fn belongs_back_on_page(&self, owner: Owner) -> bool {
        let before = self.0.get();
        self.0.set(match (owner, before) {
            (Owner::Page, _) => Memory::OnThePage,
            (Owner::AnotherWindow, Memory::OnThePage | Memory::LeftFromThePage) => {
                Memory::LeftFromThePage
            }
            (Owner::AnotherWindow, Memory::NotOurs) | (Owner::App, _) => Memory::NotOurs,
        });
        owner == Owner::App && before == Memory::LeftFromThePage
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_page_the_user_left_the_window_from_gets_the_keyboard_back() {
        use Owner::{AnotherWindow, App, Page};
        for (owners, back) in [
            (&[Page, AnotherWindow, App][..], true),
            (&[Page, AnotherWindow, AnotherWindow, App], true),
            (&[Page, App, AnotherWindow, App], false),
            (&[Page, AnotherWindow, App, App], false),
            (&[App, AnotherWindow, App], false),
        ] {
            let memory = KeyboardMemory::default();
            let last = owners
                .iter()
                .map(|owner| memory.belongs_back_on_page(*owner))
                .last();
            assert_eq!(last, Some(back), "{owners:?}");
        }
    }
}
