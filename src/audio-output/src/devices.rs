use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use hikari_task_pool::TaskPool;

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
    if !chosen_id.is_empty()
        && let Some(dev) = devices.iter().find(|d| is_same_device(&d.id, chosen_id))
    {
        return OutputRoute {
            device_id: dev.id.clone(),
            device_name: dev.name.clone(),
            follows_default: false,
        };
    }
    if let Some(dev) = devices.iter().find(|d| d.is_default) {
        return OutputRoute {
            device_id: dev.id.clone(),
            device_name: dev.name.clone(),
            follows_default: true,
        };
    }
    if let Some(dev) = devices.first() {
        return OutputRoute {
            device_id: dev.id.clone(),
            device_name: dev.name.clone(),
            follows_default: true,
        };
    }
    OutputRoute::default()
}

pub type ChangedCallback = Arc<dyn Fn() + Send + Sync>;
pub type RouteMovedCallback = Arc<dyn Fn(&OutputRoute) + Send + Sync>;
pub type ChosenIdFn = Arc<dyn Fn() -> String + Send + Sync>;

pub trait AudioDevicesPort: Send + Sync {
    fn outputs(&self) -> Vec<SystemOutputDevice>;
    fn set_changed_callback(&self, changed: Option<ChangedCallback>);
}

struct BackgroundState {
    inner: Box<dyn AudioDevicesPort>,
    listed: AtomicBool,
    changed: Mutex<Option<ChangedCallback>>,
}

struct Gate {
    open: Mutex<bool>,
}

pub type FirstListFn = Arc<dyn Fn() -> Vec<SystemOutputDevice> + Send + Sync>;
pub type RunWorkFn = Arc<dyn Fn(Box<dyn FnOnce() + Send>) + Send + Sync>;

pub struct FirstListingInBackground {
    state: Arc<BackgroundState>,
    gate: Arc<Gate>,
    started: AtomicBool,
    first_list: FirstListFn,
    background: RunWorkFn,
    post: RunWorkFn,
}

impl FirstListingInBackground {
    pub fn new(
        inner: Box<dyn AudioDevicesPort>,
        first_list: FirstListFn,
        background: RunWorkFn,
        post: RunWorkFn,
    ) -> Self {
        Self {
            state: Arc::new(BackgroundState {
                inner,
                listed: AtomicBool::new(false),
                changed: Mutex::new(None),
            }),
            gate: Arc::new(Gate {
                open: Mutex::new(true),
            }),
            started: AtomicBool::new(false),
            first_list,
            background,
            post,
        }
    }

    pub fn with_task_pool(
        inner: Box<dyn AudioDevicesPort>,
        first_list: FirstListFn,
        pool: Arc<TaskPool>,
        post: RunWorkFn,
    ) -> Self {
        let background: RunWorkFn = Arc::new(move |work| {
            pool.submit(work);
        });
        Self::new(inner, first_list, background, post)
    }

    pub fn listed(&self) -> bool {
        self.state.listed.load(Ordering::Acquire)
    }
}

impl Drop for FirstListingInBackground {
    fn drop(&mut self) {
        if let Ok(mut open) = self.gate.open.lock() {
            *open = false;
        }
    }
}

impl AudioDevicesPort for FirstListingInBackground {
    fn outputs(&self) -> Vec<SystemOutputDevice> {
        if self.state.listed.load(Ordering::Acquire) {
            return self.state.inner.outputs();
        }
        if !self.started.swap(true, Ordering::AcqRel) {
            let list = Arc::clone(&self.first_list);
            let gate = Arc::clone(&self.gate);
            let post = Arc::clone(&self.post);
            let weak_state = Arc::downgrade(&self.state);
            (self.background)(Box::new(move || {
                let _ = list();
                let open = gate.open.lock().map(|g| *g).unwrap_or(false);
                if !open {
                    return;
                }
                post(Box::new(move || {
                    let Some(s) = weak_state.upgrade() else {
                        return;
                    };
                    s.listed.store(true, Ordering::Release);
                    let weak_cb = Arc::downgrade(&s);
                    s.inner.set_changed_callback(Some(Arc::new(move || {
                        if let Some(t) = weak_cb.upgrade()
                            && let Ok(guard) = t.changed.lock()
                            && let Some(cb) = guard.as_ref()
                        {
                            cb();
                        }
                    })));
                    let cb = s.changed.lock().ok().and_then(|g| g.clone());
                    if let Some(cb) = cb {
                        cb();
                    }
                }));
            }));
        }
        Vec::new()
    }

