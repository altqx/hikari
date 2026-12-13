#![forbid(unsafe_code)]

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use hikari_launch::{
    DARK_LOOK, LIGHT_LOOK, ThemeType, format_startup_look, write_startup_look_if_changed,
};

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
