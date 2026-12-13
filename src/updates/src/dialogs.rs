use crate::check::OfferKind;
use crate::checker::{CheckEvent, OfferInfo, UpdateChecker, UpdateFeed};
use crate::installer::UpdateEnvironment;
use crate::whats_new::{WhatsNew, WhatsNewState};

/// Severity classification for update toast notifications.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateNoticeSeverity {
    Info,
    Warning,
    Error,
}

/// Toast notification emitted from update check or download/install outcomes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateToast {
    pub severity: UpdateNoticeSeverity,
    pub title: String,
    pub text: String,
}

/// Primary/default button highlighted in the Update Available dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateDefaultAction {
    Offer,
    Close,
}

/// Home-page layout arrangement for the What's New card relative to the Recent list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WhatsNewHomeLayout {
    SideBySide,
    Stacked,
}

/// Pure-L0 model coordinating the Home What's New card and Help › What's new dialog.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WhatsNewDialogModel {
    visible: bool,
}

impl WhatsNewDialogModel {
    const SIDE_BY_SIDE_MIN_WIDTH: f32 = 1100.0;

    pub fn new() -> Self {
        Self { visible: false }
    }

    pub fn visible(&self) -> bool {
        self.visible
    }

    pub const fn non_modal(&self) -> bool {
        true
    }

    pub const fn resizable(&self) -> bool {
        true
    }

    pub fn open(&mut self) {
        self.visible = true;
    }

    pub fn close(&mut self) {
        self.visible = false;
    }

    /// Handles clicking the Home card's "All release notes" link: opens the web feed until notes are ready, then opens the dialog.
    pub fn activate_home_action(
        &mut self,
        whats_new: &WhatsNew,
        auto_check: bool,
        feed: &UpdateFeed,
        env: &UpdateEnvironment,
    ) -> bool {
        if whats_new.state(auto_check) == WhatsNewState::Ready {
            self.visible = true;
            false
        } else {
            WhatsNew::open_all_release_notes(feed, env)
        }
    }

    /// Returns whether the empty-state message is shown instead of the release list.
    pub fn shows_empty(&self, whats_new: &WhatsNew, auto_check: bool) -> bool {
        whats_new.state(auto_check) != WhatsNewState::Ready
    }

    /// Returns whether the release notes list is visible inside the dialog.
    pub fn shows_notes(&self, whats_new: &WhatsNew, auto_check: bool) -> bool {
        whats_new.state(auto_check) == WhatsNewState::Ready
    }

    /// Returns whether the Home page shows the What's New card.
    pub fn home_card_visible(&self, whats_new: &WhatsNew) -> bool {
        whats_new.updated() || !whats_new.releases().is_empty()
    }

    /// Returns the Home card layout orientation at `window_width`.
    pub fn home_layout(window_width: f32) -> WhatsNewHomeLayout {
        if window_width >= Self::SIDE_BY_SIDE_MIN_WIDTH {
            WhatsNewHomeLayout::SideBySide
        } else {
            WhatsNewHomeLayout::Stacked
        }
    }
}

/// Pure-L0 model for the Update Available dialog and update toast routing.
#[derive(Debug, Clone, Default)]
pub struct UpdateAvailableDialogModel {
    visible: bool,
    offer: Option<OfferInfo>,
    aur_command: String,
    aur_copied: bool,
}

impl UpdateAvailableDialogModel {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn visible(&self) -> bool {
        self.visible
    }

    pub const fn resizable(&self) -> bool {
        true
    }

    pub fn offer(&self) -> Option<&OfferInfo> {
        self.offer.as_ref()
    }

    pub fn aur_command(&self) -> &str {
        &self.aur_command
    }

    pub fn aur_copied(&self) -> bool {
        self.aur_copied
    }

