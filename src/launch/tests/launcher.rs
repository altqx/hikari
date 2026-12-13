#![forbid(unsafe_code)]

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use hikari_launch::{
    ArtVariant, DARK_LOOK, LIGHT_LOOK, Look, ThemeType, art_for, format_startup_look, parse_look,
    starts_window, write_startup_look_if_changed,
};

fn parse_hex_rgb(hex: &str) -> u32 {
    let stripped = hex.strip_prefix('#').expect("hex colour starts with #");
    u32::from_str_radix(stripped, 16).expect("valid 6-digit hex colour")
}

fn look_from_theme_asset(file_name: &str) -> Look {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("src dir")
        .parent()
        .expect("repo root")
        .join("assets")
        .join("themes")
        .join(file_name);
    let raw = fs::read_to_string(&root).expect("read theme asset");
    let json: serde_json::Value = serde_json::from_str(&raw).expect("parse theme json");
    let roles = json.get("roles").expect("theme roles");
    let background = parse_hex_rgb(roles["background"].as_str().expect("background"));
    let text = parse_hex_rgb(roles["text"].as_str().expect("text"));
    let muted = parse_hex_rgb(roles["muted"].as_str().expect("muted"));
    let theme_type =
        ThemeType::parse(json["type"].as_str().expect("type")).expect("known theme type");
    let formatted = format_startup_look(background, text, muted, theme_type);
    parse_look(&formatted).expect("round-trip startup look")
}

// parity: LauncherTests::firstStartLooksMatchTheDefaultThemes
#[test]
fn first_start_looks_match_the_default_themes() {
    let dark = look_from_theme_asset("dark.json");
    let light = look_from_theme_asset("light.json");
    let hc_dark = look_from_theme_asset("highContrastBlack.json");
    let hc_light = look_from_theme_asset("highContrastWhite.json");

    assert_eq!(dark, DARK_LOOK);
    assert_eq!(light, LIGHT_LOOK);
    assert_eq!(art_for(&dark), Some(ArtVariant::Dark));
    assert_eq!(art_for(&light), Some(ArtVariant::Light));
    assert_eq!(hc_dark.theme_type, Some(ThemeType::HighContrastDark));
    assert_eq!(hc_light.theme_type, Some(ThemeType::HighContrastLight));
    assert_eq!(art_for(&hc_dark), None);
    assert_eq!(art_for(&hc_light), None);
}

// parity: LauncherTests::artFollowsThemeTypeAndFallsBackToLuminance
#[test]
fn art_follows_theme_type_and_falls_back_to_luminance() {
    let beta5_dark = parse_look("#171B20 #E8EDF2 #A5B1BD").expect("beta5 dark");
    assert_eq!(beta5_dark.theme_type, None);
    assert_eq!(art_for(&beta5_dark), Some(ArtVariant::Dark));

    let old_light = parse_look("#E5E9EC #1E2329 #56616C").expect("old light");
    assert_eq!(old_light.theme_type, None);
    assert_eq!(art_for(&old_light), Some(ArtVariant::Light));

    let plugin_dark = parse_look("#221828 #E8E0F0 #9E92AB dark\n").expect("plugin dark");
    assert_eq!(plugin_dark.theme_type, Some(ThemeType::Dark));
    assert_eq!(art_for(&plugin_dark), Some(ArtVariant::Dark));

    let plugin_light = parse_look("#F4EFE6 #201D18 #6B6256 light\n").expect("plugin light");
    assert_eq!(plugin_light.theme_type, Some(ThemeType::Light));
    assert_eq!(art_for(&plugin_light), Some(ArtVariant::Light));

    let hc_dark = parse_look("#181B20 #FFFFFF #CCCCCC highContrastDark\n").expect("hc dark");
    assert_eq!(hc_dark.theme_type, Some(ThemeType::HighContrastDark));
    assert_eq!(art_for(&hc_dark), None);

    let hc_light = parse_look("#EEF0F3 #000000 #333333 highContrastLight\n").expect("hc light");
    assert_eq!(hc_light.theme_type, Some(ThemeType::HighContrastLight));
    assert_eq!(art_for(&hc_light), None);
}

// parity: LauncherTests::aDamagedLookIsRefused
#[test]
fn a_damaged_look_is_refused() {
    assert!(parse_look("").is_none());
    assert!(parse_look("#171b20 #e8edf2").is_none());
    assert!(parse_look("#171b20 #e8edf2 #a5b1bg").is_none());
    assert!(parse_look("171b20 #e8edf2 #a5b1bd").is_none());
    assert!(parse_look("#171B20 #e8edf2\r\n#a5b1bd\n").is_some());
}

// parity: LauncherTests::onlyWindowStartsShowTheSplash
#[test]
fn only_window_starts_show_the_splash() {
    assert!(starts_window::<&str>(&[]));
    assert!(starts_window(&["a.ass", "b.mkv"]));
    assert!(starts_window(&["--hikari-health=x", "a.ass"]));
    assert!(starts_window(&["a.ass", "--hikari-apply-update"]));
    assert!(!starts_window(&["--version"]));
    assert!(!starts_window(&["--export-docs", "out"]));
    assert!(!starts_window(&["--export-docs=out"]));
    assert!(!starts_window(&[
        "--test-plugin",
        "my-plugin",
        "tests.jsonl"
    ]));
    assert!(!starts_window(&[
        "--hikari-apply-update",
        "1.0.0",
        "setup.exe",
        "42",
        "1"
    ]));
}

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        static NEXT_ID: AtomicU64 = AtomicU64::new(0);
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("hikari-launch-{tag}-{}-{id}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[test]
fn write_startup_look_creates_skips_unchanged_overwrites_and_cleans_up_temp() {
    let dir = TempDir::new("startup-look");
    let look_path = dir.path.join("nested").join("startup-look.txt");
    let dark = format_startup_look(
        DARK_LOOK.background,
        DARK_LOOK.text,
        DARK_LOOK.muted,
        ThemeType::Dark,
    );
    let light = format_startup_look(
        LIGHT_LOOK.background,
        LIGHT_LOOK.text,
        LIGHT_LOOK.muted,
        ThemeType::Light,
    );

    assert!(write_startup_look_if_changed(&look_path, &dark).expect("first write"));
    assert_eq!(fs::read_to_string(&look_path).expect("read dark"), dark);

    assert!(!write_startup_look_if_changed(&look_path, &dark).expect("unchanged write"));

    assert!(write_startup_look_if_changed(&look_path, &light).expect("overwrite write"));
    assert_eq!(fs::read_to_string(&look_path).expect("read light"), light);

    let entries: Vec<_> = fs::read_dir(look_path.parent().expect("parent"))
        .expect("read nested dir")
        .map(|e| e.expect("dir entry").file_name())
        .collect();
    assert_eq!(entries, vec![std::ffi::OsString::from("startup-look.txt")]);

    let dir_target = dir.path.join("occupied.txt");
    fs::create_dir(&dir_target).expect("create blocking directory");
    assert!(write_startup_look_if_changed(&dir_target, &dark).is_err());

    let mut tmp_os = dir_target.as_os_str().to_os_string();
    tmp_os.push(format!(".tmp.{}", std::process::id()));
    assert!(!PathBuf::from(tmp_os).exists());
}
