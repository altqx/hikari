use std::cell::RefCell;
use std::time::Instant;

use crate::engine::{
    AudioOutputPort, CallbackTiming, ClockEstimate, OutputDevice, OutputEngine, OutputError,
    OutputFormat, OutputStatus,
};

const BUFFER_FRAMES: usize = 256;
const LATENCY_SECONDS: f64 = 0.02;

struct SimulatedState {
    engine: Option<OutputEngine>,
    running: bool,
    started_at: f64,
    rendered: i64,
    buffer: Vec<f32>,
    open_device_id: String,
    origin: Instant,
}

pub struct SimulatedOutput {
    state: RefCell<SimulatedState>,
    device: OutputDevice,
    queue_seconds: f64,
}

impl Default for SimulatedOutput {
    fn default() -> Self {
        Self::new()
    }
}

impl SimulatedOutput {
    pub fn new() -> Self {
        Self {
            state: RefCell::new(SimulatedState {
                engine: None,
                running: false,
                started_at: 0.0,
                rendered: 0,
                buffer: Vec::new(),
                open_device_id: String::new(),
                origin: Instant::now(),
            }),
            device: OutputDevice {
                id: "Simulated/0/Simulated Output".into(),
                name: "Simulated Output".into(),
                host_api: "Simulated".into(),
                is_default: true,
                max_channels: 2,
                default_sample_rate: 48_000.0,
            },
            queue_seconds: 0.5,
        }
    }

    pub fn open_device_id(&self) -> String {
        self.state.borrow().open_device_id.clone()
    }

    pub fn output_latency(&self) -> f64 {
        self.state
            .borrow()
            .engine
            .as_ref()
            .map_or(0.0, OutputEngine::output_latency)
    }

    pub fn simulate_device_loss(&self) {
        if let Some(engine) = &self.state.borrow().engine {
            engine.inject_loss();
        }
    }

    fn steady_seconds(origin: Instant) -> f64 {
        origin.elapsed().as_secs_f64()
    }

    fn render_due(&self) {
        let mut s = self.state.borrow_mut();
        if !s.running {
            return;
        }
        let now = Self::steady_seconds(s.origin);
        let rate = match &s.engine {
            Some(e) => f64::from(e.format().sample_rate.max(1)),
            None => return,
        };
        let due = ((now - s.started_at) * rate) as i64 + (BUFFER_FRAMES as i64);
        let mut rendered = s.rendered;
        let started_at = s.started_at;
        let mut lost = false;

        let SimulatedState { engine, buffer, .. } = &mut *s;
        if let Some(engine) = engine {
            while rendered < due {
                let stream = (rendered as f64) / rate;
                if !engine.render(
                    buffer,
                    CallbackTiming {
                        dac_time: stream + LATENCY_SECONDS,
                        stream_time: stream,
                        monotonic: started_at + stream,
                        output_underflow: false,
                    },
                ) {
                    engine.stream_finished();
                    lost = true;
                    break;
                }
                rendered += BUFFER_FRAMES as i64;
            }
        }
        s.rendered = rendered;
        if lost {
            s.running = false;
        }
    }
}

impl AudioOutputPort for SimulatedOutput {
    fn devices(&mut self) -> Vec<OutputDevice> {
        vec![self.device.clone()]
    }

    fn open(&mut self, device_id: &str, format: OutputFormat) -> Result<OutputFormat, OutputError> {
        if !device_id.is_empty() && !matches_scoped_device(device_id, &self.device) {
            return Err(OutputError::DeviceUnavailable);
        }
        if format.channels <= 0 || format.channels > self.device.max_channels {
            return Err(OutputError::InvalidFormat);
        }
        let sample_rate = if format.sample_rate <= 0 {
            self.device.default_sample_rate as i32
        } else if format.sample_rate == 48_000 || format.sample_rate == 44_100 {
            format.sample_rate
        } else {
            self.device.default_sample_rate as i32
        };
        let negotiated = OutputFormat {
            sample_rate,
            channels: format.channels,
        };
        let mut s = self.state.borrow_mut();
        s.engine = Some(OutputEngine::new(
            negotiated,
            LATENCY_SECONDS,
            self.queue_seconds,
        ));
        s.running = false;
        s.rendered = 0;
        s.buffer = vec![0.0; BUFFER_FRAMES * (negotiated.channels as usize)];
        s.open_device_id = self.device.id.clone();
        Ok(negotiated)
    }

    fn start(&mut self) -> Result<(), OutputError> {
        self.render_due();
        let mut s = self.state.borrow_mut();
        match &s.engine {
            None => return Err(OutputError::NotOpen),
            Some(engine) if engine.status().device_lost => return Err(OutputError::DeviceLost),
            Some(_) => {}
        }
        if s.running {
            return Ok(());
        }
        let now = Self::steady_seconds(s.origin);
        s.started_at = now;
        s.rendered = 0;
        if let Some(engine) = &s.engine {
            engine.started();
        }
        s.running = true;
        Ok(())
    }

    fn stop(&mut self) {
        self.render_due();
        let mut s = self.state.borrow_mut();
        if let Some(engine) = &s.engine {
            engine.stop_requested();
            engine.stream_finished();
            engine.stopped();
        }
        s.running = false;
    }

    fn close(&mut self) {
        self.stop();
        let mut s = self.state.borrow_mut();
        s.engine = None;
        s.open_device_id.clear();
    }

    fn format(&self) -> OutputFormat {
        self.state
            .borrow()
            .engine
            .as_ref()
            .map_or_else(OutputFormat::default, OutputEngine::format)
    }

    fn write(&mut self, interleaved: &[f32]) -> usize {
        self.render_due();
        self.state
            .borrow()
            .engine
            .as_ref()
            .map_or(0, |e| e.write(interleaved))
    }

    fn status(&self) -> OutputStatus {
        self.render_due();
        self.state
            .borrow()
            .engine
            .as_ref()
            .map_or_else(OutputStatus::default, OutputEngine::status)
    }

    fn clock(&self) -> ClockEstimate {
        self.render_due();
        let s = self.state.borrow();
        let now = Self::steady_seconds(s.origin);
        s.engine
            .as_ref()
            .map_or_else(ClockEstimate::default, |e| e.clock(now))
    }
}

pub(crate) fn matches_scoped_device(id: &str, device: &OutputDevice) -> bool {
    if id == device.id {
        return true;
    }
    let Some((req_api, rest)) = id.split_once('/') else {
        return false;
    };
    let Some((_req_idx, req_name)) = rest.split_once('/') else {
        return false;
    };
    req_api == device.host_api && req_name == device.name
}
