use crate::simulated::scoped_device_key;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemOutputDevice {
    pub id: String,
    pub name: String,
    pub is_default: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OutputRoute {
    pub device_id: String,
    pub device_name: String,
    pub follows_default: bool,
}

impl OutputRoute {
    fn is_chosen(&self) -> bool {
        !self.follows_default && !self.device_id.is_empty()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RouteChange {
    ChosenLost,
    ChosenBack,
}

/// What happened to the chosen device between two listings.
pub fn route_change(before: &OutputRoute, after: &OutputRoute) -> Option<RouteChange> {
    match (before.is_chosen(), after.is_chosen()) {
        (true, false) => Some(RouteChange::ChosenLost),
        (false, true) => Some(RouteChange::ChosenBack),
        _ => None,
    }
}

/// Compares `api/position/key` ids without the position, which moves when another device goes.
/// An id without these parts is a bare key, as the Qt version saved it.
pub fn is_same_device(a: &str, b: &str) -> bool {
    let parts = |id| scoped_device_key(id).map(|key| (id.split('/').next(), key));
    a == b
        || match (parts(a), parts(b)) {
            (Some(a), Some(b)) => a == b,
            (Some((_, key)), None) => key == b,
            (None, Some((_, key))) => key == a,
            (None, None) => false,
        }
}

pub fn resolve_output_route(devices: &[SystemOutputDevice], chosen_id: &str) -> OutputRoute {
    let chosen = devices
        .iter()
        .find(|d| !chosen_id.is_empty() && is_same_device(&d.id, chosen_id));
    let Some(dev) = chosen
        .or_else(|| devices.iter().find(|d| d.is_default))
        .or_else(|| devices.first())
    else {
        return OutputRoute::default();
    };
    OutputRoute {
        device_id: dev.id.clone(),
        device_name: dev.name.clone(),
        follows_default: chosen.is_none(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputDeviceChoiceKind {
    SystemDefault,
    Device,
    Missing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputDeviceChoice {
    pub kind: OutputDeviceChoiceKind,
    pub id: String,
    pub name: String,
}

pub fn output_device_choices(
    devices: &[SystemOutputDevice],
    chosen_id: &str,
    chosen_name: &str,
) -> Vec<OutputDeviceChoice> {
    let mut out = Vec::with_capacity(devices.len() + 2);
    out.push(OutputDeviceChoice {
        kind: OutputDeviceChoiceKind::SystemDefault,
        id: String::new(),
        name: String::new(),
    });
    for device in devices {
        out.push(OutputDeviceChoice {
            kind: OutputDeviceChoiceKind::Device,
            id: device.id.clone(),
            name: device.name.clone(),
        });
    }
    if !chosen_id.is_empty() && !devices.iter().any(|d| is_same_device(&d.id, chosen_id)) {
        out.push(OutputDeviceChoice {
            kind: OutputDeviceChoiceKind::Missing,
            id: chosen_id.to_owned(),
            name: if chosen_name.is_empty() {
                chosen_id.to_owned()
            } else {
                chosen_name.to_owned()
            },
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor() -> SystemOutputDevice {
        SystemOutputDevice {
            id: "dev-monitor".into(),
            name: "HDMI Monitor".into(),
            is_default: true,
        }
    }

    fn headset() -> SystemOutputDevice {
        SystemOutputDevice {
            id: "dev-headset".into(),
            name: "USB Headset".into(),
            is_default: false,
        }
    }

    fn spdif() -> SystemOutputDevice {
        SystemOutputDevice {
            id: "dev-spdif".into(),
            name: "Optical Out".into(),
            is_default: false,
        }
    }

    #[test]
    fn output_route_follows_the_default_unless_a_device_is_chosen() {
        let list = vec![monitor(), headset()];
        assert_eq!(
            resolve_output_route(&list, ""),
            OutputRoute {
                device_id: monitor().id,
                device_name: monitor().name,
                follows_default: true,
            }
        );
        assert_eq!(
            resolve_output_route(&list, &headset().id),
            OutputRoute {
                device_id: headset().id,
                device_name: headset().name,
                follows_default: false,
            }
        );
        assert_eq!(
            resolve_output_route(&list, &spdif().id),
            OutputRoute {
                device_id: monitor().id,
                device_name: monitor().name,
                follows_default: true,
            }
        );
        let no_default = vec![headset(), spdif()];
        assert_eq!(
            resolve_output_route(&no_default, ""),
            OutputRoute {
                device_id: headset().id,
                device_name: headset().name,
                follows_default: true,
            }
        );
        assert_eq!(resolve_output_route(&[], ""), OutputRoute::default());
    }

    #[test]
    fn a_chosen_device_is_lost_and_back_only_when_it_goes_itself() {
        let wasapi = |position: usize, key: &str| SystemOutputDevice {
            id: format!("WASAPI/{position}/{key}"),
            name: key.to_owned(),
            is_default: position == 0,
        };
        let all = [wasapi(0, "monitor"), wasapi(1, "headset")];
        let headset_only = [wasapi(0, "headset")];
        let monitor_only = [wasapi(0, "monitor")];
        for chosen in ["WASAPI/1/headset", "headset"] {
            let route = |devices: &[SystemOutputDevice]| resolve_output_route(devices, chosen);
            let change = |before: &[_], after: &[_]| route_change(&route(before), &route(after));
            assert_eq!(change(&all, &headset_only), None);
            assert_eq!(change(&all, &monitor_only), Some(RouteChange::ChosenLost));
            assert_eq!(change(&all, &[]), Some(RouteChange::ChosenLost));
            assert_eq!(change(&monitor_only, &all), Some(RouteChange::ChosenBack));
            assert_eq!(change(&[], &headset_only), Some(RouteChange::ChosenBack));
            assert_eq!(change(&monitor_only, &[]), None);
            assert_eq!(output_device_choices(&headset_only, chosen, "").len(), 2);
        }
    }

    #[test]
    fn output_device_choices_lists_the_default_the_devices_and_a_missing_choice() {
        use OutputDeviceChoiceKind as Kind;
        let list = vec![monitor(), headset()];
        let connected = vec![
            OutputDeviceChoice {
                kind: Kind::SystemDefault,
                id: String::new(),
                name: String::new(),
            },
            OutputDeviceChoice {
                kind: Kind::Device,
                id: monitor().id,
                name: monitor().name,
            },
            OutputDeviceChoice {
                kind: Kind::Device,
                id: headset().id,
                name: headset().name,
            },
        ];
        assert_eq!(output_device_choices(&list, "", ""), connected);
        assert_eq!(
            output_device_choices(&list, &headset().id, &headset().name),
            connected
        );
        let mut missing = connected.clone();
        missing.push(OutputDeviceChoice {
            kind: Kind::Missing,
            id: spdif().id,
            name: spdif().name,
        });
        assert_eq!(
            output_device_choices(&list, &spdif().id, &spdif().name),
            missing
        );
        missing.last_mut().unwrap().name = spdif().id;
        assert_eq!(output_device_choices(&list, &spdif().id, ""), missing);
        assert_eq!(
            output_device_choices(&[], "", ""),
            vec![OutputDeviceChoice {
                kind: Kind::SystemDefault,
                id: String::new(),
                name: String::new(),
            }]
        );
    }
}
