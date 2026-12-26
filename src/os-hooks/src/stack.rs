use hikari_crash_report::STRICT_MAX_FRAMES;

/// Room for a full record and the frames of the crash handler before it.
pub(crate) const ROOM: usize = STRICT_MAX_FRAMES + 16;

/// Return addresses of one thread, innermost first.
pub(crate) struct Stack {
    addresses: [u64; ROOM],
    count: usize,
}

impl Stack {
    pub(crate) fn addresses(&self) -> &[u64] {
        &self.addresses[..self.count]
    }

    pub(crate) fn as_bytes(&self) -> &[u8] {
        // SAFETY: Every byte of an initialised `u64` is a valid `u8`, and the length is the same memory.
        unsafe {
            std::slice::from_raw_parts(
                self.addresses.as_ptr().cast(),
                self.count * size_of::<u64>(),
            )
        }
    }

    pub(crate) fn from_bytes(bytes: &[u8]) -> Vec<u64> {
        bytes
            .as_chunks::<8>()
            .0
            .iter()
            .map(|address| u64::from_ne_bytes(*address))
            .collect()
    }
}

#[cfg(all(windows, any(target_arch = "x86_64", target_arch = "aarch64")))]
pub(crate) use platform::Copied;
#[cfg(windows)]
pub(crate) use platform::of_exception;
pub(crate) use platform::{here, prepare};

#[cfg(unix)]
mod platform {
    use std::ffi::{c_int, c_void};

    use super::{ROOM, Stack};

    #[cfg(target_os = "linux")]
    unsafe extern "C" {
        fn backtrace(buffer: *mut *mut c_void, size: c_int) -> c_int;
    }

    /// Loads the unwinder, which a signal handler must not do.
    pub(crate) fn prepare() {
        let _ = here();
    }

    #[inline(never)]
    pub(crate) fn here() -> Stack {
        let mut stack = Stack {
            addresses: [0; ROOM],
            count: 0,
        };
        #[cfg(target_os = "linux")]
        {
            const { assert!(size_of::<*mut c_void>() == size_of::<u64>()) };
            // SAFETY: The buffer has room for `ROOM` pointers, which are as large as its elements.
            let count = unsafe { backtrace(stack.addresses.as_mut_ptr().cast(), ROOM as c_int) };
            stack.count = usize::try_from(count).unwrap_or_default();
        }
        stack
    }
}

#[cfg(windows)]
mod platform {
    use windows_sys::Win32::System::Diagnostics::Debug::{
        CONTEXT, EXCEPTION_POINTERS, RtlCaptureStackBackTrace,
    };

    #[cfg(target_arch = "x86_64")]
    use windows_sys::Win32::System::Diagnostics::Debug::CONTEXT_FULL_AMD64;
    #[cfg(target_arch = "aarch64")]
    use windows_sys::Win32::System::Diagnostics::Debug::CONTEXT_FULL_ARM64;
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    use windows_sys::Win32::{
        Foundation::HANDLE,
        System::Diagnostics::Debug::{CONTEXT_FLAGS, GetThreadContext},
    };

    use super::{ROOM, Stack};

    /// `CONTEXT` with the alignment that Windows needs and `windows-sys` leaves out.
    #[repr(C, align(16))]
    struct Registers(CONTEXT);

    pub(crate) fn prepare() {}

    #[inline(never)]
    pub(crate) fn here() -> Stack {
        let mut stack = Stack {
            addresses: [0; ROOM],
            count: 0,
        };
        const { assert!(size_of::<*mut core::ffi::c_void>() == size_of::<u64>()) };
        // SAFETY: The buffer has room for `ROOM` pointers, which are as large as its elements.
        let count = unsafe {
            RtlCaptureStackBackTrace(
                0,
                ROOM as u32,
                stack.addresses.as_mut_ptr().cast(),
                std::ptr::null_mut(),
            )
        };
        stack.count = usize::from(count);
        stack
    }

    /// # Safety
    ///
    /// `exception` is what Windows passed to this process's exception filter, which is still running.
    pub(crate) unsafe fn of_exception(exception: *const EXCEPTION_POINTERS) -> Stack {
        // SAFETY: The caller vouches for the pointer, and Windows fills in the context.
        let registers = Registers(unsafe { *(*exception).ContextRecord });
        // SAFETY: The thread is stopped in the filter, so its stack is there and doesn't change.
        unsafe { unwind(registers, |_| true) }
    }

