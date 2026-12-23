use futures::StreamExt as _;
use futures::channel::mpsc::unbounded;
use gpui::{
    AnyElement, App, BorrowAppContext as _, Context, Global, IntoElement, ParentElement as _,
    Styled as _, Subscription, Window, div, px,
};
use hikari_settings::{SettingValue, WindowId, ids};
use hikari_shell::CommandRegistry;
use hikari_shell::controls::ComboBox;
use serde_json::{Value, json};

use crate::panel::SettingsPanelView;
use crate::qt_page::TEXT_FIELD_WIDTH;

const OUTPUT_CHOICES: &str = "AUDIO_OUTPUT_CHOICES";
const OUTPUTS_CHANGED: &str = "AUDIO_OUTPUTS_CHANGED";

#[derive(Default)]
pub(crate) enum OutputDevices {
    #[default]
    NotAsked,
    Looking,
    Listed(Vec<OutputDevice>),
}

pub(crate) struct OutputDevice {
    label: String,
    id: String,
    name: String,
}

impl OutputDevices {
    fn from_answer(answer: &Value) -> Self {
        if answer["looking"] == true {
            return Self::Looking;
        }
        let texts = |key: &str| {
            let items = answer[key].as_array().into_iter().flatten();
            items.map(|text| text.as_str().unwrap_or_default().to_owned())
        };
        let devices = texts("labels").zip(texts("ids")).zip(texts("names"));
        Self::Listed(
            devices
                .map(|((label, id), name)| OutputDevice { label, id, name })
                .collect(),
        )
    }
}

struct OutputsChanged;

impl Global for OutputsChanged {}

pub(crate) fn watch_output_devices(cx: &mut App) {
    if !cx.has_global::<CommandRegistry>() {
        return;
    }
    let (changed, mut changes) = unbounded();
    cx.update_global::<CommandRegistry, _>(|registry, _| {
        registry.add_observer(move |id, _, _| {
            if id == OUTPUTS_CHANGED {
                let _ = changed.unbounded_send(());
            }
        });
    });
    cx.spawn(async move |cx| {
        while changes.next().await.is_some() {
            cx.update(|cx| cx.set_global(OutputsChanged));
        }
    })
    .detach();
}

impl SettingsPanelView {
    /// Lists the devices again when they changed while the row was shown.
    pub(crate) fn follow_output_devices(cx: &mut Context<Self>) -> Subscription {
        cx.observe_global::<OutputsChanged>(|this, cx| {
            this.output_devices = OutputDevices::NotAsked;
            cx.notify();
        })
    }

    pub(crate) fn output_device_box(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if matches!(self.output_devices, OutputDevices::NotAsked)
            && let Ok(answer) =
                CommandRegistry::dispatch_global(OUTPUT_CHOICES, &json!({}), Some(window), cx)
        {
            self.output_devices = OutputDevices::from_answer(&answer);
        }
        let chosen = self.output_device_id(cx);
        let (labels, current) = match &self.output_devices {
            OutputDevices::NotAsked => (Vec::new(), None),
            OutputDevices::Looking => (vec![self.tr("options-looking-for-devices", cx)], Some(0)),
            OutputDevices::Listed(devices) => (
                devices.iter().map(|d| d.label.clone().into()).collect(),
                devices.iter().position(|d| d.id == chosen).or(Some(0)),
            ),
        };
        let panel = cx.entity().downgrade();
        let listed = matches!(self.output_devices, OutputDevices::Listed(_));
        div()
            .w(px(TEXT_FIELD_WIDTH))
            .child(
                ComboBox::new("setting-audio.outputDevice", labels, current)
                    .aria_label(self.setting_name(ids::AUDIO_OUTPUT_DEVICE, cx))
                    .disabled(!listed)
                    .on_select(move |index, _, cx| {
                        let _ = panel.update(cx, |this, cx| this.choose_output_device(index, cx));
                    }),
            )
            .into_any_element()
    }

    fn output_device_id(&self, cx: &App) -> String {
        self.settings
            .read(cx)
            .text(ids::AUDIO_OUTPUT_DEVICE, WindowId::YOURS)
    }

    fn choose_output_device(&mut self, index: usize, cx: &mut Context<Self>) {
        let OutputDevices::Listed(devices) = &self.output_devices else {
            return;
        };
        let Some(device) = devices.get(index) else {
            return;
        };
        let (id, name) = (device.id.clone(), device.name.clone());
        // MUST KILL: the name goes first; the player reads it when the id changes
        for (setting, value) in [
            (ids::AUDIO_OUTPUT_DEVICE_NAME, name),
            (ids::AUDIO_OUTPUT_DEVICE, id),
        ] {
            let _ = self.set_setting(setting, SettingValue::Text(value), cx);
        }
        cx.notify();
    }
}