    fn set_changed_callback(&self, changed: Option<ChangedCallback>) {
        if let Ok(mut guard) = self.state.changed.lock() {
            *guard = changed;
        }
    }
}

struct RoutingInner {
    devices: Arc<dyn AudioDevicesPort>,
    chosen: ChosenIdFn,
    moved: Option<RouteMovedCallback>,
    list_changed: Option<ChangedCallback>,
    route: Mutex<OutputRoute>,
}

impl RoutingInner {
    fn refresh(&self) {
        let route = resolve_output_route(&self.devices.outputs(), &(self.chosen)());
        let changed = {
            let Ok(mut cur) = self.route.lock() else {
                return;
            };
            if *cur == route {
                false
            } else {
                *cur = route.clone();
                true
            }
        };
        if changed && let Some(moved) = &self.moved {
            moved(&route);
        }
    }
}

pub struct AudioOutputRouting {
    inner: Arc<RoutingInner>,
}

impl AudioOutputRouting {
    pub fn new(
        devices: Arc<dyn AudioDevicesPort>,
        chosen: ChosenIdFn,
        moved: Option<RouteMovedCallback>,
        list_changed: Option<ChangedCallback>,
    ) -> Self {
        let initial = resolve_output_route(&devices.outputs(), &chosen());
        let inner = Arc::new(RoutingInner {
            devices: Arc::clone(&devices),
            chosen,
            moved,
            list_changed,
            route: Mutex::new(initial),
        });
        let weak = Arc::downgrade(&inner);
        devices.set_changed_callback(Some(Arc::new(move || {
            if let Some(r) = weak.upgrade() {
                r.refresh();
                if let Some(cb) = &r.list_changed {
                    cb();
                }
            }
        })));
        Self { inner }
    }

    pub fn route(&self) -> OutputRoute {
        self.inner
            .route
            .lock()
            .map(|r| r.clone())
            .unwrap_or_default()
    }

    pub fn devices(&self) -> Vec<SystemOutputDevice> {
        self.inner.devices.outputs()
    }

    pub fn refresh(&self) {
        self.inner.refresh();
    }
}

impl Drop for AudioOutputRouting {
    fn drop(&mut self) {
        self.inner.devices.set_changed_callback(None);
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
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Condvar, Mutex};
    use std::thread;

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

    struct FakeDevices {
        list: Mutex<Vec<SystemOutputDevice>>,
        changed: Mutex<Option<ChangedCallback>>,
    }

    impl FakeDevices {
        fn new(initial: Vec<SystemOutputDevice>) -> Arc<Self> {
            Arc::new(Self {
                list: Mutex::new(initial),
                changed: Mutex::new(None),
            })
        }

        fn notify(&self) {
            let cb = self.changed.lock().unwrap().clone();
            if let Some(cb) = cb {
                cb();
            }
        }

        fn has_callback(&self) -> bool {
            self.changed.lock().unwrap().is_some()
        }
    }

    impl AudioDevicesPort for FakeDevices {
        fn outputs(&self) -> Vec<SystemOutputDevice> {
            self.list.lock().unwrap().clone()
        }

        fn set_changed_callback(&self, changed: Option<ChangedCallback>) {
            *self.changed.lock().unwrap() = changed;
        }
    }

    struct SharedPort(Arc<FakeDevices>);
    impl AudioDevicesPort for SharedPort {
        fn outputs(&self) -> Vec<SystemOutputDevice> {
            self.0.outputs()
        }
        fn set_changed_callback(&self, changed: Option<ChangedCallback>) {
            self.0.set_changed_callback(changed);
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

    struct GateLatch {
        ready: Mutex<bool>,
        cv: Condvar,
        listings: AtomicUsize,
    }

    impl GateLatch {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                ready: Mutex::new(false),
                cv: Condvar::new(),
                listings: AtomicUsize::new(0),
            })
        }

        fn wait(&self) {
            self.listings.fetch_add(1, Ordering::Release);
            let mut g = self.ready.lock().unwrap();
            while !*g {
                g = self.cv.wait(g).unwrap();
            }
        }