    /// # Safety
    ///
    /// The stack that `registers` describe can be read wherever `is_readable` says so.
    #[cfg(target_arch = "x86_64")]
    unsafe fn unwind(mut registers: Registers, is_readable: impl Fn(u64) -> bool) -> Stack {
        use windows_sys::Win32::System::Diagnostics::Debug::{
            RtlLookupFunctionEntry, RtlVirtualUnwind, UNW_FLAG_NHANDLER,
        };

        let mut stack = Stack {
            addresses: [0; ROOM],
            count: 0,
        };
        let context = &mut registers.0;
        while stack.count < ROOM && context.Rip != 0 && is_readable(context.Rsp) {
            stack.addresses[stack.count] = context.Rip;
            stack.count += 1;
            let mut image = 0;
            // SAFETY: `image` is a live out pointer, and the history table is optional.
            let function =
                unsafe { RtlLookupFunctionEntry(context.Rip, &mut image, std::ptr::null_mut()) };
            if function.is_null() {
                // SAFETY: A leaf function has its return address on top of the stack, which was found readable.
                context.Rip = unsafe { (context.Rsp as *const u64).read_unaligned() };
                context.Rsp += 8;
                continue;
            }
            let (mut handler, mut frame) = (std::ptr::null_mut(), 0);
            // SAFETY: The entry belongs to `Rip` in `image`, and every out pointer is live.
            unsafe {
                RtlVirtualUnwind(
                    UNW_FLAG_NHANDLER,
                    image,
                    context.Rip,
                    function,
                    context,
                    &mut handler,
                    &mut frame,
                    std::ptr::null_mut(),
                );
            }
        }
        stack
    }

    /// # Safety
    ///
    /// The stack that `registers` describe can be read wherever `is_readable` says so.
    #[cfg(target_arch = "aarch64")]
    unsafe fn unwind(mut registers: Registers, is_readable: impl Fn(u64) -> bool) -> Stack {
        use windows_sys::Win32::System::Diagnostics::Debug::{
            CONTEXT_UNWOUND_TO_CALL_ARM64, RtlLookupFunctionEntry, RtlVirtualUnwind,
            UNW_FLAG_NHANDLER,
        };

        let mut stack = Stack {
            addresses: [0; ROOM],
            count: 0,
        };
        let context = &mut registers.0;
        let mut used_leaf = false;
        while stack.count < ROOM && context.Pc != 0 && is_readable(context.Sp) {
            stack.addresses[stack.count] = context.Pc;
            stack.count += 1;
            let pc = context.Pc as usize;
            let mut image = 0usize;
            // SAFETY: `image` is a live out pointer, and the history table is optional.
            let function = unsafe { RtlLookupFunctionEntry(pc, &mut image, std::ptr::null_mut()) };
            if function.is_null() {
                // SAFETY: `Anonymous.Lr` is always initialized in the ARM64 context union.
                let lr = unsafe { context.Anonymous.Anonymous.Lr };
                if used_leaf || lr == 0 || lr == context.Pc {
                    break;
                }
                used_leaf = true;
                context.Pc = lr;
                context.ContextFlags |= CONTEXT_UNWOUND_TO_CALL_ARM64;
                continue;
            }
            let (prev_pc, prev_sp) = (context.Pc, context.Sp);
            let (mut handler, mut frame) = (std::ptr::null_mut(), 0usize);
            // SAFETY: The entry belongs to `Pc` in `image`, and every out pointer is live.
            unsafe {
                RtlVirtualUnwind(
                    UNW_FLAG_NHANDLER,
                    image,
                    pc,
                    function,
                    context,
                    &mut handler,
                    &mut frame,
                    std::ptr::null_mut(),
                );
            }
            if context.Pc == prev_pc && context.Sp <= prev_sp {
                break;
            }
        }
        stack
    }

    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    unsafe fn unwind(_registers: Registers, _is_readable: impl Fn(u64) -> bool) -> Stack {
        Stack {
            addresses: [0; ROOM],
            count: 0,
        }
    }

