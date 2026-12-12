use hikari_i18n::I18n;
use hikari_settings::SettingsStorage;
use hikari_telemetry::{Analytics, BatchTransport, StarPrompt};

/// Visual state of the Star Prompt toast shown on the shell overlay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StarPromptToastState {
    pub visible: bool,
    pub title: String,
    pub text: String,
    pub star_label: String,
    pub not_now_label: String,
}

/// Thin L3 UI controller bridging `hikari_telemetry::StarPrompt` into a GPUI toast surface.
pub struct StarPromptUiController<S: SettingsStorage> {
    prompt: StarPrompt<S>,
    i18n: I18n,
    toast_visible: bool,
}

impl<S: SettingsStorage> StarPromptUiController<S> {
    pub fn new(prompt: StarPrompt<S>, i18n: I18n) -> Self {
        Self {
            prompt,
            i18n,
            toast_visible: false,
        }
    }

    pub fn prompt(&self) -> &StarPrompt<S> {
        &self.prompt
    }

    pub fn prompt_mut(&mut self) -> &mut StarPrompt<S> {
        &mut self.prompt
    }

    pub fn tick<T: BatchTransport>(
        &mut self,
        analytics: &mut Analytics<S, T>,
        playing: bool,
        full_screen: bool,
        dialog_open: bool,
    ) -> bool {
        self.prompt.tick();
        if !self.toast_visible
            && self
                .prompt
                .offer(analytics, playing, full_screen, dialog_open)
        {
            self.toast_visible = true;
            return true;
        }
        false
    }

    pub fn toast(&self) -> StarPromptToastState {
        StarPromptToastState {
            visible: self.toast_visible,
            title: self.i18n.get("main-window-enjoying-hikarisub").into_owned(),
            text: self
                .i18n
                .get("main-window-a-star-on-github-helps")
                .into_owned(),
            star_label: self.i18n.get("main-window-star-on-github").into_owned(),
            not_now_label: self.i18n.get("main-window-not-now").into_owned(),
        }
    }

    pub fn click_star<T: BatchTransport>(&mut self, analytics: &mut Analytics<S, T>) {
        self.toast_visible = false;
        self.prompt.star(analytics);
    }

    pub fn click_not_now(&mut self) {
        self.toast_visible = false;
    }
}
