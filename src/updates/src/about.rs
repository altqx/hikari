/// One third-party component or source attribution row in the Credits dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreditRow {
    pub name: String,
    pub copyright: String,
    pub licence: String,
}

/// One person attribution entry in the Credits dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CreditPerson {
    pub name: &'static str,
    pub role: &'static str,
}

/// Computed horizontal geometry for a two-column credits row at a given dialog width.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CreditColumnMetrics {
    pub row_width: f32,
    pub name_right: f32,
    pub copyright_left: f32,
    pub copyright_width: f32,
}

/// Pure-L0 model for the non-modal About HikariSub dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AboutModel {
    pub version_label: String,
    pub author: String,
    pub licence: String,
    visible: bool,
}

impl AboutModel {
    pub const AUTHOR: &'static str = "Subtitle editor by altqx.";
    pub const LICENCE: &'static str = "HikariSub is free software under the GNU General Public License, version 3. It comes with no warranty.";

    pub fn new(version_label: impl Into<String>) -> Self {
        Self {
            version_label: version_label.into(),
            author: Self::AUTHOR.to_owned(),
            licence: Self::LICENCE.to_owned(),
            visible: false,
        }
    }

    pub fn open(&mut self) {
        self.visible = true;
    }

    pub fn close(&mut self) {
        self.visible = false;
    }

    pub fn visible(&self) -> bool {
        self.visible
    }

    pub const fn non_modal(&self) -> bool {
        true
    }

    pub fn version_text(&self) -> String {
        format!("Version {}", self.version_label)
    }

    pub fn copy_version(&self) -> String {
        self.version_label.clone()
    }

    pub fn all_labels(&self) -> Vec<String> {
        vec![
            "HikariSub".to_owned(),
            self.version_text(),
            self.author.clone(),
            self.licence.clone(),
        ]
    }
}

/// Pure-L0 model for the non-modal Credits dialog, bundled component notices, and column layout geometry.
#[derive(Debug, Clone, PartialEq)]
pub struct CreditsModel {
    visible: bool,
    includes_csri: bool,
    includes_vsfilter: bool,
    default_width: f32,
    minimum_width: f32,
}

impl CreditsModel {
    pub const DEFAULT_WIDTH: f32 = 492.0;
    pub const MINIMUM_WIDTH: f32 = 360.0;
    const ROW_INSET_X: f32 = 10.0;
    const ROW_HORIZONTAL_PADDING: f32 = 24.0;
    const NAME_COLUMN_WIDTH: f32 = 104.0;
    const COLUMN_SPACING: f32 = 10.0;

    pub const fn new(includes_csri: bool, includes_vsfilter: bool) -> Self {
        Self {
            visible: false,
            includes_csri,
            includes_vsfilter,
            default_width: Self::DEFAULT_WIDTH,
            minimum_width: Self::MINIMUM_WIDTH,
        }
    }

    pub fn open(&mut self) {
        self.visible = true;
    }

    pub fn close(&mut self) {
        self.visible = false;
    }

    pub fn visible(&self) -> bool {
        self.visible
    }

    pub const fn non_modal(&self) -> bool {
        true
    }

    pub const fn default_width(&self) -> f32 {
        self.default_width
    }

    pub const fn minimum_width(&self) -> f32 {
        self.minimum_width
    }

    pub const fn development(&self) -> &'static [CreditPerson] {
        &[
            CreditPerson {
                name: "altqx",
                role: "Design and development",
            },
            CreditPerson {
                name: "Jibrill",
                role: "Thai support for automation scripts",
            },
        ]
    }

    pub const fn translation(&self) -> &'static [CreditPerson] {
        &[CreditPerson {
            name: "altqx",
            role: "Korean, Polish, Tamil and Thai",
        }]
    }

    /// Returns all bundled third-party components, including platform-gated CSRI and optional VSFilter.
    pub fn components(&self) -> Vec<CreditRow> {
        let mut rows: Vec<CreditRow> = BUNDLED_COMPONENTS
            .iter()
            .map(|&(name, copyright, licence)| CreditRow {
                name: name.to_owned(),
                copyright: copyright.to_owned(),
                licence: licence.to_owned(),
            })
            .collect();
        if self.includes_csri {
            rows.push(CreditRow {
                name: "CSRI".to_owned(),
                copyright: "David Lamparter".to_owned(),
                licence: "BSD".to_owned(),
            });
        }
        if self.includes_vsfilter {
            rows.push(CreditRow {
                name: "VSFilter".to_owned(),
                copyright: "Gabest and contributors".to_owned(),
                licence: "GPL 2 or later".to_owned(),
            });
        }
        rows
    }

    /// Returns upstream source-code attributions shown in the Sources section.
    pub fn sources(&self) -> Vec<CreditRow> {
        SOURCE_ATTRIBUTIONS
            .iter()
            .map(|&(name, copyright, licence)| CreditRow {
                name: name.to_owned(),
                copyright: copyright.to_owned(),
                licence: licence.to_owned(),
            })
            .collect()
    }

    /// Computes horizontal column boundaries for a credits row at `dialog_width`.
    pub fn column_metrics(&self, dialog_width: f32) -> CreditColumnMetrics {
        let row_width = (dialog_width - Self::ROW_HORIZONTAL_PADDING).max(0.0);
        let name_right = Self::ROW_INSET_X + Self::NAME_COLUMN_WIDTH;
        let copyright_left = name_right + Self::COLUMN_SPACING;
        let copyright_width = (row_width - Self::NAME_COLUMN_WIDTH - Self::COLUMN_SPACING).max(0.0);
        CreditColumnMetrics {
            row_width,
            name_right,
            copyright_left,
            copyright_width,
        }
    }

    /// Returns names of any rows whose wrapped name column would collide with or squeeze out the copyright column.
    pub fn overlapping_names(&self, rows: &[CreditRow], dialog_width: f32) -> Vec<String> {
        let metrics = self.column_metrics(dialog_width);
        let mut bad = Vec::new();
        for row in rows {
            if metrics.name_right > metrics.copyright_left
                || metrics.copyright_width <= 0.0
                || row.name.is_empty()
                || row.copyright.is_empty()
            {
                bad.push(row.name.clone());
            }
        }
        bad
    }
}

