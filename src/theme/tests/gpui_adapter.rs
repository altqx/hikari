use std::sync::Arc;

use gpui::{DevicePixels, px, size};
use gpui_component::ThemeMode;
use hikari_theme::{
    BuiltinTheme, IconBridge, IconColours, IconManifest, ThemePicks, builtin_resolved,
    bundled_icon_svg, device_icon_size, device_pixel_size, to_gpui_component_colors,
    to_gpui_component_mode, to_semantic_tokens,
};

#[test]
fn all_four_builtin_themes_map_to_gpui_component_and_semantic_tokens() {
    let picks = ThemePicks::default();
    for builtin in BuiltinTheme::ALL {
        let resolved = builtin_resolved(builtin, &picks);
        let mode = to_gpui_component_mode(resolved.theme_type);
        assert_eq!(mode == ThemeMode::Dark, resolved.theme_type.is_dark());

        let colors = to_gpui_component_colors(&resolved);
        assert_eq!(colors.background, resolved.roles.background().to_hsla());
        assert_eq!(colors.foreground, resolved.roles.text().to_hsla());
        assert_eq!(colors.border, resolved.roles.line().to_hsla());
        assert_eq!(colors.primary, resolved.roles.accent().to_hsla());
        assert_eq!(
            colors.primary_foreground,
            resolved.roles.on_accent().to_hsla()
        );
        assert_eq!(colors.selection, resolved.roles.select().to_hsla());
        assert_eq!(colors.ring, resolved.roles.focus().to_hsla());
        assert_eq!(colors.danger, resolved.roles.danger().to_hsla());
        assert_eq!(colors.warning, resolved.roles.warning().to_hsla());
        assert_eq!(colors.success, resolved.roles.success().to_hsla());
        assert_eq!(colors.tab_active, resolved.roles.panel().to_hsla());
        assert_eq!(colors.list, resolved.roles.field().to_hsla());
        assert_eq!(colors.table_row_border, resolved.roles.line().to_hsla());
        assert_eq!(colors.drag_border, resolved.roles.accent().to_hsla());

        let semantic = to_semantic_tokens(&resolved);
        assert_eq!(
            semantic.colors.background,
            resolved.roles.background().to_hsla()
        );
        assert_eq!(semantic.colors.primary, resolved.roles.accent().to_hsla());
        assert_eq!(semantic.radius.md, px(4.0));
        assert_eq!(semantic.radius.lg, px(6.0));
        assert_eq!(semantic.spacing.xs, px(4.0));
        assert_eq!(semantic.spacing.xl, px(24.0));

        if resolved.theme_type.is_high_contrast() {
            assert_eq!(colors.drop_target, resolved.roles.select().to_hsla());
            assert!(semantic.shadow.sm.is_empty());
            assert!(semantic.shadow.md.is_empty());
            assert!(semantic.shadow.lg.is_empty());
        } else {
            assert!(!semantic.shadow.sm.is_empty());
            assert!(!semantic.shadow.md.is_empty());
        }

        let icon_colours = IconColours::from_theme(&resolved);
        assert_eq!(icon_colours.normal, resolved.roles.text());
        assert_eq!(icon_colours.accent, resolved.roles.accent());
        assert_eq!(icon_colours.disabled, resolved.roles.disabled());
    }
}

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

    let img_1x = bridge
        .render_image(
            "open-subtitles",
            16.0,
            16.0,
            1.0,
            dark.roles.text(),
            dark.roles.accent(),
            false,
        )
        .expect("1x open-subtitles");
    assert_eq!(img_1x.size(0), size(DevicePixels(16), DevicePixels(16)));
    assert!(img_1x.as_bytes(0).unwrap().iter().any(|&b| b != 0));

    let img_1x_hit = bridge
        .render_image(
            "open-subtitles",
            16.0,
            16.0,
            1.0,
            dark.roles.text(),
            dark.roles.accent(),
            false,
        )
        .expect("cached 1x open-subtitles");
    assert!(Arc::ptr_eq(&img_1x, &img_1x_hit));
    let stats_after_hit = bridge.stats();
    assert_eq!(stats_after_hit.hits, 1);
    assert_eq!(stats_after_hit.misses, 1);
    assert_eq!(stats_after_hit.renders, 1);
    assert_eq!(stats_after_hit.entries, 1);
    assert_eq!(stats_after_hit.bytes, 16 * 16 * 4);

    let img_2x = bridge
        .render_image(
            "open-subtitles",
            16.0,
            16.0,
            2.0,
            dark.roles.text(),
            dark.roles.accent(),
            false,
        )
        .expect("2x open-subtitles");
    assert_eq!(img_2x.size(0), size(DevicePixels(32), DevicePixels(32)));
    assert_ne!(img_1x.id, img_2x.id);

    let img_light = bridge
        .render_image(
            "open-subtitles",
            16.0,
            16.0,
            1.0,
            light.roles.text(),
            light.roles.accent(),
            false,
        )
        .expect("light 1x open-subtitles");
    assert_ne!(img_1x.as_bytes(0), img_light.as_bytes(0));

    let small = IconBridge::new(16 * 16 * 4 * 2);
    let a = small
        .render_image(
            "save",
            16.0,
            16.0,
            1.0,
            dark.roles.text(),
            dark.roles.accent(),
            false,
        )
        .expect("a");
    let _b = small
        .render_image(
            "undo",
            16.0,
            16.0,
            1.0,
            dark.roles.text(),
            dark.roles.accent(),
            false,
        )
        .expect("b");
    let a_hit = small
        .render_image(
            "save",
            16.0,
            16.0,
            1.0,
            dark.roles.text(),
            dark.roles.accent(),
            false,
        )
        .expect("a promoted to MRU");
    assert!(Arc::ptr_eq(&a, &a_hit));
    let _c = small
        .render_image(
            "redo",
            16.0,
            16.0,
            1.0,
            dark.roles.text(),
            dark.roles.accent(),
            false,
        )
        .expect("c evicts b");
    let small_stats = small.stats();
    assert_eq!(small_stats.hits, 1);
    assert_eq!(small_stats.misses, 3);
    assert_eq!(small_stats.renders, 3);
    assert_eq!(small_stats.evictions, 1);
    assert_eq!(small_stats.entries, 2);
    assert_eq!(small_stats.bytes, 16 * 16 * 4 * 2);
    let a_still_cached = small
        .render_image(
            "save",
            16.0,
            16.0,
            1.0,
            dark.roles.text(),
            dark.roles.accent(),
            false,
        )
        .expect("a survived eviction of b");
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