        fn release(&self) {
            *self.ready.lock().unwrap() = true;
            self.cv.notify_all();
        }
    }

    type PostedQueue = Arc<Mutex<Vec<Box<dyn FnOnce() + Send>>>>;

    struct BgFixture {
        latch: Arc<GateLatch>,
        inner: Arc<FakeDevices>,
        threads: Arc<Mutex<Vec<thread::JoinHandle<()>>>>,
        posted: PostedQueue,
    }

    impl BgFixture {
        fn new() -> (Self, Arc<FirstListingInBackground>) {
            let latch = GateLatch::new();
            let inner = FakeDevices::new(vec![monitor(), headset()]);
            let threads: Arc<Mutex<Vec<thread::JoinHandle<()>>>> = Arc::new(Mutex::new(Vec::new()));
            let posted: PostedQueue = Arc::new(Mutex::new(Vec::new()));

            let latch_cb = Arc::clone(&latch);
            let threads_cb = Arc::clone(&threads);
            let posted_cb = Arc::clone(&posted);
            let bg = Arc::new(FirstListingInBackground::new(
                Box::new(SharedPort(Arc::clone(&inner))),
                Arc::new(move || {
                    latch_cb.wait();
                    vec![monitor(), headset()]
                }),
                Arc::new(move |work| {
                    threads_cb.lock().unwrap().push(thread::spawn(work));
                }),
                Arc::new(move |task| {
                    posted_cb.lock().unwrap().push(task);
                }),
            ));
            (
                Self {
                    latch,
                    inner,
                    threads,
                    posted,
                },
                bg,
            )
        }

        fn finish_listing(&self) {
            self.latch.release();
            let mut handles = Vec::new();
            std::mem::swap(&mut *self.threads.lock().unwrap(), &mut handles);
            for h in handles {
                h.join().unwrap();
            }
        }

        fn run_posted(&self) {
            let mut tasks = Vec::new();
            std::mem::swap(&mut *self.posted.lock().unwrap(), &mut tasks);
            for task in tasks {
                task();
            }
        }
    }

    #[test]
    fn in_background_the_first_listing_never_blocks_the_caller() {
        let (fx, devices) = BgFixture::new();
        let changes = Arc::new(AtomicUsize::new(0));
        let changes_cb = Arc::clone(&changes);
        devices.set_changed_callback(Some(Arc::new(move || {
            changes_cb.fetch_add(1, Ordering::Relaxed);
        })));
        assert!(devices.outputs().is_empty());
        assert!(!devices.listed());
        assert!(devices.outputs().is_empty());
        assert_eq!(fx.threads.lock().unwrap().len(), 1);
        assert!(!fx.inner.has_callback());
        fx.finish_listing();
        assert!(!devices.listed());
        fx.run_posted();
        assert!(devices.listed());
        assert_eq!(changes.load(Ordering::Relaxed), 1);
        assert_eq!(devices.outputs(), vec![monitor(), headset()]);
        assert!(fx.inner.has_callback());
        *fx.inner.list.lock().unwrap() = vec![headset()];
        fx.inner.notify();
        assert_eq!(changes.load(Ordering::Relaxed), 2);
        assert_eq!(devices.outputs(), vec![headset()]);
    }

    #[test]
    fn in_background_routing_follows_the_default_until_the_listing_arrives() {
        let (fx, devices) = BgFixture::new();
        let moves = Arc::new(Mutex::new(Vec::<OutputRoute>::new()));
        let moves_cb = Arc::clone(&moves);
        let routing = AudioOutputRouting::new(
            Arc::clone(&devices) as Arc<dyn AudioDevicesPort>,
            Arc::new(String::new),
            Some(Arc::new(move |r| moves_cb.lock().unwrap().push(r.clone()))),
            None,
        );
        assert_eq!(routing.route(), OutputRoute::default());
        fx.finish_listing();
        fx.run_posted();
        assert_eq!(
            routing.route(),
            OutputRoute {
                device_id: monitor().id,
                device_name: monitor().name,
                follows_default: true,
            }
        );
        assert_eq!(moves.lock().unwrap().len(), 1);
    }

    #[test]
    fn in_background_a_listing_that_outlives_its_owner_posts_nothing() {
        let (fx, devices) = BgFixture::new();
        let changes = Arc::new(AtomicUsize::new(0));
        let changes_cb = Arc::clone(&changes);
        devices.set_changed_callback(Some(Arc::new(move || {
            changes_cb.fetch_add(1, Ordering::Relaxed);
        })));
        assert!(devices.outputs().is_empty());
        while fx.latch.listings.load(Ordering::Acquire) == 0 {
            thread::yield_now();
        }
        drop(devices);
        fx.finish_listing();
        assert!(fx.posted.lock().unwrap().is_empty());
        assert_eq!(changes.load(Ordering::Relaxed), 0);
    }
}
