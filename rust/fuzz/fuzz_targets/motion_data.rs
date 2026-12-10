#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|input: &[u8]| {
    let Some(track) = hikari_motion_data::parse(input) else {
        return;
    };
    let written = hikari_motion_data::write(&track);
    let again = hikari_motion_data::parse(&written).expect("what the writer writes reads back");
    assert_eq!(
        (again.x.len(), again.width, again.height),
        (track.x.len(), track.width, track.height)
    );
    assert_eq!(hikari_motion_data::write(&again), written);
});
