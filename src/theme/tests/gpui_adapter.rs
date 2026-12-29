use std::sync::Arc;

use gpui::{DevicePixels, size};
use hikari_theme::{
    BuiltinTheme, IconBridge, IconManifest, ResolvedTheme, ThemePicks, builtin_resolved,
    bundled_icon_svg, device_icon_size, device_pixel_size,
};

#[test]
fn dpr_sizing_and_icon_bridge_cache_tint_and_mirror() {
    assert_eq!(device_icon_size(16.0, 1.0), 16);
    assert_eq!(device_icon_size(16.0, 1.25), 20);
    assert_eq!(device_icon_size(16.0, 1.5), 24);
    assert_eq!(device_icon_size(16.0, 2.0), 32);
    assert_eq!(device_icon_size(0.0, 2.0), 0);
    assert_eq!(device_pixel_size(16.0, 24.0, 2.0), (32, 48));

    let bridge = IconBridge::with_default_budget();
    let dark = builtin_resolved(BuiltinTheme::Dark, &ThemePicks::default());
    let light = builtin_resolved(BuiltinTheme::Light, &ThemePicks::default());
    let render = |bridge: &IconBridge, role: &str, scale: f32, theme: &ResolvedTheme| {
        bridge
            .render_image(
                role,
                16.0,
                16.0,
                scale,
                theme.roles.text(),
                theme.roles.accent(),
                false,
            )
            .expect(role)
    };

    let img_1x = render(&bridge, "open-subtitles", 1.0, &dark);
    assert_eq!(img_1x.size(0), size(DevicePixels(16), DevicePixels(16)));
    assert!(img_1x.as_bytes(0).unwrap().iter().any(|&b| b != 0));

    let img_1x_hit = render(&bridge, "open-subtitles", 1.0, &dark);
    assert!(Arc::ptr_eq(&img_1x, &img_1x_hit));
    let stats_after_hit = bridge.stats();
    assert_eq!(stats_after_hit.hits, 1);
    assert_eq!(stats_after_hit.misses, 1);
    assert_eq!(stats_after_hit.renders, 1);
    assert_eq!(stats_after_hit.entries, 1);
    assert_eq!(stats_after_hit.bytes, 16 * 16 * 4);

    let img_2x = render(&bridge, "open-subtitles", 2.0, &dark);
    assert_eq!(img_2x.size(0), size(DevicePixels(32), DevicePixels(32)));
    assert_ne!(img_1x.id, img_2x.id);

    let img_light = render(&bridge, "open-subtitles", 1.0, &light);
    assert_ne!(img_1x.as_bytes(0), img_light.as_bytes(0));

    let small = IconBridge::new(16 * 16 * 4 * 2);
    let a = render(&small, "save", 1.0, &dark);
    let _b = render(&small, "undo", 1.0, &dark);
    let a_hit = render(&small, "save", 1.0, &dark);
    assert!(Arc::ptr_eq(&a, &a_hit));
    let _c = render(&small, "redo", 1.0, &dark);
    let small_stats = small.stats();
    assert_eq!(small_stats.hits, 1);
    assert_eq!(small_stats.misses, 3);
    assert_eq!(small_stats.renders, 3);
    assert_eq!(small_stats.evictions, 1);
    assert_eq!(small_stats.entries, 2);
    assert_eq!(small_stats.bytes, 16 * 16 * 4 * 2);
    let a_still_cached = render(&small, "save", 1.0, &dark);
    assert!(Arc::ptr_eq(&a, &a_still_cached));
    assert_eq!(small.stats().hits, 2);
}

#[test]
fn large_icons_use_their_32_px_drawing_at_any_display_scale() {
    let manifest = IconManifest::global();
    let large: Vec<&String> = manifest
        .roles()
        .iter()
        .filter(|role| manifest.drawing(role, 24.0) != role.as_str())
        .collect();
    assert_eq!(large.len(), 22);
    for role in large {
        let svg = bundled_icon_svg(manifest.drawing(role, 24.0)).expect(role);
        let svg = std::str::from_utf8(svg).unwrap();
        assert!(svg.contains("viewBox=\"0 0 32 32\""), "{role}");
        assert_eq!(manifest.drawing(role, 23.0), role);
    }
    assert_eq!(manifest.drawing("undo", 32.0), "undo");

    let bridge = IconBridge::with_default_budget();
    let theme = builtin_resolved(BuiltinTheme::Dark, &ThemePicks::default());
    let render = |side: f32, scale: f32| {
        bridge
            .render_image(
                "styles",
                side,
                side,
                scale,
                theme.roles.text(),
                theme.roles.accent(),
                false,
            )
            .unwrap()
    };
    let (small_at_200, large_at_100) = (render(16.0, 2.0), render(32.0, 1.0));
    assert_eq!(small_at_200.size(0), large_at_100.size(0));
    assert_ne!(small_at_200.as_bytes(0), large_at_100.as_bytes(0));
}
