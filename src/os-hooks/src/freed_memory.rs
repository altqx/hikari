#[cfg(all(target_os = "linux", target_env = "gnu"))]
mod sys {
    use std::ffi::c_int;

    const M_ARENA_MAX: c_int = -8;

    unsafe extern "C" {
        fn mallopt(param: c_int, value: c_int) -> c_int;
        fn malloc_trim(pad: usize) -> c_int;
    }

    pub fn cap_arenas(max: i32) {
        // SAFETY: glibc `mallopt` accepts `M_ARENA_MAX` and any `c_int` cap.
        unsafe {
            let _ = mallopt(M_ARENA_MAX, max);
        }
    }

    pub fn trim_freed_memory() -> i32 {
        // SAFETY: glibc `malloc_trim(0)` releases free memory from the top of the heap.
        unsafe { malloc_trim(0) }
    }
}

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
mod sys {
    pub fn cap_arenas(_max: i32) {}

    pub fn trim_freed_memory() -> i32 {
        0
    }
}

/// Caps glibc's malloc arena count via `mallopt(M_ARENA_MAX, max)`; no-op on non-glibc targets.
pub fn cap_arenas(max: i32) {
    sys::cap_arenas(max);
}

/// Returns free heap memory to the OS via glibc `malloc_trim(0)`; returns `0` on non-glibc targets.
pub fn trim_freed_memory() -> i32 {
    sys::trim_freed_memory()
}
