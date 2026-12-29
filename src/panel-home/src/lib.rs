#![forbid(unsafe_code)]

pub mod continue_card;
pub mod getting_started_view;
pub mod home_page;
pub mod home_view;
mod settings_import;

pub use continue_card::{ContinueAction, ContinueShows, HomeContinue};
pub use getting_started_view::{
    GETTING_STARTED_LAYOUTS, GettingStartedOutcome, GettingStartedSetup, SAMPLE_FRAME_HEIGHT,
    SAMPLE_FRAME_WIDTH, SampleSpellingMarks, open_getting_started,
};
pub use home_view::{HomeEvent, HomePageView, HomePluginsSummary, keys_for};
pub use settings_import::open_settings_import;
