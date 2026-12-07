//! A panic in any entry leaves C++ with a failed field (`false`, or a failed reader), never an exception: these run
//! once per field.

use hikari_bridge_guard::guard;
use hikari_helper_messages as messages;
use messages::Reader;

#[cxx::bridge(namespace = "hikari::rust::messages")]
mod ffi {
    extern "Rust" {
        fn u8_len() -> usize;
        fn i32_len() -> usize;
        fn i64_len() -> usize;
        fn f64_len() -> usize;
        /// The bytes a `bytes` or `str` field holding `length` bytes takes.
        fn bytes_len(length: usize) -> usize;

        /// Each `put_*` writes one field into `slot`, which must be exactly the field's size; otherwise it writes
        /// nothing and returns false.
        fn put_u8(slot: &mut [u8], value: u8) -> bool;
        fn put_i32(slot: &mut [u8], value: i32) -> bool;
        fn put_i64(slot: &mut [u8], value: i64) -> bool;
        fn put_f64(slot: &mut [u8], value: f64) -> bool;
        fn put_bytes(slot: &mut [u8], value: &[u8]) -> bool;

        /// Each `read_*` reads the field at `at` and moves `at` past it. A short payload, `at` past the end or `ok`
        /// already false leave `ok` false and yield zero or an empty field.
        fn read_u8(payload: &[u8], at: &mut usize, ok: &mut bool) -> u8;
        fn read_i32(payload: &[u8], at: &mut usize, ok: &mut bool) -> i32;
        fn read_i64(payload: &[u8], at: &mut usize, ok: &mut bool) -> i64;
        fn read_f64(payload: &[u8], at: &mut usize, ok: &mut bool) -> f64;
        /// A `bytes` or `str` field where it lies in `payload`: returns its offset (0 when empty) and sets `length`.
        fn read_view(payload: &[u8], at: &mut usize, ok: &mut bool, length: &mut usize) -> usize;
    }
}

fn u8_len() -> usize {
    messages::U8_LEN
}

fn i32_len() -> usize {
    messages::I32_LEN
}

fn i64_len() -> usize {
    messages::I64_LEN
}

fn f64_len() -> usize {
    messages::F64_LEN
}

fn bytes_len(length: usize) -> usize {
    guard(|| messages::bytes_len(length)).unwrap_or(0)
}

fn put_u8(slot: &mut [u8], value: u8) -> bool {
    guard(|| messages::put_u8(slot, value)).unwrap_or(false)
}

fn put_i32(slot: &mut [u8], value: i32) -> bool {
    guard(|| messages::put_i32(slot, value)).unwrap_or(false)
}

fn put_i64(slot: &mut [u8], value: i64) -> bool {
    guard(|| messages::put_i64(slot, value)).unwrap_or(false)
}

fn put_f64(slot: &mut [u8], value: f64) -> bool {
    guard(|| messages::put_f64(slot, value)).unwrap_or(false)
}

fn put_bytes(slot: &mut [u8], value: &[u8]) -> bool {
    guard(|| messages::put_bytes(slot, value)).unwrap_or(false)
}

fn read<'a, T: Default>(
    payload: &'a [u8],
    at: &mut usize,
    ok: &mut bool,
    field: impl FnOnce(&mut Reader<'a>) -> T,
) -> T {
    let (start, was_ok) = (*at, *ok);
    let read = guard(|| {
        let mut reader = Reader::resume(payload, start, was_ok);
        let value = field(&mut reader);
        (value, reader.position(), reader.ok())
    });
    match read {
        Ok((value, position, still_ok)) => {
            *at = position;
            *ok = still_ok;
            value
        }
        Err(_) => {
            *ok = false;
            T::default()
        }
    }
}

fn read_u8(payload: &[u8], at: &mut usize, ok: &mut bool) -> u8 {
    read(payload, at, ok, Reader::u8)
}

fn read_i32(payload: &[u8], at: &mut usize, ok: &mut bool) -> i32 {
    read(payload, at, ok, Reader::i32)
}

fn read_i64(payload: &[u8], at: &mut usize, ok: &mut bool) -> i64 {
    read(payload, at, ok, Reader::i64)
}

fn read_f64(payload: &[u8], at: &mut usize, ok: &mut bool) -> f64 {
    read(payload, at, ok, Reader::f64)
}

fn read_view(payload: &[u8], at: &mut usize, ok: &mut bool, length: &mut usize) -> usize {
    let (offset, size) = read(payload, at, ok, |reader| {
        let field = reader.bytes();
        match field.len() {
            0 => (0, 0),
            length => (reader.position().saturating_sub(length), length),
        }
    });
    *length = size;
    offset
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_put_into_slots_read_back_in_place() {
        let mut payload = vec![0; i32_len() + bytes_len(3) + f64_len()];
        let (number, rest) = payload.split_at_mut(i32_len());
        let (text, wide) = rest.split_at_mut(bytes_len(3));
        assert!(put_i32(number, -7));
        assert!(put_bytes(text, b"abc"));
        assert!(put_f64(wide, 1.5));
        let (mut at, mut ok) = (0, true);
        assert_eq!(read_i32(&payload, &mut at, &mut ok), -7);
        let mut length = 0;
        let offset = read_view(&payload, &mut at, &mut ok, &mut length);
        assert_eq!((offset, length), (8, 3));
        assert_eq!(read_f64(&payload, &mut at, &mut ok), 1.5);
        assert!(ok);
        assert_eq!(at, payload.len());
        assert_eq!(read_u8(&payload, &mut at, &mut ok), 0);
        assert!(!ok);
    }

    #[test]
    fn a_failed_view_is_empty_at_the_start() {
        let payload = [3, 0, 0, 0, b'a', b'b', b'c'];
        let (mut at, mut ok) = (4, false);
        let mut length = 9;
        assert_eq!(read_view(&payload, &mut at, &mut ok, &mut length), 0);
        assert_eq!((length, at, ok), (0, 4, false));
        let (mut at, mut ok) = (0, true);
        let mut length = 9;
        assert_eq!(read_view(&payload[..5], &mut at, &mut ok, &mut length), 0);
        assert_eq!((length, ok), (0, false));
    }

    #[test]
    fn a_wrong_slot_writes_nothing() {
        let mut slot = [0xaa; 3];
        assert!(!put_i32(&mut slot, 1));
        assert!(!put_bytes(&mut slot, b"abc"));
        assert_eq!(slot, [0xaa; 3]);
    }

    #[test]
    fn a_position_from_cpp_past_the_end_fails_without_reading() {
        let payload = [1, 2, 3, 4];
        for start in [5, usize::MAX - 1, usize::MAX] {
            let (mut at, mut ok) = (start, true);
            assert_eq!(read_i32(&payload, &mut at, &mut ok), 0);
            assert!(!ok);
            assert_eq!(at, start);
            let mut length = 7;
            assert_eq!(read_view(&payload, &mut at, &mut ok, &mut length), 0);
            assert_eq!(length, 0);
        }
    }
}
