use std::path::Path;
use std::sync::OnceLock;

use hikari_crash_report::{CrashFrame, Module, NamedFolders, STRICT_MAX_FRAMES};

/// What the addresses of this process's own code point into. Not for signal handlers.
pub(crate) fn frames_at(addresses: &[u64]) -> Vec<CrashFrame> {
    static FOLDERS: OnceLock<NamedFolders> = OnceLock::new();
    let folders = FOLDERS.get_or_init(|| {
        let program = std::env::current_exe().unwrap_or_default();
        NamedFolders::around_program(&program.to_string_lossy())
    });
    addresses
        .iter()
        .take(STRICT_MAX_FRAMES)
        .map(|&address| folders.frame(address, platform::module_at(address).as_ref()))
        .collect()
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

#[cfg(unix)]
mod platform {
    use std::ffi::{CStr, OsStr, c_int, c_void};
    use std::os::unix::ffi::OsStrExt as _;
    use std::path::Path;

    use hikari_crash_report::{Module, debug_id};

    const PAGE: u64 = 4096;
    const GNU_BUILD_ID: u32 = 3;

    struct Search {
        address: u64,
        found: Option<Module>,
    }

    pub fn module_at(address: u64) -> Option<Module> {
        let mut search = Search {
            address,
            found: None,
        };
        // SAFETY: `look` only runs during this call, with this pointer to a live `Search`.
        unsafe { libc::dl_iterate_phdr(Some(look), (&raw mut search).cast()) };
        search.found
    }

    unsafe extern "C" fn look(
        info: *mut libc::dl_phdr_info,
        _size: libc::size_t,
        search: *mut c_void,
    ) -> c_int {
        // SAFETY: The loader passes a valid entry, and `module_at` its own `Search`.
        let (info, search) = unsafe { (&*info, &mut *search.cast::<Search>()) };
        if info.dlpi_phdr.is_null() {
            return 0;
        }
        // SAFETY: The loader keeps the headers of a loaded file mapped, and holds its lock during the walk.
        let headers =
            unsafe { std::slice::from_raw_parts(info.dlpi_phdr, usize::from(info.dlpi_phnum)) };
        let start_of = |header: &libc::Elf64_Phdr| info.dlpi_addr.wrapping_add(header.p_vaddr);
        let is_loaded = |from: u64, size: u64| {
            headers
                .iter()
                .filter(|header| header.p_type == libc::PT_LOAD)
                .any(|header| {
                    from.checked_sub(start_of(header)).is_some_and(|skipped| {
                        skipped
                            .checked_add(size)
                            .is_some_and(|end| end <= header.p_memsz)
                    })
                })
        };
        if !is_loaded(search.address, 1) {
            return 0;
        }
        let first = headers
            .iter()
            .filter(|header| header.p_type == libc::PT_LOAD)
            .map(start_of)
            .min()
            .unwrap_or_default();
        let id = headers
            .iter()
            .filter(|header| header.p_type == libc::PT_NOTE)
            .filter(|header| is_loaded(start_of(header), header.p_memsz))
            .find_map(|header| {
                // SAFETY: The whole range is inside a loaded segment of a file that stays mapped during the walk.
                let notes = unsafe {
                    std::slice::from_raw_parts(
                        start_of(header) as *const u8,
                        header.p_memsz as usize,
                    )
                };
                build_id(notes, if header.p_align == 8 { 8 } else { 4 })
            });
        search.found = Some(Module {
            file: file_of(info),
            base: first / PAGE * PAGE,
            debug_id: id.map(|id| debug_id(id, 0)),
        });
        1
    }

    fn file_of(info: &libc::dl_phdr_info) -> String {
        if !info.dlpi_name.is_null() {
            // SAFETY: A non-null name from the loader ends with NUL and lives as long as the file is loaded.
            let name = unsafe { CStr::from_ptr(info.dlpi_name) };
            if !name.is_empty() {
                return super::text(Path::new(OsStr::from_bytes(name.to_bytes())));
            }
        }
        super::text(&std::env::current_exe().unwrap_or_default())
    }

    fn build_id(mut notes: &[u8], align: usize) -> Option<&[u8]> {
        loop {
            let (header, rest) = notes.split_at_checked(12)?;
            let field = |at: usize| u32::from_ne_bytes(header[at..at + 4].try_into().unwrap());
            let (name_size, id_size) = (field(0) as usize, field(4) as usize);
            let id_at = name_size.next_multiple_of(align);
            let id = rest.get(id_at..id_at.checked_add(id_size)?)?;
            if field(8) == GNU_BUILD_ID && rest.get(..name_size)? == b"GNU\0" && !id.is_empty() {
                return Some(id);
            }
            notes = rest.get(id_at + id_size.next_multiple_of(align)..)?;
        }
    }
}

#[cfg(windows)]
mod platform {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt as _;
    use std::path::Path;
    use std::ptr;

    use hikari_crash_report::{Module, debug_id};
    use windows_sys::Win32::Foundation::HMODULE;
    use windows_sys::Win32::System::LibraryLoader::{
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
        GetModuleFileNameW, GetModuleHandleExW,
    };

    const PE32_PLUS: u16 = 0x20b;
    const CODE_VIEW: u32 = 2;
    const HEADERS: usize = 0x1000;

    pub fn module_at(address: u64) -> Option<Module> {
        let mut module: HMODULE = ptr::null_mut();
        // SAFETY: With FROM_ADDRESS the name is only an address to look up, and `module` is a live out pointer.
        let found = unsafe {
            GetModuleHandleExW(
                GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS
                    | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
                address as *const u16,
                &mut module,
            )
        };
        if found == 0 || module.is_null() {
            return None;
        }
        let mut name = vec![0u16; 4096];
        // SAFETY: `name` has the length that is passed.
        let length = unsafe { GetModuleFileNameW(module, name.as_mut_ptr(), name.len() as u32) };
        let file = OsString::from_wide(&name[..length as usize]);
        Some(Module {
            file: super::text(Path::new(&file)),
            base: module as u64,
            debug_id: Image {
                base: module.cast(),
                size: HEADERS,
            }
            .debug_id(),
        })
    }

    struct Image {
        base: *const u8,
        size: usize,
    }

    impl Image {
        fn bytes<const N: usize>(&self, at: usize) -> Option<[u8; N]> {
            if at.checked_add(N)? > self.size {
                return None;
            }
            // SAFETY: The range is inside the image, which stays loaded: this process's own code is running in it.
            Some(unsafe { self.base.add(at).cast::<[u8; N]>().read_unaligned() })
        }

        fn u32(&self, at: usize) -> Option<usize> {
            Some(u32::from_le_bytes(self.bytes(at)?) as usize)
        }

        fn debug_id(mut self) -> Option<String> {
            let header = self.u32(0x3c)?;
            let is_pe = self.bytes(header)? == *b"PE\0\0";
            if !is_pe || u16::from_le_bytes(self.bytes(header + 24)?) != PE32_PLUS {
                return None;
            }
            let (entries, size) = (self.u32(header + 184)?, self.u32(header + 188)?);
            self.size = self.u32(header + 80)?;
            (0..size / 28)
                .map(|index| entries + index * 28)
                .filter(|entry| self.u32(entry + 12) == Some(CODE_VIEW as usize))
                .find_map(|entry| {
                    let record = self.u32(entry + 20).filter(|at| *at != 0)?;
                    let is_pdb = self.bytes(record)? == *b"RSDS";
                    let age = u32::from_le_bytes(self.bytes(record + 20)?);
                    is_pdb.then(|| Some(debug_id(&self.bytes::<16>(record + 4)?, age)))?
                })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_is_found_in_its_program_with_its_build_id() {
        let here = code_is_found_in_its_program_with_its_build_id as *const () as u64;
        let frames = frames_at(&[here, 1]);
        let program = std::env::current_exe().unwrap();
        let name = program.file_name().unwrap().to_string_lossy();
        assert_eq!(frames[0].module, name);
        assert_eq!(frames[0].base.unwrap() + frames[0].offset, here);
        assert!(hikari_crash_report::is_debug_id(
            frames[0].debug_id.as_deref().unwrap()
        ));
        assert_eq!(frames[1], CrashFrame::plain("other", 0));
    }
}
