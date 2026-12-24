use crate::modules::{Module, NamedFolders, debug_id};
use crate::record::{CrashFrame, CrashRecord, STRICT_MAX_FRAMES};

const MODULE_LIST: u32 = 4;
const EXCEPTION: u32 = 6;
const SYSTEM_INFO: u32 = 7;
const MODULE_SIZE: usize = 108;
const MAX_MODULES: usize = 4096;
const WINDOWS: u32 = 2;
const X64: u16 = 9;
const ARM64: [u16; 2] = [12, 0x8003];

/// The record of the crash a minidump holds. `stack` has the crashed thread's return addresses, innermost first;
/// the ones before the crash itself, from the crash handler, are left out.
pub fn record_of_minidump(dump: &[u8], stack: &[u64], version: &str) -> CrashRecord {
    let dump = Dump(dump);
    let modules = dump.modules().unwrap_or_default();
    let folders = NamedFolders::around_program(modules.first().map_or("", |(m, _)| &m.file));
    let frame = |address: &u64| -> CrashFrame {
        let inside = |(module, size): &&(Module, u64)| {
            address
                .checked_sub(module.base)
                .is_some_and(|offset| offset < *size)
        };
        let module = modules.iter().find(inside);
        let whole = module.map(|(piece, _)| from_the_start_of_its_file(piece, &modules));
        folders.frame(*address, whole.as_ref())
    };
    let crashed_at = dump.crashed_at().filter(|address| *address != 0);
    let from_crash = match crashed_at {
        Some(at) => stack.iter().position(|address| *address == at),
        None => Some(0),
    };
    let frames = match from_crash {
        Some(start) => stack[start..].iter().map(frame).collect(),
        None => crashed_at.iter().map(frame).collect::<Vec<_>>(),
    };
    let code = dump.exception_code();
    let (mechanism, record_type) = if dump.is_from_windows() {
        ("seh", exception_name(code))
    } else {
        ("signal", signal_name(code).to_owned())
    };
    CrashRecord {
        version: version.to_owned(),
        record_type,
        mechanism: mechanism.to_owned(),
        frames: frames.into_iter().take(STRICT_MAX_FRAMES).collect(),
        ..CrashRecord::default()
    }
}

/// A Linux dump lists a file in pieces when an unmapped page lies between its headers and its code.
fn from_the_start_of_its_file(piece: &Module, modules: &[(Module, u64)]) -> Module {
    let pieces = modules.iter().map(|(module, _)| module);
    let of_file = pieces.filter(|m| m.file == piece.file && m.debug_id == piece.debug_id);
    let start = of_file.min_by_key(|module| module.base);
    start.unwrap_or(piece).clone()
}

fn signal_name(signal: Option<u32>) -> &'static str {
    match signal {
        Some(4) => "SIGILL",
        Some(5) => "SIGTRAP",
        Some(6) => "SIGABRT",
        Some(7) => "SIGBUS",
        Some(8) => "SIGFPE",
        Some(11) => "SIGSEGV",
        _ => "NATIVE_CRASH",
    }
}

fn exception_name(code: Option<u32>) -> String {
    let name = match code {
        Some(0xc000_0005) => "EXCEPTION_ACCESS_VIOLATION",
        Some(0xc000_0006) => "EXCEPTION_IN_PAGE_ERROR",
        Some(0xc000_001d) => "EXCEPTION_ILLEGAL_INSTRUCTION",
        Some(0xc000_008c) => "EXCEPTION_ARRAY_BOUNDS_EXCEEDED",
        Some(0xc000_008e) => "EXCEPTION_FLT_DIVIDE_BY_ZERO",
        Some(0xc000_0094) => "EXCEPTION_INT_DIVIDE_BY_ZERO",
        Some(0xc000_0096) => "EXCEPTION_PRIV_INSTRUCTION",
        Some(0xc000_00fd) => "EXCEPTION_STACK_OVERFLOW",
        Some(0xc000_0374) => "STATUS_HEAP_CORRUPTION",
        Some(0xc000_0409) => "STATUS_STACK_BUFFER_OVERRUN",
        Some(0x8000_0002) => "EXCEPTION_DATATYPE_MISALIGNMENT",
        Some(0x4000_0015) => "SIGABRT",
        Some(0xe06d_7363) => "CPP_EXCEPTION",
        Some(other) => return format!("{other:#x}"),
        None => "NATIVE_CRASH",
    };
    name.to_owned()
}

struct Dump<'a>(&'a [u8]);

