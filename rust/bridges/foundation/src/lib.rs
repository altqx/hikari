use hikari_bridge_guard::{Panicked, guard, inside_guard};
use std::panic;

#[cxx::bridge(namespace = "hikari::rust")]
mod ffi {
    extern "Rust" {
        /// The rustc release this library was built with, such as "1.100.1".
        fn rustc_release() -> &'static str;

        /// Panics with `message` inside the bridge guard, so C++ catches `rust::Error`.
        fn panic_inside_guard(message: &str) -> Result<()>;

        /// Panics outside the bridge guard, for HIKARISUB_CRASH_TEST=rust-panic: the process aborts.
        fn panic_outside_guard();
    }
}

fn rustc_release() -> &'static str {
    env!("HIKARI_RUSTC_RELEASE")
}

fn panic_inside_guard(message: &str) -> Result<(), Panicked> {
    guard(|| panic!("{message}"))
}

/// Makes a panic outside every bridge guard call `record_crash`, which writes the crash record, and then abort.
/// Panics inside a guard still come back as `rust::Error`. C++ calls it once, after the crash handler is installed;
/// `hikari/rust/panic_hook.h` declares it.
// SAFETY: no other symbol in the program has this name.
#[unsafe(no_mangle)]
pub extern "C" fn hikari_rust_install_panic_hook(record_crash: extern "C" fn()) {
    let previous = panic::take_hook();
    panic::set_hook(Box::new(move |info| {
        previous(info);
        if !inside_guard() {
            record_crash();
            std::process::abort();
        }
    }));
}

#[inline(never)]
fn panic_outside_guard() {
    panic!("HIKARISUB_CRASH_TEST=rust-panic");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_release_is_a_version_number() {
        let parts: Vec<&str> = rustc_release().split('.').collect();
        assert_eq!(parts.len(), 3);
        assert!(parts.iter().all(|part| part.parse::<u32>().is_ok()));
    }

    #[test]
    fn the_panic_comes_back_as_an_error() {
        let error = panic_inside_guard("from the test").unwrap_err();
        assert_eq!(error.message, "from the test");
    }
}
