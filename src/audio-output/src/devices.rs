use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use hikari_task_pool::TaskPool;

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

pub fn resolve_output_route(devices: &[SystemOutputDevice], chosen_id: &str) -> OutputRoute {
    if !chosen_id.is_empty()
        && let Some(dev) = devices.iter().find(|d| d.id == chosen_id)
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
    if !chosen_id.is_empty() && !devices.iter().any(|d| d.id == chosen_id) {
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

        fn make_default(&self, id: &str) {
            for d in self.list.lock().unwrap().iter_mut() {
                d.is_default = d.id == id;
            }
            self.notify();
        }

        fn remove(&self, id: &str) {
            self.list.lock().unwrap().retain(|d| d.id != id);
            self.notify();
        }

        fn add(&self, dev: SystemOutputDevice) {
            self.list.lock().unwrap().push(dev);
            self.notify();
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

    // parity: OutputRoute.FollowsTheDefaultUnlessADeviceIsChosen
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

    // parity: Routing.ADefaultChangeMovesTheOutputs
    #[test]
    fn routing_a_default_change_moves_the_outputs() {
        let devices = FakeDevices::new(vec![monitor(), headset()]);
        let moves = Arc::new(Mutex::new(Vec::<OutputRoute>::new()));
        let moves_cb = Arc::clone(&moves);
        let routing = AudioOutputRouting::new(
            Arc::clone(&devices) as Arc<dyn AudioDevicesPort>,
            Arc::new(String::new),
            Some(Arc::new(move |r| moves_cb.lock().unwrap().push(r.clone()))),
            None,
        );
        assert_eq!(routing.route().device_id, monitor().id);
        devices.make_default(&headset().id);
        assert_eq!(routing.route().device_id, headset().id);
        assert_eq!(moves.lock().unwrap().len(), 1);
    }

    // parity: Routing.RemovingTheDeviceInUseMovesToTheNewDefault
    #[test]
    fn routing_removing_the_device_in_use_moves_to_the_new_default() {
        let devices = FakeDevices::new(vec![monitor(), headset()]);
        let moves = Arc::new(Mutex::new(Vec::<OutputRoute>::new()));
        let moves_cb = Arc::clone(&moves);
        let routing = AudioOutputRouting::new(
            Arc::clone(&devices) as Arc<dyn AudioDevicesPort>,
            Arc::new(String::new),
            Some(Arc::new(move |r| moves_cb.lock().unwrap().push(r.clone()))),
            None,
        );
        devices.remove(&monitor().id);
        assert_eq!(routing.route().device_id, headset().id);
        assert!(routing.route().follows_default);
        assert_eq!(moves.lock().unwrap().len(), 1);
    }

    // parity: Routing.OtherDevicesComingAndGoingMoveNothing
    #[test]
    fn routing_other_devices_coming_and_going_move_nothing() {
        let devices = FakeDevices::new(vec![monitor(), headset()]);
        let moves = Arc::new(Mutex::new(Vec::<OutputRoute>::new()));
        let moves_cb = Arc::clone(&moves);
        let _routing = AudioOutputRouting::new(
            Arc::clone(&devices) as Arc<dyn AudioDevicesPort>,
            Arc::new(String::new),
            Some(Arc::new(move |r| moves_cb.lock().unwrap().push(r.clone()))),
            None,
        );
        devices.add(spdif());
        devices.remove(&headset().id);
        assert!(moves.lock().unwrap().is_empty());
    }

    // parity: Routing.AChosenDeviceStaysAndReturns
    #[test]
    fn routing_a_chosen_device_stays_and_returns() {
        let devices = FakeDevices::new(vec![monitor(), headset()]);
        let chosen = headset().id;
        let moves = Arc::new(Mutex::new(Vec::<OutputRoute>::new()));
        let moves_cb = Arc::clone(&moves);
        let routing = AudioOutputRouting::new(
            Arc::clone(&devices) as Arc<dyn AudioDevicesPort>,
            Arc::new(move || chosen.clone()),
            Some(Arc::new(move |r| moves_cb.lock().unwrap().push(r.clone()))),
            None,
        );
        assert_eq!(routing.route().device_id, headset().id);
        assert!(!routing.route().follows_default);
        devices.add(spdif());
        devices.make_default(&spdif().id);
        assert_eq!(routing.route().device_id, headset().id);
        assert!(moves.lock().unwrap().is_empty());
        devices.remove(&headset().id);
        assert_eq!(routing.route().device_id, spdif().id);
        assert!(routing.route().follows_default);
        devices.add(headset());
        assert_eq!(routing.route().device_id, headset().id);
        assert!(!routing.route().follows_default);
        assert_eq!(moves.lock().unwrap().len(), 2);
    }

    // parity: Routing.AChosenDeviceMissingAtStartFallsBackToTheDefault
    #[test]
    fn routing_a_chosen_device_missing_at_start_falls_back_to_the_default() {
        let devices = FakeDevices::new(vec![monitor(), headset()]);
        let chosen = spdif().id;
        let routing = AudioOutputRouting::new(
            Arc::clone(&devices) as Arc<dyn AudioDevicesPort>,
            Arc::new(move || chosen.clone()),
            None,
            None,
        );
        assert_eq!(routing.route().device_id, monitor().id);
        assert!(routing.route().follows_default);
        devices.add(spdif());
        assert_eq!(routing.route().device_id, spdif().id);
        assert!(!routing.route().follows_default);
    }

    // parity: Routing.ChoosingAnotherDeviceMovesTheOutputs
    #[test]
    fn routing_choosing_another_device_moves_the_outputs() {
        let devices = FakeDevices::new(vec![monitor(), headset()]);
        let chosen = Arc::new(Mutex::new(String::new()));
        let chosen_cb = Arc::clone(&chosen);
        let moves = Arc::new(Mutex::new(Vec::<OutputRoute>::new()));
        let moves_cb = Arc::clone(&moves);
        let routing = AudioOutputRouting::new(
            Arc::clone(&devices) as Arc<dyn AudioDevicesPort>,
            Arc::new(move || chosen_cb.lock().unwrap().clone()),
            Some(Arc::new(move |r| moves_cb.lock().unwrap().push(r.clone()))),
            None,
        );
        *chosen.lock().unwrap() = headset().id;
        routing.refresh();
        assert_eq!(routing.route().device_id, headset().id);
        assert_eq!(moves.lock().unwrap().len(), 1);
    }

    // parity: Routing.EveryListChangeIsReported
    #[test]
    fn routing_every_list_change_is_reported() {
        let devices = FakeDevices::new(vec![monitor(), headset()]);
        let changes = Arc::new(AtomicUsize::new(0));
        let changes_cb = Arc::clone(&changes);
        let moves = Arc::new(Mutex::new(Vec::<OutputRoute>::new()));
        let moves_cb = Arc::clone(&moves);
        let _routing = AudioOutputRouting::new(
            Arc::clone(&devices) as Arc<dyn AudioDevicesPort>,
            Arc::new(String::new),
            Some(Arc::new(move |r| moves_cb.lock().unwrap().push(r.clone()))),
            Some(Arc::new(move || {
                changes_cb.fetch_add(1, Ordering::Relaxed);
            })),
        );
        devices.add(spdif());
        devices.make_default(&headset().id);
        assert_eq!(changes.load(Ordering::Relaxed), 2);
        assert_eq!(moves.lock().unwrap().len(), 1);
    }

    // parity: Routing.NoCallbackAfterTheRoutingGoes
    #[test]
    fn routing_no_callback_after_the_routing_goes() {
        let devices = FakeDevices::new(vec![monitor(), headset()]);
        let moves = Arc::new(Mutex::new(Vec::<OutputRoute>::new()));
        let moves_cb = Arc::clone(&moves);
        {
            let _routing = AudioOutputRouting::new(
                Arc::clone(&devices) as Arc<dyn AudioDevicesPort>,
                Arc::new(String::new),
                Some(Arc::new(move |r| moves_cb.lock().unwrap().push(r.clone()))),
                None,
            );
        }
        assert!(!devices.has_callback());
        devices.make_default(&headset().id);
        assert!(moves.lock().unwrap().is_empty());
    }

    // parity: OutputDeviceChoices.ListsTheDefaultTheDevicesAndAMissingChoice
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

    // parity: InBackground.TheFirstListingNeverBlocksTheCaller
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

    // parity: InBackground.RoutingFollowsTheDefaultUntilTheListingArrives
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

    // parity: InBackground.AListingThatOutlivesItsOwnerPostsNothing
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