    /// Routes a `CheckEvent` into either an open dialog or a toast notification.
    pub fn handle_check_event(
        &mut self,
        event: CheckEvent,
        aur_command: impl Into<String>,
    ) -> Option<UpdateToast> {
        match event {
            CheckEvent::Current { interactive } => interactive.then(|| UpdateToast {
                severity: UpdateNoticeSeverity::Info,
                title: "Check for updates".to_owned(),
                text: "You already have the latest version".to_owned(),
            }),
            CheckEvent::Failed { interactive } => interactive.then(|| UpdateToast {
                severity: UpdateNoticeSeverity::Warning,
                title: "Check for updates".to_owned(),
                text: "Cannot check for updates".to_owned(),
            }),
            CheckEvent::Available { offer, .. } => {
                self.offer = Some(offer);
                self.aur_command = aur_command.into();
                self.aur_copied = false;
                self.visible = true;
                None
            }
            CheckEvent::Silent => None,
        }
    }

    /// Builds an error toast for download or installation notices.
    pub fn transfer_notice(text: impl Into<String>, installing: bool) -> UpdateToast {
        UpdateToast {
            severity: UpdateNoticeSeverity::Error,
            title: if installing {
                "Install update".to_owned()
            } else {
                "Download and install".to_owned()
            },
            text: text.into(),
        }
    }

    pub fn shows_offer_button(&self) -> bool {
        let Some(offer) = &self.offer else {
            return false;
        };
        match offer.offer {
            OfferKind::Install | OfferKind::Notify => true,
            OfferKind::Aur => !offer.aur_carries,
            OfferKind::Requirement => false,
        }
    }

    pub fn shows_requirement(&self) -> bool {
        self.offer
            .as_ref()
            .is_some_and(|o| o.offer == OfferKind::Requirement)
    }

    pub fn shows_aur_command(&self) -> bool {
        self.offer
            .as_ref()
            .is_some_and(|o| o.offer == OfferKind::Aur && o.aur_carries)
    }

    pub fn shows_aur_prerelease(&self) -> bool {
        self.offer
            .as_ref()
            .is_some_and(|o| o.offer == OfferKind::Aur && !o.aur_carries)
    }

    pub fn default_action(&self) -> UpdateDefaultAction {
        if self.shows_offer_button() {
            UpdateDefaultAction::Offer
        } else {
            UpdateDefaultAction::Close
        }
    }

    /// Marks the AUR update command as copied and returns the command text.
    pub fn copy_aur_command(&mut self) -> String {
        self.aur_copied = true;
        self.aur_command.clone()
    }

    /// Skips the offered release version and closes the dialog.
    pub fn skip(&mut self, checker: &mut UpdateChecker) {
        if let Some(offer) = &self.offer {
            checker.skip_version(&offer.version);
        }
        self.visible = false;
    }

    /// Schedules a reminder in 7 days and closes the dialog.
    pub fn remind_later(&mut self, checker: &mut UpdateChecker) {
        checker.remind_in_a_week();
        self.visible = false;
    }

    pub fn close(&mut self) {
        self.visible = false;
    }
}

/// Pure-L0 view model for the Settings › Updates page.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SettingsUpdatesPageModel {
    visible: bool,
    auto_check: bool,
    skipped_version: String,
    installs_updates: bool,
}

impl SettingsUpdatesPageModel {
    pub fn open(checker: &UpdateChecker) -> Self {
        Self {
            visible: true,
            auto_check: checker.auto_check(),
            skipped_version: checker.skipped_version(),
            installs_updates: checker.installs_updates(),
        }
    }

    pub fn visible(&self) -> bool {
        self.visible
    }

    pub fn auto_check(&self) -> bool {
        self.auto_check
    }

    pub fn skipped_version(&self) -> &str {
        &self.skipped_version
    }

    pub fn shows_skipped_version(&self) -> bool {
        !self.skipped_version.is_empty()
    }

    pub fn installs_updates(&self) -> bool {
        self.installs_updates
    }

    pub fn toggle_auto_check(&mut self, checker: &mut UpdateChecker) {
        let next = !self.auto_check;
        checker.set_auto_check(next);
        self.auto_check = checker.auto_check();
    }

    pub fn offer_again(&mut self, checker: &mut UpdateChecker) {
        checker.skip_version("");
        self.skipped_version = checker.skipped_version();
    }

    pub fn close(&mut self) {
        self.visible = false;
    }
}
