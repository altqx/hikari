#![no_main]

use hikari_helper_messages::{Reader, Writer};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|input: &[u8]| {
    let Some((&script, payload)) = input.split_first() else {
        return;
    };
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
