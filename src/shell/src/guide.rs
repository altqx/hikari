use std::sync::Arc;

use gpui::Global;

pub const GUIDE_SITE_URL: &str = "https://hikarisub.org";
pub const GUIDE_HOME_PATH: &str = "/en/docs";
pub const GUIDE_HOME_URL: &str = "https://hikarisub.org/en/docs";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GuideSurface {
    Panel,
    Window,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct GuideLink {
    pub kind: GuideSurface,
    pub id: &'static str,
    pub path: &'static str,
}

pub const GUIDE_LINKS: &[GuideLink] = &[
    GuideLink {
        kind: GuideSurface::Panel,
        id: "Video",
        path: "/en/docs/basics/video",
    },
    GuideLink {
        kind: GuideSurface::Panel,
        id: "Video.pointer",
        path: "/en/docs/typesetting/visual-tools#using-each-tool",
    },
    GuideLink {
        kind: GuideSurface::Panel,
        id: "Video.position",
        path: "/en/docs/typesetting/visual-tools#using-each-tool",
    },
    GuideLink {
        kind: GuideSurface::Panel,
        id: "Video.move",
        path: "/en/docs/typesetting/visual-tools#using-each-tool",
    },
    GuideLink {
        kind: GuideSurface::Panel,
        id: "Video.scale",
        path: "/en/docs/typesetting/visual-tools#using-each-tool",
    },
    GuideLink {
        kind: GuideSurface::Panel,
        id: "Video.rotate",
        path: "/en/docs/typesetting/visual-tools#using-each-tool",
    },
    GuideLink {
        kind: GuideSurface::Panel,
        id: "Video.tilt",
        path: "/en/docs/typesetting/visual-tools#using-each-tool",
    },
    GuideLink {
        kind: GuideSurface::Panel,
        id: "Video.rectangleClip",
        path: "/en/docs/typesetting/visual-tools#using-each-tool",
    },
    GuideLink {
        kind: GuideSurface::Panel,
        id: "Video.vectorClip",
        path: "/en/docs/typesetting/visual-tools#using-each-tool",
    },
    GuideLink {
        kind: GuideSurface::Panel,
        id: "Video.drawing",
        path: "/en/docs/typesetting/visual-tools#using-each-tool",
    },
    GuideLink {
        kind: GuideSurface::Panel,
        id: "Video.shiftPositions",
        path: "/en/docs/typesetting/visual-tools#using-each-tool",
    },
    GuideLink {
        kind: GuideSurface::Panel,
        id: "Video.allTags",
        path: "/en/docs/typesetting/visual-tools#using-each-tool",
    },
    GuideLink {
        kind: GuideSurface::Panel,
        id: "Video.perspective",
        path: "/en/docs/typesetting/perspective",
    },
    GuideLink {
        kind: GuideSurface::Panel,
        id: "Video.gradient",
        path: "/en/docs/typesetting/visual-tools#gradients",
    },
    GuideLink {
        kind: GuideSurface::Panel,
        id: "Video.textOnPath",
        path: "/en/docs/typesetting/visual-tools#text-on-path",
    },
    GuideLink {
        kind: GuideSurface::Panel,
        id: "Audio",
        path: "/en/docs/basics/audio",
    },
    GuideLink {
        kind: GuideSurface::Panel,
        id: "Editor",
        path: "/en/docs/basics/line-editor",
    },
    GuideLink {
        kind: GuideSurface::Panel,
        id: "Grid",
        path: "/en/docs/basics/grid",
    },
    GuideLink {
        kind: GuideSurface::Panel,
        id: "Reference",
        path: "/en/docs/translation/line-matching",
    },
    GuideLink {
        kind: GuideSurface::Panel,
        id: "Timing",
        path: "/en/docs/basics/timing",
    },
    GuideLink {
        kind: GuideSurface::Panel,
        id: "Postprocessor",
        path: "/en/docs/basics/timing",
    },
    GuideLink {
        kind: GuideSurface::Panel,
        id: "Search",
        path: "/en/docs/basics/find-and-replace",
    },
    GuideLink {
        kind: GuideSurface::Panel,
        id: "Automation",
        path: "/en/docs/automation/automation-panel",
    },
    GuideLink {
        kind: GuideSurface::Panel,
        id: "Original",
        path: "/en/docs/translation/translation-mode",
    },
    GuideLink {
        kind: GuideSurface::Panel,
        id: "Log",
        path: "/en/docs/help/troubleshooting",
    },
    GuideLink {
        kind: GuideSurface::Panel,
        id: "Styles",
        path: "/en/docs/basics/styles",
    },
    GuideLink {
        kind: GuideSurface::Panel,
        id: "Spellchecker",
        path: "/en/docs/checking/spelling",
    },
    GuideLink {
        kind: GuideSurface::Panel,
        id: "Spellchecker.grammar",
        path: "/en/docs/checking/grammar",
    },
    GuideLink {
        kind: GuideSurface::Panel,
        id: "Template",
        path: "/en/docs/karaoke/template-editor",
    },
    GuideLink {
        kind: GuideSurface::Panel,
        id: "QcNotes",
        path: "/en/docs/checking/qc-notes",
    },
    GuideLink {
        kind: GuideSurface::Panel,
        id: "Review",
        path: "/en/docs/ai/review",
    },
    GuideLink {
        kind: GuideSurface::Panel,
        id: "Agent",
        path: "/en/docs/ai/agent",
    },
    GuideLink {
        kind: GuideSurface::Panel,
        id: "NodeGraph",
        path: "/en/docs/karaoke/node-effects",
    },
    GuideLink {
        kind: GuideSurface::Panel,
        id: "NodeInspector",
        path: "/en/docs/karaoke/node-effects",
    },
    GuideLink {
        kind: GuideSurface::Panel,
        id: "NodeSources",
        path: "/en/docs/karaoke/node-effects",
    },
    GuideLink {
        kind: GuideSurface::Panel,
        id: "Explorer",
        path: "/en/docs/basics/projects",
    },
    GuideLink {
        kind: GuideSurface::Panel,
        id: "History",
        path: "/en/docs/basics/files-and-formats",
    },
    GuideLink {
        kind: GuideSurface::Window,
        id: "allTagsEdition",
        path: "/en/docs/typesetting/shapes-and-tags-editors",
    },
    GuideLink {
        kind: GuideSurface::Window,
        id: "automation",
        path: "/en/docs/automation/running-scripts",
    },
    GuideLink {
        kind: GuideSurface::Window,
        id: "dummyVideo",
        path: "/en/docs/basics/video",
    },
    GuideLink {
        kind: GuideSurface::Window,
        id: "export",
        path: "/en/docs/basics/export",
    },
    GuideLink {
        kind: GuideSurface::Window,
        id: "extendTracking",
        path: "/en/docs/typesetting/motion-tracking#extending-tracked-lines",
    },
    GuideLink {
        kind: GuideSurface::Window,
        id: "fontCatalogs",
        path: "/en/docs/typesetting/fonts",
    },
    GuideLink {
        kind: GuideSurface::Window,
        id: "fontCollector",
        path: "/en/docs/typesetting/fonts",
    },
    GuideLink {
        kind: GuideSurface::Window,
        id: "gettingStarted",
        path: "/en/docs/get-started/getting-started-window",
    },
    GuideLink {
        kind: GuideSurface::Window,
        id: "hotkeyCapture",
        path: "/en/docs/customize/hotkeys",
    },
    GuideLink {
        kind: GuideSurface::Window,
        id: "kanjiTimer",
        path: "/en/docs/karaoke/kanji-timer",
    },
    GuideLink {
        kind: GuideSurface::Window,
        id: "karaokeCheck",
        path: "/en/docs/karaoke/karaoke-check",
    },
    GuideLink {
        kind: GuideSurface::Window,
        id: "manageLayouts",
        path: "/en/docs/customize/layouts",
    },
    GuideLink {
        kind: GuideSurface::Window,
        id: "motionData",
        path: "/en/docs/typesetting/motion-tracking#applying-motion-data",
    },
    GuideLink {
        kind: GuideSurface::Window,
        id: "perspectiveTracking",
        path: "/en/docs/typesetting/perspective#perspective-tracking",
    },
    GuideLink {
        kind: GuideSurface::Window,
        id: "resample",
        path: "/en/docs/basics/files-and-formats",
    },
    GuideLink {
        kind: GuideSurface::Window,
        id: "restoreCheckpoint",
        path: "/en/docs/ai/review",
    },
    GuideLink {
        kind: GuideSurface::Window,
        id: "saveLayout",
        path: "/en/docs/customize/layouts",
    },
    GuideLink {
        kind: GuideSurface::Window,
        id: "scriptProperties",
        path: "/en/docs/basics/files-and-formats",
    },
    GuideLink {
        kind: GuideSurface::Window,
        id: "settings",
        path: "/en/docs/customize/settings",
    },
    GuideLink {
        kind: GuideSurface::Window,
        id: "settingsImport",
        path: "/en/docs/get-started/moving-from-legacy",
    },
    GuideLink {
        kind: GuideSurface::Window,
        id: "shapesEdition",
        path: "/en/docs/typesetting/shapes-and-tags-editors",
    },
    GuideLink {
        kind: GuideSurface::Window,
        id: "styleManager",
        path: "/en/docs/basics/styles",
    },
    GuideLink {
        kind: GuideSurface::Window,
        id: "videoDetails",
        path: "/en/docs/basics/video",
    },
];

pub fn guide_surface_name(kind: GuideSurface) -> &'static str {
    match kind {
        GuideSurface::Panel => "panel",
        GuideSurface::Window => "window",
    }
}