const BUNDLED_COMPONENTS: &[(&str, &str, &str)] = &[
    (
        "GPUI",
        "Zed Industries, Inc. and contributors",
        "Apache 2.0",
    ),
    ("FFmpeg", "The FFmpeg developers", "LGPL 2.1 or later"),
    ("dav1d", "VideoLAN and dav1d authors", "BSD 2-Clause"),
    ("FFMS2", "Fredrik Mellbin and contributors", "MIT"),
    ("libass", "libass contributors", "ISC"),
    (
        "FreeType",
        "David Turner, Robert Wilhelm, Werner Lemberg and others",
        "FreeType License",
    ),
    ("FriBidi", "FriBidi contributors", "LGPL 2.1 or later"),
    ("HarfBuzz", "HarfBuzz contributors", "MIT"),
    ("LuaJIT", "Mike Pall", "MIT"),
    ("ICU", "Unicode, Inc. and others", "Unicode License"),
    (
        "Hunspell",
        "László Németh and others",
        "MPL 1.1, GPL 2 or LGPL 2.1",
    ),
    ("SoundTouch", "Olli Parviainen", "LGPL 2.1 or later"),
    (
        "PCRE2",
        "University of Cambridge and others",
        "BSD 3-Clause",
    ),
    ("Harper", "Automattic and Harper contributors", "Apache 2.0"),
    ("YTSubConverter", "arcusmaximus", "MIT"),
    ("BezierToText", "an eer? and Bakura", "No licence stated"),
    ("Clipper2", "Angus Johnson", "Boost Software License 1.0"),
    ("ILL clipper2 wrapper", "Alen and Ruan Dias", "MIT"),
    (
        "en_US Hunspell dictionary",
        "Kevin Atkinson, Geoff Kuenning and others",
        "LGPL and BSD",
    ),
    (
        "sjp.pl Polish dictionary",
        "sjp.pl contributors",
        "GPL 2, LGPL 2.1, MPL 1.1, Apache 2.0 or CC BY 4.0",
    ),
    (
        "th_TH Hunspell dictionary",
        "NECTEC (LEXiTRON) and libthai contributors",
        "LGPL",
    ),
    (
        "hunspell-dict-ko",
        "Changwoo Ryu, hunspell-dict-ko contributors and the National Institute of Korean Language",
        "GPL 3 or later",
    ),
    (
        "ThamiZha! Solthiruthi",
        "Ve. Elanjelian and the ThamiZha! team",
        "MPL 1.1",
    ),
    (
        "Sprite Fright",
        "Blender Foundation | studio.blender.org",
        "CC BY 4.0",
    ),
];

const SOURCE_ATTRIBUTIONS: &[(&str, &str, &str)] = &[
    ("Aegisub", "Aegisub contributors", "BSD 3-Clause and ISC"),
    (
        "Aegisub, arch1t3cht's fork",
        "arch1t3cht and Aegisub contributors",
        "BSD 3-Clause and ISC",
    ),
    (
        "Align to video, from arch1t3cht's fork",
        "2019 Charlie Jiang",
        "BSD 3-Clause",
    ),
    ("arch1t3cht's Aegisub scripts", "arch1t3cht", "MIT"),
    ("karaOK", "logarithm", "BSD 3-Clause"),
    (
        "ln.kara, from karaOK",
        "logarithm and petzku",
        "No licence stated",
    ),
];