    #[cfg(target_arch = "x86_64")]
    const CONTEXT_FULL: CONTEXT_FLAGS = CONTEXT_FULL_AMD64;
    #[cfg(target_arch = "aarch64")]
    const CONTEXT_FULL: CONTEXT_FLAGS = CONTEXT_FULL_ARM64;

    #[cfg(target_arch = "x86_64")]
    fn stack_pointer(context: &CONTEXT) -> u64 {
        context.Rsp
    }

    #[cfg(target_arch = "aarch64")]
    fn stack_pointer(context: &CONTEXT) -> u64 {
        context.Sp
    }

    #[cfg(target_arch = "x86_64")]
    fn relocate_registers(context: &mut CONTEXT, moved: impl Fn(u64) -> u64) {
        for register in [
            &mut context.Rsp,
            &mut context.Rbp,
            &mut context.Rax,
            &mut context.Rbx,
            &mut context.Rcx,
            &mut context.Rdx,
            &mut context.Rsi,
            &mut context.Rdi,
            &mut context.R8,
            &mut context.R9,
            &mut context.R10,
            &mut context.R11,
            &mut context.R12,
            &mut context.R13,
            &mut context.R14,
            &mut context.R15,
        ] {
            *register = moved(*register);
        }
    }

    #[cfg(target_arch = "aarch64")]
    fn relocate_registers(context: &mut CONTEXT, moved: impl Fn(u64) -> u64) {
        context.Sp = moved(context.Sp);
        // SAFETY: `X` spans all 31 general-purpose registers (`X0`..`X28`, `Fp`, `Lr`) of the ARM64 context union.
        for register in unsafe { &mut context.Anonymous.X } {
            *register = moved(*register);
        }
    }

    /// A copy of a stopped thread's stack. It is unwound after the thread runs again, because the unwinder can take
    /// a lock that the stopped thread holds.
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    pub(crate) struct Copied {
        registers: Registers,
        room: Vec<u64>,
        first: usize,
        words: usize,
    }

    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    impl Copied {
        const MOST: usize = 1024 * 1024 / size_of::<u64>();

        pub(crate) fn with_room() -> Self {
            Self {
                registers: Registers(CONTEXT {
                    ContextFlags: CONTEXT_FULL,
                    ..CONTEXT::default()
                }),
                room: vec![0; Self::MOST + 1],
                first: 0,
                words: 0,
            }
        }

        /// Doesn't allocate or free memory: the stopped thread can hold the heap's lock.
        ///
        /// # Safety
        ///
        /// `thread` is stopped, and `stack_base` is the base of its stack.
        pub(crate) unsafe fn copy_stopped(&mut self, thread: HANDLE, stack_base: u64) -> bool {
            // SAFETY: The thread is stopped, and `Registers` is an aligned out structure.
            if unsafe { GetThreadContext(thread, &mut self.registers.0) } == 0 {
                return false;
            }
            let from = stack_pointer(&self.registers.0);
            let words = stack_base.saturating_sub(from) as usize / size_of::<u64>();
            self.words = words.min(Self::MOST);
            self.first = usize::from((self.room.as_ptr() as u64 ^ from) & 8 != 0);
            let copy = &mut self.room[self.first..][..self.words];
            // SAFETY: The thread is stopped, so everything from its stack pointer to its base is readable.
            unsafe {
                std::ptr::copy_nonoverlapping(
                    from as *const u8,
                    copy.as_mut_ptr().cast(),
                    size_of_val(copy),
                );
            }
            true
        }

        pub(crate) fn unwind(mut self) -> Stack {
            let context = &mut self.registers.0;
            let copied = &mut self.room[self.first..][..self.words];
            let from = stack_pointer(context);
            let size = size_of_val(copied) as u64;
            let copy = copied.as_mut_ptr() as u64;
            let moved = |value: u64| match value.checked_sub(from) {
                Some(offset) if offset < size => copy + offset,
                _ => value,
            };
            for word in copied {
                *word = moved(*word);
            }
            relocate_registers(context, moved);
            let end = copy + size;
            let is_readable = |at: u64| (copy..end.saturating_sub(7)).contains(&at);
            // SAFETY: Every pointer into the stack now points into the copy, and `is_readable` stays inside it.
            unsafe { unwind(self.registers, is_readable) }
        }
    }
}