impl Dump<'_> {
    fn bytes(&self, at: usize, size: usize) -> Option<&[u8]> {
        self.0.get(at..at.checked_add(size)?)
    }

    fn u16(&self, at: usize) -> Option<u16> {
        Some(u16::from_le_bytes(self.bytes(at, 2)?.try_into().ok()?))
    }

    fn u32(&self, at: usize) -> Option<u32> {
        Some(u32::from_le_bytes(self.bytes(at, 4)?.try_into().ok()?))
    }

    fn u64(&self, at: usize) -> Option<u64> {
        Some(u64::from_le_bytes(self.bytes(at, 8)?.try_into().ok()?))
    }

    /// Where a stream starts, and its size.
    fn stream(&self, kind: u32) -> Option<(usize, usize)> {
        if self.bytes(0, 4)? != b"MDMP" {
            return None;
        }
        let count = self.u32(8)? as usize;
        let directory = self.u32(12)? as usize;
        (0..count.min(256)).find_map(|index| {
            let entry = directory + index * 12;
            (self.u32(entry)? == kind)
                .then(|| Some((self.u32(entry + 8)? as usize, self.u32(entry + 4)? as usize)))?
        })
    }

    fn is_from_windows(&self) -> bool {
        self.stream(SYSTEM_INFO)
            .and_then(|(at, _)| self.u32(at + 20))
            == Some(WINDOWS)
    }

    fn exception_code(&self) -> Option<u32> {
        self.u32(self.stream(EXCEPTION)?.0 + 8)
    }

    fn crashed_at(&self) -> Option<u64> {
        let context = self.u32(self.stream(EXCEPTION)?.0 + 164)? as usize;
        let program_counter = match self.u16(self.stream(SYSTEM_INFO)?.0)? {
            X64 => 0xf8,
            machine if ARM64.contains(&machine) => 0x108,
            _ => return None,
        };
        self.u64(context.checked_add(program_counter)?)
    }

    fn modules(&self) -> Option<Vec<(Module, u64)>> {
        let (at, size) = self.stream(MODULE_LIST)?;
        let count = (self.u32(at)? as usize).min(MAX_MODULES);
        let padding = if size == 8 + count * MODULE_SIZE {
            4
        } else {
            0
        };
        let first = at + 4 + padding;
        (0..count)
            .map(|index| self.module(first + index * MODULE_SIZE))
            .collect()
    }

    fn module(&self, at: usize) -> Option<(Module, u64)> {
        let module = Module {
            file: self.string(self.u32(at + 20)? as usize)?,
            base: self.u64(at)?,
            debug_id: self.debug_id(self.u32(at + 80)? as usize, self.u32(at + 76)? as usize),
        };
        Some((module, u64::from(self.u32(at + 8)?)))
    }

    fn string(&self, at: usize) -> Option<String> {
        let size = self.u32(at)? as usize;
        let units: Vec<u16> = self
            .bytes(at + 4, size)?
            .as_chunks::<2>()
            .0
            .iter()
            .map(|unit| u16::from_le_bytes(*unit))
            .collect();
        Some(String::from_utf16_lossy(&units))
    }

    fn debug_id(&self, at: usize, size: usize) -> Option<String> {
        let (kind, id) = self.bytes(at, size)?.split_at_checked(4)?;
        match kind {
            b"RSDS" => {
                let age = u32::from_le_bytes(id.get(16..20)?.try_into().ok()?);
                Some(debug_id(&id[..16], age))
            }
            b"LEpB" if !id.is_empty() => Some(debug_id(id, 0)),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const APP: &str = "/opt/hikarisub/hikarisub";
    const OTHER: &str = "/opt/hikarisub/lib/other.so";

    fn dump_with_modules(modules: &[(&str, u64, u32)]) -> Vec<u8> {
        let list_at = 32 + 12;
        let mut tail_at = list_at + 4 + modules.len() * MODULE_SIZE;
        let mut dump = vec![0; tail_at];
        dump[..4].copy_from_slice(b"MDMP");
        let put = |dump: &mut Vec<u8>, at: usize, value: u32| {
            dump[at..at + 4].copy_from_slice(&value.to_le_bytes());
        };
        let list_size = tail_at - list_at;
        for (at, value) in [
            (8, 1),
            (12, 32),
            (32, MODULE_LIST),
            (36, list_size as u32),
            (40, list_at as u32),
            (list_at, modules.len() as u32),
        ] {
            put(&mut dump, at, value);
        }
        for (index, (file, base, size)) in modules.iter().enumerate() {
            let at = list_at + 4 + index * MODULE_SIZE;
            let name: Vec<u8> = file.encode_utf16().flat_map(u16::to_le_bytes).collect();
            let id = [b"LEpB".as_slice(), file.as_bytes()].concat();
            dump[at..at + 8].copy_from_slice(&base.to_le_bytes());
            put(&mut dump, at + 8, *size);
            put(&mut dump, at + 20, tail_at as u32);
            put(&mut dump, at + 76, id.len() as u32);
            put(&mut dump, at + 80, (tail_at + 4 + name.len()) as u32);
            dump.extend((name.len() as u32).to_le_bytes());
            dump.extend(name);
            dump.extend(id);
            tail_at = dump.len();
        }
        dump
    }

    #[test]
    fn a_program_listed_in_pieces_is_measured_from_its_first() {
        let dump = dump_with_modules(&[
            (APP, 0x10_0000, 0x1000),
            (APP, 0x10_2000, 0x5000),
            (OTHER, 0x20_0000, 0x1000),
        ]);
        let record = record_of_minidump(&dump, &[0x10_2345, 0x20_0010, 0x10_1800], "0.1.0");
        let frames: Vec<_> = record
            .frames
            .iter()
            .map(|frame| (frame.module.as_str(), frame.offset))
            .collect();
        assert_eq!(
            frames,
            [("hikarisub", 0x2345), ("other.so", 0x10), ("other", 0)]
        );
    }
}