pub fn guide_links() -> &'static [GuideLink] {
    GUIDE_LINKS
}

pub fn guide_page(kind: GuideSurface, id: &str) -> Option<&'static str> {
    GUIDE_LINKS
        .iter()
        .find(|link| link.kind == kind && link.id == id)
        .map(|link| link.path)
}

pub fn has_guide_page(kind: GuideSurface, id: &str) -> bool {
    guide_page(kind, id).is_some()
}

pub fn guide_url(kind: GuideSurface, id: &str) -> String {
    let page = guide_page(kind, id).unwrap_or(GUIDE_HOME_PATH);
    format!("{GUIDE_SITE_URL}{page}")
}

pub type GuideUrlOpener = Arc<dyn Fn(&str) + Send + Sync>;

/// Routes `F1` and Help -> User guide triggers to the matching documentation URL.
#[derive(Default)]
pub struct UserGuideRouter {
    focused_panel: Option<String>,
    focused_panel_submode: Option<String>,
    opener: Option<GuideUrlOpener>,
}

impl Global for UserGuideRouter {}

impl UserGuideRouter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_opener(&mut self, opener: GuideUrlOpener) {
        self.opener = Some(opener);
    }

    pub fn set_focused_panel(&mut self, panel: Option<String>) {
        self.focused_panel = panel;
        self.focused_panel_submode = None;
    }

    pub fn set_focused_panel_with_submode(
        &mut self,
        panel: impl Into<String>,
        submode: Option<String>,
    ) {
        self.focused_panel = Some(panel.into());
        self.focused_panel_submode = submode;
    }

    pub fn focused_panel(&self) -> Option<&str> {
        self.focused_panel.as_deref()
    }

    pub fn resolved_panel_url(&self) -> String {
        let Some(panel) = self.focused_panel.as_deref() else {
            return GUIDE_HOME_URL.to_owned();
        };
        if let Some(sub) = self.focused_panel_submode.as_deref() {
            let qualified = format!("{panel}.{sub}");
            if has_guide_page(GuideSurface::Panel, &qualified) {
                return guide_url(GuideSurface::Panel, &qualified);
            }
        }
        guide_url(GuideSurface::Panel, panel)
    }

    pub fn open_home(&self) -> String {
        let url = GUIDE_HOME_URL.to_owned();
        self.dispatch(&url);
        url
    }

    pub fn open_surface(&self, kind: GuideSurface, id: &str) -> String {
        let url = guide_url(kind, id);
        self.dispatch(&url);
        url
    }

    pub fn open_focused_panel(&self) -> String {
        let url = self.resolved_panel_url();
        self.dispatch(&url);
        url
    }

    fn dispatch(&self, url: &str) {
        if let Some(opener) = &self.opener {
            opener(url);
        }
    }
}
