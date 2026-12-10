#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|input: &[u8]| {
    let contours = hikari_shape::read_drawing(input, 0.25);
    assert!(
        contours
            .iter()
            .all(|c| c.len() >= 2 && c.iter().all(|p| p.x.is_finite() && p.y.is_finite()))
    );
    assert_eq!(contours, hikari_shape::read_drawing(input, 0.25));
    let written = hikari_shape::write_drawing(&contours, 2);
    let reparsed = hikari_shape::read_drawing(written.as_bytes(), 0.25);
    assert_eq!(reparsed.len(), contours.len());
});
