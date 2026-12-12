#![forbid(unsafe_code)]

pub mod cold_start;
pub mod crash_ui;
pub mod home_page;
pub mod star_prompt_ui;

pub use cold_start::{
    AudioDeviceEntry, AudioDevicesPort, ColdStartCallbacks, ColdStartShell,
    FirstListingInBackground, GettingStartedViewState, LazyMenu, LazyMenuRow, LazyPanelSlot,
    StartupHeartbeatReport, StartupWindowPhase,
};
pub use crash_ui::{
    CrashNoticeEntry, CrashNoticeSeverity, CrashReportDialogState, CrashReportSessionController,
    FirstFrameWatchdog, FirstFrameWatchedView, ReportIssueDialogState, ReportIssueStep,
    UpdatesPrivacySettingsView,
};
pub use home_page::{
    ContinueState, HomeFocusTarget, HomeKey, HomePageLayout, HomePageState, HomePluginEntry,
    HomePluginsCardState, HomeRecentEntry, HomeRecentTab, HomeRect, HomeTabKey,
    ScrollingCardLayout, StartupOfferSnapshot, WhatsNewContent, WhatsNewItem, jpeg_dimensions,
};
pub use star_prompt_ui::{StarPromptToastState, StarPromptUiController};
