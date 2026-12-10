#![no_main]

use hikari_icon_cache::{Rgb, rasterize_svg, tint_svg};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if data.len() < 4 {
        return;
    }
    let width = u16::from(data[0]) * 4 + 1;
    let height = u16::from(data[1]) * 4 + 1;
    let mirrored = (data[2] & 1) != 0;
    let svg = &data[3..];
    let _ = tint_svg(svg, Rgb::from_u32(0x1e2329), Rgb::from_u32(0x145c4c));
    let _ = rasterize_svg(
        svg,
        Rgb::from_u32(0x1e2329),
        Rgb::from_u32(0x145c4c),
        width,
        height,
        mirrored,
    );
});
