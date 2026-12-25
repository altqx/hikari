use std::borrow::Cow;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use gpui::{App, BorrowAppContext as _, Global};

/// Static font payload embedded in the binary or a panel crate.
#[derive(Debug, Clone, Copy)]
pub struct BundledFont {
    pub id: &'static str,
    pub bytes: &'static [u8],
}

const BUNDLED_UI_FONTS: [BundledFont; 12] = [
    BundledFont {
        id: "noto-sans-regular",
        bytes: include_bytes!("../../../assets/fonts/noto/NotoSans-Regular.ttf"),
    },
    BundledFont {
        id: "noto-sans-medium",
        bytes: include_bytes!("../../../assets/fonts/noto/NotoSans-Medium.ttf"),
    },
    BundledFont {
        id: "noto-sans-semibold",
        bytes: include_bytes!("../../../assets/fonts/noto/NotoSans-SemiBold.ttf"),
    },
    BundledFont {
        id: "noto-sans-bold",
        bytes: include_bytes!("../../../assets/fonts/noto/NotoSans-Bold.ttf"),
    },
    BundledFont {
        id: "noto-sans-italic",
        bytes: include_bytes!("../../../assets/fonts/noto/NotoSans-Italic.ttf"),
    },
    BundledFont {
        id: "noto-sans-bold-italic",
        bytes: include_bytes!("../../../assets/fonts/noto/NotoSans-BoldItalic.ttf"),
    },
    BundledFont {
        id: "noto-sans-mono-regular",
        bytes: include_bytes!("../../../assets/fonts/noto/NotoSansMono-Regular.ttf"),
    },
    BundledFont {
        id: "noto-sans-mono-bold",
        bytes: include_bytes!("../../../assets/fonts/noto/NotoSansMono-Bold.ttf"),
    },
    BundledFont {
        id: "noto-sans-thai-looped-regular",
        bytes: include_bytes!("../../../assets/fonts/noto/NotoSansThaiLooped-Regular.ttf"),
    },
    BundledFont {
        id: "noto-sans-thai-looped-medium",
        bytes: include_bytes!("../../../assets/fonts/noto/NotoSansThaiLooped-Medium.ttf"),
    },
    BundledFont {
        id: "noto-sans-thai-looped-semibold",
        bytes: include_bytes!("../../../assets/fonts/noto/NotoSansThaiLooped-SemiBold.ttf"),
    },
    BundledFont {
        id: "noto-sans-thai-looped-bold",
        bytes: include_bytes!("../../../assets/fonts/noto/NotoSansThaiLooped-Bold.ttf"),
    },
];

pub(crate) fn register_bundled_ui_fonts(cx: &mut App) {
    cx.update_default_global::<FontRegistry, _>(|registry, cx| {
        registry.register_bundled(&BUNDLED_UI_FONTS, cx);
    });
    cx.text_system()
        .set_default_fallbacks(Some(hikari_theme::UiFont::default_fallbacks()));
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontLoadFailure {
    pub id: String,
    pub message: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FontLoadReport {
    pub loaded: usize,
    pub skipped: usize,
    pub failures: Vec<FontLoadFailure>,
}

/// Tracks bundled and on-disk fonts registered with GPUI's [`gpui::TextSystem`].
#[derive(Debug, Default)]
pub struct FontRegistry {
    registered_ids: HashSet<String>,
    ui_family: Option<String>,
    mono_family: Option<String>,
}

impl Global for FontRegistry {}

impl FontRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn ui_family(&self) -> Option<&str> {
        self.ui_family.as_deref()
    }

    pub fn set_ui_family(&mut self, family: Option<String>) {
        self.ui_family = family.filter(|s| !s.trim().is_empty());
    }

    pub fn mono_family(&self) -> Option<&str> {
        self.mono_family.as_deref()
    }

    pub fn set_mono_family(&mut self, family: Option<String>) {
        self.mono_family = family.filter(|s| !s.trim().is_empty());
    }

    pub fn is_registered(&self, id: &str) -> bool {
        self.registered_ids.contains(id)
    }

    pub fn registered_count(&self) -> usize {
        self.registered_ids.len()
    }

    /// Registers static bundled font bytes into GPUI's text system once per unique ID.
    pub fn register_bundled(&mut self, fonts: &[BundledFont], cx: &App) -> FontLoadReport {
        let mut report = FontLoadReport::default();
        let mut pending: Vec<(&str, Cow<'static, [u8]>)> = Vec::new();
        for font in fonts {
            if self.registered_ids.contains(font.id) {
                report.skipped += 1;
                continue;
            }
            pending.push((font.id, Cow::Borrowed(font.bytes)));
        }
        if pending.is_empty() {
            return report;
        }
        let payloads: Vec<Cow<'static, [u8]>> = pending.iter().map(|(_, b)| b.clone()).collect();
        match cx.text_system().add_fonts(payloads) {
            Ok(()) => {
                for (id, _) in pending {
                    self.registered_ids.insert(id.to_owned());
                    report.loaded += 1;
                }
            }
            Err(_) => {
                for (id, bytes) in pending {
                    match cx.text_system().add_fonts(vec![bytes]) {
                        Ok(()) => {
                            self.registered_ids.insert(id.to_owned());
                            report.loaded += 1;
                        }
                        Err(err) => {
                            report.failures.push(FontLoadFailure {
                                id: id.to_owned(),
                                message: err.to_string(),
                            });
                        }
                    }
                }
            }
        }
        report
    }

    /// Loads `.ttf`, `.otf`, and `.ttc` files from `dir` into GPUI's text system.
    pub fn register_directory(&mut self, dir: &Path, cx: &App) -> FontLoadReport {
        let mut report = FontLoadReport::default();
        let mut paths = collect_font_files(dir);
        paths.sort();
        for path in paths {
            let key = path.to_string_lossy().into_owned();
            if self.registered_ids.contains(&key) {
                report.skipped += 1;
                continue;
            }
            let bytes = match fs::read(&path) {
                Ok(b) => b,
                Err(err) => {
                    report.failures.push(FontLoadFailure {
                        id: key,
                        message: err.to_string(),
                    });
                    continue;
                }
            };
            match cx.text_system().add_fonts(vec![Cow::Owned(bytes)]) {
                Ok(()) => {
                    self.registered_ids.insert(key);
                    report.loaded += 1;
                }
                Err(err) => {
                    report.failures.push(FontLoadFailure {
                        id: key,
                        message: err.to_string(),
                    });
                }
            }
        }
        report
    }
}

pub fn collect_font_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() && is_supported_font_path(&path) {
            out.push(path);
        }
    }
    out
}

pub fn is_supported_font_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            ext.eq_ignore_ascii_case("ttf")
                || ext.eq_ignore_ascii_case("otf")
                || ext.eq_ignore_ascii_case("ttc")
        })
}
