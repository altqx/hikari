use hikari_bridge_guard::{Panicked, guard};

#[cxx::bridge(namespace = "hikari::rust")]
mod ffi {
    extern "Rust" {
        /// The rustc release this library was built with, such as "1.100.1".
        fn rustc_release() -> &'static str;

        /// Panics with `message` inside the bridge guard, so C++ catches `rust::Error`.
        fn panic_inside_guard(message: &str) -> Result<()>;
    }
}

fn rustc_release() -> &'static str {
    env!("HIKARI_RUSTC_RELEASE")
}

fn panic_inside_guard(message: &str) -> Result<(), Panicked> {
    guard(|| panic!("{message}"))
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
