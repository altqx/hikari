#![no_main]

use hikari_settings::{SettingType, SettingValue, convert, parse_integer};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|bytes: &[u8]| {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return;
    };
    if let Some(n) = parse_integer(text) {
        assert_eq!(parse_integer(&n.to_string()), Some(n));
    }
    let single = SettingValue::Text(text.to_owned());
    let list = SettingValue::List(text.split(',').map(str::to_owned).collect());
    for to in [
        SettingType::Bool,
        SettingType::Int,
        SettingType::String,
        SettingType::StringList,
    ] {
        for from in [&single, &list] {
            let once = convert(from, to);
            assert_eq!(convert(&once, to), once);
        }
    }
});
