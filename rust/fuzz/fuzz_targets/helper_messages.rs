#![no_main]

use hikari_helper_messages::{Reader, Writer};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|input: &[u8]| {
    let Some((&script, rest)) = input.split_first() else {
        return;
    };
    let Some((&resume, payload)) = rest.split_first() else {
        return;
    };
    resumed_anywhere(script, resume, payload);
    let mut reader = Reader::new(payload);
    let mut rewritten = Writer::new();
    for step in 0..16_u32 {
        let was_ok = reader.ok();
        match u32::from(script)
            .wrapping_mul(2_654_435_761)
            .rotate_left(step * 3)
            % 6
        {
            0 => {
                let value = reader.u8();
                if reader.ok() {
                    rewritten.u8(value);
                } else {
                    assert_eq!(value, 0);
                }
            }
            1 => {
                let value = reader.i32();
                if reader.ok() {
                    rewritten.i32(value);
                } else {
                    assert_eq!(value, 0);
                }
            }
            2 => {
                let value = reader.i64();
                if reader.ok() {
                    rewritten.i64(value);
                } else {
                    assert_eq!(value, 0);
                }
            }
            3 => {
                let value = reader.f64();
                if reader.ok() {
                    rewritten.f64(value);
                } else {
                    assert_eq!(value.to_bits(), 0);
                }
            }
            _ => {
                let value = reader.bytes();
                if reader.ok() {
                    rewritten.bytes(value);
                } else {
                    assert!(value.is_empty());
                }
            }
        }
        assert!(was_ok || !reader.ok(), "a failed reader recovered");
    }
    assert!(payload.starts_with(rewritten.as_slice()));
    if reader.ok() && reader.at_end() {
        assert_eq!(rewritten.as_slice(), payload);
    }
});

fn resumed_anywhere(script: u8, resume: u8, payload: &[u8]) {
    let at = match resume >> 6 {
        0 => usize::from(resume & 0x3f),
        1 => payload.len() + usize::from(resume & 0x3f),
        2 => usize::MAX - usize::from(resume & 0x3f),
        _ => payload.len().saturating_sub(usize::from(resume & 0x3f)),
    };
    let ok = script & 1 == 1;
    let mut reader = Reader::resume(payload, at, ok);
    let readable = ok && at <= payload.len();
    for step in 0..8_u32 {
        let before = reader.position();
        let empty = match u32::from(script).rotate_left(step * 5) % 5 {
            0 => reader.u8() == 0,
            1 => reader.i32() == 0,
            2 => reader.i64() == 0,
            3 => reader.f64().to_bits() == 0,
            _ => reader.bytes().is_empty(),
        };
        if !readable {
            assert!(empty && !reader.ok() && reader.position() == before);
        }
        assert!(reader.position() <= payload.len() || reader.position() == at);
    }
}
