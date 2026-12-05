#![forbid(unsafe_code)]

use std::any::Any;
use std::cell::Cell;
use std::fmt;
use std::panic::{self, AssertUnwindSafe};

/// A panic caught at a bridge entry. Its `Display` is what C++ reads from `rust::Error::what()`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Panicked {
    pub message: String,
}

impl fmt::Display for Panicked {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Rust panicked: {}", self.message)
    }
}

impl std::error::Error for Panicked {}

thread_local! {
    static DEPTH: Cell<u32> = const { Cell::new(0) };
}

struct Entered;

impl Entered {
    fn new() -> Self {
        DEPTH.with(|depth| depth.set(depth.get() + 1));
        Entered
    }
}

impl Drop for Entered {
    fn drop(&mut self) {
        DEPTH.with(|depth| depth.set(depth.get() - 1));
    }
}

/// Runs `body` and turns a panic into `Err(Panicked)`, so no panic unwinds into C++ (Q781).
pub fn guard<T>(body: impl FnOnce() -> T) -> Result<T, Panicked> {
    let _entered = Entered::new();
    panic::catch_unwind(AssertUnwindSafe(body)).map_err(|payload| Panicked {
        message: payload_message(payload.as_ref()),
    })
}

/// Whether this thread is inside `guard`, so a panic here comes back as an error instead of ending the process.
pub fn inside_guard() -> bool {
    DEPTH.with(|depth| depth.get() > 0)
}

fn payload_message(payload: &(dyn Any + Send)) -> String {
    if let Some(text) = payload.downcast_ref::<&str>() {
        (*text).to_owned()
    } else if let Some(text) = payload.downcast_ref::<String>() {
        text.clone()
    } else {
        String::from("a panic without a message")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_passes_through() {
        assert_eq!(guard(|| 7), Ok(7));
    }

    #[test]
    fn a_str_panic_becomes_its_message() {
        let caught = guard(|| -> u8 { panic!("bad frame") }).unwrap_err();
        assert_eq!(caught.message, "bad frame");
        assert_eq!(caught.to_string(), "Rust panicked: bad frame");
    }

    #[test]
    fn a_formatted_panic_keeps_its_arguments() {
        let at = 12;
        let caught = guard(|| -> u8 { panic!("offset {at}") }).unwrap_err();
        assert_eq!(caught.message, "offset 12");
    }

    #[test]
    fn inside_guard_holds_only_while_the_body_runs() {
        assert!(!inside_guard());
        assert_eq!(guard(inside_guard), Ok(true));
        assert_eq!(guard(|| guard(inside_guard)), Ok(Ok(true)));
        let _ = guard(|| -> u8 { panic!("unwinds out") });
        assert!(!inside_guard());
    }

    #[test]
    fn a_panic_with_another_payload_still_reports() {
        let caught = guard(|| -> u8 { panic::panic_any(42_u32) }).unwrap_err();
        assert_eq!(caught.message, "a panic without a message");
    }
}
