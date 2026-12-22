use std::sync::{Arc, Mutex};

use hikari_audio_output::{
    AudioDevicesPort, AudioOutputRouting, OutputDeviceChoice, OutputRoute, RouteMovedCallback,
    output_device_choices,
};
use hikari_settings::{SettingValue, Settings, SettingsStorage};

use crate::box_player::AudioBoxPlayer;

pub const SETTING_OUTPUT_DEVICE: &str = "audio.outputDevice";
pub const SETTING_OUTPUT_DEVICE_NAME: &str = "audio.outputDeviceName";

pub struct AudioOutputController {
    routing: AudioOutputRouting,
    chosen_id: Arc<Mutex<String>>,
    chosen_name: String,
}

impl AudioOutputController {
    pub fn new<S: SettingsStorage>(
        devices: Arc<dyn AudioDevicesPort>,
        settings: &Settings<S>,
        on_route_moved: Option<RouteMovedCallback>,
    ) -> Self {
        let initial_id = settings.text(SETTING_OUTPUT_DEVICE);
        let initial_name = settings.text(SETTING_OUTPUT_DEVICE_NAME);
        let chosen_id = Arc::new(Mutex::new(initial_id));
        let chosen_reader = Arc::clone(&chosen_id);
        let routing = AudioOutputRouting::new(
            devices,
            Arc::new(move || {
                chosen_reader
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone()
            }),
            on_route_moved,
            None,
        );
        Self {
            routing,
            chosen_id,
            chosen_name: initial_name,
        }
    }

    pub fn route(&self) -> OutputRoute {
        self.routing.route()
    }

    pub fn output_device_request(&self) -> String {
        self.routing.route().device_id
    }

    pub fn choices(&self) -> Vec<OutputDeviceChoice> {
        let chosen_id = self
            .chosen_id
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        output_device_choices(&self.routing.devices(), &chosen_id, &self.chosen_name)
    }

    pub fn current_choice_index(&self) -> usize {
        let chosen_id = self
            .chosen_id
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if chosen_id.is_empty() {
            return 0;
        }
        self.choices()
            .iter()
            .position(|choice| choice.id == chosen_id)
            .unwrap_or(0)
    }

    pub fn choose_index<S: SettingsStorage>(
        &mut self,
        index: usize,
        settings: &mut Settings<S>,
    ) -> Option<OutputRoute> {
        let choices = self.choices();
        let choice = choices.get(index)?;
        let _ = settings.set(SETTING_OUTPUT_DEVICE, SettingValue::Text(choice.id.clone()));
        let _ = settings.set(
            SETTING_OUTPUT_DEVICE_NAME,
            SettingValue::Text(choice.name.clone()),
        );
        *self.chosen_id.lock().unwrap_or_else(|e| e.into_inner()) = choice.id.clone();
        self.chosen_name = choice.name.clone();
        self.routing.refresh();
        Some(self.routing.route())
    }

    pub fn sync_from_settings<S: SettingsStorage>(
        &mut self,
        settings: &Settings<S>,
        player: Option<&AudioBoxPlayer>,
    ) {
        let next_id = settings.text(SETTING_OUTPUT_DEVICE);
        let next_name = settings.text(SETTING_OUTPUT_DEVICE_NAME);
        let prev_route = self.routing.route();
        *self.chosen_id.lock().unwrap_or_else(|e| e.into_inner()) = next_id;
        self.chosen_name = next_name;
        self.routing.refresh();
        let next_route = self.routing.route();

        if let Some(player) = player
            && next_route != prev_route
        {
            player.set_output_device(next_route.device_id);
            player.switch_output();
        }
    }

    pub fn refresh(&self) {
        self.routing.refresh();
    }
}

#[cfg(test)]
mod tests {
    use hikari_audio_output::{ChangedCallback, SystemOutputDevice};
    use hikari_settings::MemoryStorage;

    use super::*;

    struct TestDeviceList(Arc<Mutex<Vec<SystemOutputDevice>>>);

    impl AudioDevicesPort for TestDeviceList {
        fn outputs(&self) -> Vec<SystemOutputDevice> {
            self.0.lock().unwrap_or_else(|e| e.into_inner()).clone()
        }

        fn set_changed_callback(&self, _changed: Option<ChangedCallback>) {}
    }

    #[test]
    fn chosen_output_device_is_kept_while_it_is_disconnected() {
        let monitor = SystemOutputDevice {
            id: "dev-monitor".to_owned(),
            name: "Monitor Audio".to_owned(),
            is_default: true,
        };
        let headset = SystemOutputDevice {
            id: "dev-headset".to_owned(),
            name: "USB Headset".to_owned(),
            is_default: false,
        };
        let list = Arc::new(Mutex::new(vec![monitor.clone(), headset.clone()]));
        let mut settings = Settings::new(MemoryStorage::default());
        let mut ctrl = AudioOutputController::new(
            Arc::new(TestDeviceList(Arc::clone(&list))),
            &settings,
            None,
        );
        assert_eq!(ctrl.route().device_id, monitor.id);
        assert!(ctrl.route().follows_default);

        let chosen = ctrl.choose_index(2, &mut settings).expect("choose headset");
        assert_eq!(chosen.device_id, headset.id);
        assert!(!chosen.follows_default);
        assert_eq!(settings.text(SETTING_OUTPUT_DEVICE), headset.id);
        assert_eq!(settings.text(SETTING_OUTPUT_DEVICE_NAME), headset.name);

        list.lock().unwrap().remove(1);
        ctrl.refresh();
        assert_eq!(ctrl.route().device_id, monitor.id);
        assert!(ctrl.route().follows_default);
        assert_eq!(settings.text(SETTING_OUTPUT_DEVICE), headset.id);
    }
}
