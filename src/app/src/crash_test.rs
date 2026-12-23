use std::path::Path;

use hikari_os_hooks::{c_abort_for_test, fault_for_test};

/// `HIKARISUB_CRASH_TEST`, in release builds too: package CI crashes the finished app to check its crash records.
pub(crate) fn requested() -> Option<String> {
    std::env::var("HIKARISUB_CRASH_TEST")
        .ok()
        .filter(|how| !how.is_empty())
}

/// Package CI looks for this function's name in the crash records.
#[inline(never)]
pub(crate) fn crash_for_test(how: &str, record: &Path) {
    let crash: fn() -> ! = match how {
        "segv" => fault_for_test,
        "abort" => c_abort_for_test,
        "rust-panic" => panic_for_test,
        _ => return,
    };
    say_where(how, record);
    crash()
}

pub(crate) fn say_where(how: &str, record: &Path) {
    eprintln!("HIKARISUB_CRASH_TEST={how}: record at {}", record.display());
}

fn panic_for_test() -> ! {
    panic!("HIKARISUB_CRASH_TEST=rust-panic")
}
