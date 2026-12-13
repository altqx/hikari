#[cfg(all(target_os = "linux", target_env = "gnu"))]
mod sys {
    use std::ffi::{c_char, c_int};
    use std::ptr;

    const M_ARENA_MAX: c_int = -8;

    unsafe extern "C" {
        fn mallopt(param: c_int, value: c_int) -> c_int;
        fn malloc_info(options: c_int, stream: *mut libc::FILE) -> c_int;
        fn malloc_trim(pad: usize) -> c_int;
        fn open_memstream(ptr: *mut *mut c_char, sizeloc: *mut usize) -> *mut libc::FILE;
    }

    struct MallocBuf {
        ptr: *mut c_char,
    }

    impl Drop for MallocBuf {
        fn drop(&mut self) {
            if !self.ptr.is_null() {
                // SAFETY: `ptr` was allocated by glibc `open_memstream` and its stream is already closed.
                unsafe {
                    libc::free(self.ptr.cast());
                }
            }
        }
    }

    struct MemStream {
        stream: *mut libc::FILE,
    }

    impl MemStream {
        fn close(mut self) {
            if !self.stream.is_null() {
                let stream = self.stream;
                self.stream = ptr::null_mut();
                // SAFETY: `stream` is a live `FILE*` returned by `open_memstream` and closed once.
                unsafe {
                    libc::fclose(stream);
                }
            }
        }
    }

    impl Drop for MemStream {
        fn drop(&mut self) {
            if !self.stream.is_null() {
                // SAFETY: `stream` is a live `FILE*` returned by `open_memstream` and not yet closed.
                unsafe {
                    libc::fclose(self.stream);
                }
            }
        }
    }

    pub fn cap_arenas(max: i32) {
        // SAFETY: glibc `mallopt` accepts `M_ARENA_MAX` and any `c_int` cap.
        unsafe {
            let _ = mallopt(M_ARENA_MAX, max);
        }
    }

    pub fn arenas() -> usize {
        let mut buf = MallocBuf {
            ptr: ptr::null_mut(),
        };
        let mut size = 0usize;
        // SAFETY: `&mut buf.ptr` and `&mut size` stay pinned until `stream` is closed before `buf` drops.
        let raw = unsafe { open_memstream(&mut buf.ptr, &mut size) };
        if raw.is_null() {
            return 0;
        }
        let stream = MemStream { stream: raw };
        // SAFETY: `stream.stream` is a live writable `FILE*` returned by `open_memstream`.
        let rc = unsafe { malloc_info(0, stream.stream) };
        stream.close();
        if rc != 0 || buf.ptr.is_null() || size == 0 {
            return 0;
        }
        // SAFETY: `fclose` flushed `size` initialized bytes into `buf.ptr`, which stays alive until `buf` drops.
        let info = unsafe { std::slice::from_raw_parts(buf.ptr.cast::<u8>(), size) };
        count_heap_tags(info)
    }

    pub fn trim_freed_memory() -> i32 {
        // SAFETY: glibc `malloc_trim(0)` releases free memory from the top of the heap.
        unsafe { malloc_trim(0) }
    }

    fn count_heap_tags(info: &[u8]) -> usize {
        const TAG: &[u8] = b"<heap nr=";
        info.windows(TAG.len()).filter(|w| *w == TAG).count()
    }
}

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
mod sys {
    pub fn cap_arenas(_max: i32) {}

    pub fn arenas() -> usize {
        0
    }

    pub fn trim_freed_memory() -> i32 {
        0
    }
}

/// Caps glibc's malloc arena count via `mallopt(M_ARENA_MAX, max)`; no-op on non-glibc targets.
pub fn cap_arenas(max: i32) {
    sys::cap_arenas(max);
}

/// Returns the number of active glibc malloc arenas reported by `malloc_info`, or `0` on non-glibc targets.
pub fn arenas() -> usize {
    sys::arenas()
}

/// Returns free heap memory to the OS via glibc `malloc_trim(0)`; returns `0` on non-glibc targets.
pub fn trim_freed_memory() -> i32 {
    sys::trim_freed_memory()
}
