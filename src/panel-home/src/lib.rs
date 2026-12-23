#![forbid(unsafe_code)]

pub mod cold_start;
pub mod continue_card;
pub mod crash_ui;
pub mod getting_started_view;
pub mod home_page;
pub mod home_view;
mod settings_import;
pub mod star_prompt_ui;

pub use cold_start::{
    AudioDeviceEntry, AudioDevicesPort, ColdStartCallbacks, ColdStartShell,
    FirstListingInBackground, GettingStartedViewState, LazyMenu, LazyMenuRow, LazyPanelSlot,
    StartupHeartbeatReport, StartupWindowPhase,
};
pub use continue_card::{ContinueAction, ContinueShows, HomeContinue};
pub use crash_ui::{
    CrashNoticeEntry, CrashNoticeSeverity, CrashReportDialogState, CrashReportSessionController,
    FirstFrameWatchdog, FirstFrameWatchedView, ReportIssueDialogState, ReportIssueStep,
    UpdatesPrivacySettingsView,
};
pub use getting_started_view::{
    GETTING_STARTED_LAYOUTS, GettingStartedOutcome, GettingStartedSetup, SAMPLE_FRAME_HEIGHT,
    SAMPLE_FRAME_WIDTH, SampleSpellingMarks, open_getting_started,
};
pub use home_page::{
    ContinueState, HomeFocusTarget, HomeKey, HomePageLayout, HomePageState, HomePluginEntry,
    HomePluginsCardState, HomeRecentEntry, HomeRecentTab, HomeRect, HomeTabKey,
    ScrollingCardLayout, StartupOfferSnapshot, WhatsNewContent, WhatsNewItem, jpeg_dimensions,
};
pub use home_view::{HomeEvent, HomePageView, HomePluginsSummary, keys_for};
pub use settings_import::open_settings_import;
pub use star_prompt_ui::{StarPromptToastState, StarPromptUiController};
