#![forbid(unsafe_code)]

pub mod cpal_output;
pub mod devices;
pub mod engine;
pub mod ring;
pub mod simulated;

pub use cpal_output::{CpalOptions, CpalOutput, ResamplerPipe, connected_outputs};
pub use devices::{
    AudioDevicesPort, AudioOutputRouting, ChangedCallback, ChosenIdFn, FirstListFn,
    FirstListingInBackground, OutputDeviceChoice, OutputDeviceChoiceKind, OutputRoute, RouteChange,
    RouteMovedCallback, RunWorkFn, SystemOutputDevice, is_same_device, output_device_choices,
    resolve_output_route, route_change,
};
pub use engine::{
    AudioOutputPort, CallbackTiming, ClockDomain, ClockEstimate, OutputDevice, OutputEngine,
    OutputError, OutputFormat, OutputStatus, monotonic_seconds,
};
pub use ring::AudioRing;
pub use simulated::SimulatedOutput;
