use std::collections::HashMap;
use std::sync::Arc;

use gpui::{AssetSource, DevicePixels, Hsla, Rgba, Size, px, size};
use gpui_component::ThemeMode;
use hikari_theme::{
    BuiltinTheme, Colour, HikariAssets, IconBridge, IconColours, IconManifest, PluginIconTheme,
    ThemePicks, builtin_resolved, bundled_icon_svg, device_icon_size, device_pixel_size,
    plugin_icon_role, to_gpui_component_colors, to_gpui_component_mode, to_semantic_tokens,
};

#[test]
fn colour_conversions_preserve_channels_and_alpha() {
    let translucent = Colour::from_rgba(0xE4, 0xE7, 0xEB, 0x0F);
    let rgba: Rgba = translucent.into();
    assert!((rgba.r - 0xE4 as f32 / 255.0).abs() < 1e-5);
    assert!((rgba.g - 0xE7 as f32 / 255.0).abs() < 1e-5);
    assert!((rgba.b - 0xEB as f32 / 255.0).abs() < 1e-5);
    assert!((rgba.a - 0x0F as f32 / 255.0).abs() < 1e-5);

    let hsla: Hsla = translucent.into();
    assert!((hsla.a - rgba.a).abs() < 1e-5);
}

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

// parity: IconTests::manifestAccountsForTheSet
#[test]
fn asset_source_serves_all_bundled_icons_themes_and_component_icons() {
    let assets = HikariAssets;

    let manifest_bytes = assets
        .load("hikari/icons/manifest.json")
        .unwrap()
        .expect("bundled icon manifest");
    assert!(!manifest_bytes.is_empty());

    let manifest = IconManifest::global();
    assert!(manifest.roles().len() >= 500);
    assert!(manifest.exists("open-subtitles"));
    assert!(manifest.mirrors("undo"));
    assert!(!manifest.mirrors("save"));
    assert_eq!(manifest.label("save"), Some("Save"));

    for role in manifest.roles() {
        let direct = bundled_icon_svg(role).expect("role svg in table");
        let loaded = assets
            .load(&format!("hikari/icons/{role}.svg"))
            .unwrap()
            .expect("role svg via AssetSource");
        assert_eq!(&*loaded, direct);
        assert!(loaded.windows(4).any(|w| w == b"<svg"));
    }

    for builtin in BuiltinTheme::ALL {
        let theme_bytes = assets
            .load(&format!("themes/{}.json", builtin.id()))
            .unwrap()
            .expect("bundled theme json");
        assert!(theme_bytes.windows(7).any(|w| w == b"\"roles\""));
    }

    assert!(assets.load("icons/close.svg").unwrap().is_some());
    assert!(assets.load("icons/chevron-down.svg").unwrap().is_some());
    assert!(assets.load("icons/check.svg").unwrap().is_some());
    assert!(assets.load("does/not/exist.svg").unwrap().is_none());
    assert!(assets.load("").unwrap().is_none());

    let listed_icons = assets.list("hikari/icons/").unwrap();
    assert_eq!(listed_icons.len(), manifest.roles().len() + 1);
    let listed_themes = assets.list("themes/").unwrap();
    assert_eq!(listed_themes.len(), BuiltinTheme::ALL.len());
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

// parity: IconTests::aPluginIconThemeReplacesTheRolesItCoversUntilItGoes, IconTests::mirroredIconsPaintFlipped
#[test]
fn icon_bridge_swaps_to_bgra_mirrors_and_supports_plugin_themes() {
    let bridge = IconBridge::with_default_budget();
    let red_left_svg = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8"><rect x="0" y="0" width="4" height="8" fill="currentColor"/></svg>"#.to_vec();

    let own_role = plugin_icon_role("demo.plugin", "own:badge");
    assert_eq!(own_role, "plugin:demo.plugin:badge");
    assert_eq!(plugin_icon_role("demo.plugin", "save"), "save");

    bridge.set_own_icons(HashMap::from([(own_role.clone(), red_left_svg.clone())]));
    let gen_after_own = bridge.generation();
    assert!(gen_after_own >= 1);

    let red = Colour::from_rgb(0xFF, 0x00, 0x00);
    let accent = Colour::from_rgb(0x00, 0xFF, 0x00);
    let normal = bridge
        .render_image(&own_role, 8.0, 8.0, 1.0, red, accent, false)
        .expect("own icon normal");
    let px_normal = normal.as_bytes(0).unwrap();
    assert_eq!(px_normal[0], 0);
    assert_eq!(px_normal[1], 0);
    assert!(px_normal[2] > 240);
    assert!(px_normal[3] > 240);
    assert_eq!(px_normal[7 * 4 + 3], 0);

    let mirrored = bridge
        .render_image(&own_role, 8.0, 8.0, 1.0, red, accent, true)
        .expect("own icon mirrored");
    let px_mirrored = mirrored.as_bytes(0).unwrap();
    assert_eq!(px_mirrored[3], 0);
    assert!(px_mirrored[7 * 4 + 2] > 240);
    assert!(px_mirrored[7 * 4 + 3] > 240);

    let plugin_theme = PluginIconTheme {
        id: "plugin:demo.plugin/custom".to_string(),
        title: "Custom".to_string(),
        plugin: "Demo".to_string(),
        icons: HashMap::from([("save".to_string(), red_left_svg)]),
    };
    bridge.install_plugin_theme(plugin_theme);
    bridge.set_preview_icon_theme(Some("plugin:demo.plugin/custom"));
    let previewed = bridge
        .render_image("save", 8.0, 8.0, 1.0, red, accent, false)
        .expect("previewed plugin icon");
    assert_eq!(
        previewed.size(0),
        Size::new(DevicePixels(8), DevicePixels(8))
    );
    assert!(previewed.as_bytes(0).unwrap()[2] > 240);

    bridge.set_preview_icon_theme(None);
    bridge.uninstall_plugin_theme("plugin:demo.plugin/custom");
    let restored = bridge
        .render_image("save", 8.0, 8.0, 1.0, red, accent, false)
        .expect("built-in save icon restored");
    assert_ne!(previewed.as_bytes(0), restored.as_bytes(0));
}
