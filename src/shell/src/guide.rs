use gpui::App;

pub const GUIDE_SITE_URL: &str = "https://hikarisub.org";
pub const GUIDE_HOME_PATH: &str = "/en/docs";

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
        kind: GuideSurface::Panel,
        id: "SourceControl",
        path: "/en/docs/basics/source-control",
    },
    GuideLink {
        kind: GuideSurface::Panel,
        id: "PullRequests",
        path: "/en/docs/basics/source-control",
    },
    GuideLink {
        kind: GuideSurface::Panel,
        id: "MuxQueue",
        path: "/en/docs/basics/muxing-and-chapters",
    },
    GuideLink {
        kind: GuideSurface::Panel,
        id: "Chapters",
        path: "/en/docs/basics/muxing-and-chapters",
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
        id: "chapterEditor",
        path: "/en/docs/basics/muxing-and-chapters",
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
        id: "muxToMkv",
        path: "/en/docs/basics/muxing-and-chapters",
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

/// Opens the page for a panel or window, or the guide's first page, in the browser.
pub fn open_guide(kind: GuideSurface, id: &str, cx: &App) -> String {
    let url = guide_url(kind, id);
    cx.open_url(&url);
    url
}
