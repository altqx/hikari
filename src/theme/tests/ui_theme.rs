use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use hikari_theme::{
    ACCENTS_SETTING, BuiltinTheme, Colour, FOLLOW_SYSTEM_SETTING, PAIR_SETTINGS,
    PORTAL_APPEARANCE_NAMESPACE, PORTAL_COLOR_SCHEME_KEY, PluginTheme, PortalColourScheme,
    PortalReadError, PortalReadyCallback, PortalSignalCallback, PortalTransport, PortalValue,
    ROLE_COUNT, Roles, SyntaxRole, SystemColorScheme, THEME_SETTING, ThemeChoice, ThemeManager,
    ThemePicks, ThemeRole, ThemeSettingValue, ThemeType, accent_choice_for, builtin_file,
    builtin_resolved, choice_from, effective_theme_id, picks_from_settings, read_cached_scheme,
    resolve, write_cached_scheme,
};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new() -> Self {
        let id = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("hikari-theme-ui-{}-{id}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    fn join(&self, rel: &str) -> PathBuf {
        self.path.join(rel)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn hex(rgb: u32) -> Colour {
    Colour(0xFF00_0000 | (rgb & 0x00FF_FFFF))
}

fn surfaces(roles: &Roles) -> [Colour; 4] {
    [
        roles.background(),
        roles.panel(),
        roles.raised(),
        roles.field(),
    ]
}

fn lowest_contrast(colour: Colour, roles: &Roles) -> f64 {
    surfaces(roles)
        .into_iter()
        .map(|surface| colour.contrast_ratio(surface))
        .fold(f64::INFINITY, f64::min)
}

fn roles_of(builtin: BuiltinTheme, choice: &ThemeChoice) -> Roles {
    let file = builtin_file(builtin);
    let picks = picks_from_settings(builtin.id(), &choice.accents, &choice.colours);
    resolve(&file, &picks).roles
}

fn content_of(builtin: BuiltinTheme, choice: &ThemeChoice) -> hikari_theme::ContentColours {
    let file = builtin_file(builtin);
    let picks = picks_from_settings(builtin.id(), &choice.accents, &choice.colours);
    resolve(&file, &picks).content
}

fn wait_until(timeout: Duration, mut pred: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    while start.elapsed() < timeout {
        if pred() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    pred()
}

#[derive(Default)]
struct FakePortalState {
    registered: bool,
    legacy_only: bool,
    value: Option<PortalValue>,
    delay: Option<Duration>,
    signal_listeners: Vec<PortalSignalCallback>,
    ready_listeners: Vec<PortalReadyCallback>,
}

struct FakePortalTransport {
    state: Mutex<FakePortalState>,
    gate: Condvar,
    reads: AtomicUsize,
}

impl FakePortalTransport {
    fn new(registered: bool, value: PortalValue) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(FakePortalState {
                registered,
                legacy_only: false,
                value: Some(value),
                delay: None,
                signal_listeners: Vec::new(),
                ready_listeners: Vec::new(),
            }),
            gate: Condvar::new(),
            reads: AtomicUsize::new(0),
        })
    }

    fn legacy(value: PortalValue) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(FakePortalState {
                registered: true,
                legacy_only: true,
                value: Some(value),
                delay: None,
                signal_listeners: Vec::new(),
                ready_listeners: Vec::new(),
            }),
            gate: Condvar::new(),
            reads: AtomicUsize::new(0),
        })
    }

    fn slow(value: PortalValue, delay: Duration) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(FakePortalState {
                registered: true,
                legacy_only: false,
                value: Some(value),
                delay: Some(delay),
                signal_listeners: Vec::new(),
                ready_listeners: Vec::new(),
            }),
            gate: Condvar::new(),
            reads: AtomicUsize::new(0),
        })
    }

    fn register_service(&self) {
        let listeners = {
            let mut state = self.state.lock().unwrap();
            state.registered = true;
            state.ready_listeners.clone()
        };
        for cb in listeners {
            cb();
        }
    }

    fn emit_change(&self, value: u32, namespace: &str, key: &str) {
        let listeners = {
            let mut state = self.state.lock().unwrap();
            if namespace == PORTAL_APPEARANCE_NAMESPACE && key == PORTAL_COLOR_SCHEME_KEY {
                state.value = Some(PortalValue::U32(value));
            }
            state.signal_listeners.clone()
        };
        for cb in listeners {
            cb(namespace, key, PortalValue::U32(value));
        }
    }
}

struct SubscriptionGuard;

impl PortalTransport for FakePortalTransport {
    fn read_one(&self, _namespace: &str, _key: &str) -> Result<PortalValue, PortalReadError> {
        let (registered, legacy_only, delay, value) = {
            let state = self.state.lock().unwrap();
            (
                state.registered,
                state.legacy_only,
                state.delay,
                state.value.clone(),
            )
        };
        if !registered {
            return Err(PortalReadError::Unavailable);
        }
        if let Some(wait) = delay {
            let guard = self.state.lock().unwrap();
            let _ = self.gate.wait_timeout(guard, wait);
        }
        self.reads.fetch_add(1, Ordering::SeqCst);
        if legacy_only {
            return Err(PortalReadError::Unsupported);
        }
        value.ok_or(PortalReadError::Unavailable)
    }

    fn read_legacy(&self, _namespace: &str, _key: &str) -> Result<PortalValue, PortalReadError> {
        let state = self.state.lock().unwrap();
        if !state.registered {
            return Err(PortalReadError::Unavailable);
        }
        state
            .value
            .clone()
            .map(|v| PortalValue::Variant(Box::new(v)))
            .ok_or(PortalReadError::Unavailable)
    }

    fn subscribe(
        &self,
        on_signal: PortalSignalCallback,
        on_service_ready: PortalReadyCallback,
    ) -> Box<dyn Send + Sync> {
        let mut state = self.state.lock().unwrap();
        state.signal_listeners.push(on_signal);
        state.ready_listeners.push(on_service_ready);
        Box::new(SubscriptionGuard)
    }
}

// parity: ThemeTests::aPluginThemeIsChosenAndFallsBackWhenItGoes
#[test]
fn a_plugin_theme_is_chosen_and_falls_back_when_it_goes() {
    let dawn = "plugin:com.example.looks/dawn";
    let manager = ThemeManager::new();
    manager.use_settings(Some(BTreeMap::new()));
    manager.set_setting(FOLLOW_SYSTEM_SETTING, ThemeSettingValue::Bool(false));
    let light_file = manager.find("light").unwrap();
    manager.install(PluginTheme {
        id: dawn.to_owned(),
        title: "Dawn".to_owned(),
        plugin: "Looks".to_owned(),
        file: light_file,
    });
    manager.set_setting(THEME_SETTING, ThemeSettingValue::Text(dawn.to_owned()));
    manager.set_setting(PAIR_SETTINGS[0], ThemeSettingValue::Text(dawn.to_owned()));
    assert_eq!(manager.current().id, dawn);
    let listed = manager.theme_list();
    assert_eq!(listed.last().unwrap().plugin, "Looks");

    manager.uninstall(dawn);
    assert_eq!(
        manager.setting(THEME_SETTING),
        Some(ThemeSettingValue::Text("light".to_owned()))
    );
    assert_eq!(
        manager.setting(PAIR_SETTINGS[0]),
        Some(ThemeSettingValue::Text("light".to_owned()))
    );
    assert_eq!(manager.current().id, "light");
    assert!(manager.find(dawn).is_none());

    let night = "plugin:com.example.looks/night";
    manager.set_setting(PAIR_SETTINGS[1], ThemeSettingValue::Text(night.to_owned()));
    manager.fall_back_from(night, ThemeType::Dark);
    assert_eq!(
        manager.setting(PAIR_SETTINGS[1]),
        Some(ThemeSettingValue::Text("dark".to_owned()))
    );
    manager.use_settings(None);
}

// parity: ThemeTests::reinstallingIdenticalPluginThemesEmitsNoChange
#[test]
fn reinstalling_identical_plugin_themes_emits_no_change() {
    let ids = [
        "plugin:com.example.looks/one",
        "plugin:com.example.looks/two",
        "plugin:com.example.looks/three",
    ];
    let manager = ThemeManager::new();
    let dark_file = manager.find("dark").unwrap();
    manager.use_settings(Some(BTreeMap::new()));
    manager.set_setting(FOLLOW_SYSTEM_SETTING, ThemeSettingValue::Bool(false));
    for id in ids {
        manager.install(PluginTheme {
            id: id.to_owned(),
            title: id.to_owned(),
            plugin: "Looks".to_owned(),
            file: dark_file.clone(),
        });
    }

    manager.reset_counters();
    for id in ids {
        manager.install(PluginTheme {
            id: id.to_owned(),
            title: id.to_owned(),
            plugin: "Looks".to_owned(),
            file: dark_file.clone(),
        });
    }
    let changes = manager.changed_count();
    let palettes = manager.palette_change_count();
    for id in ids {
        manager.uninstall(id);
    }
    manager.use_settings(None);

    assert_eq!(changes, 0);
    assert_eq!(palettes, 0);
}

// parity: ThemeTests::rolesAreTheSpecTokens
#[test]
fn roles_are_the_spec_tokens() {
    let defaults = ThemeChoice::default();
    let dark = roles_of(BuiltinTheme::Dark, &defaults);
    assert_eq!(
        surfaces(&dark),
        [hex(0x181B20), hex(0x1E2127), hex(0x2A2E35), hex(0x15171B)]
    );
    assert_eq!(dark.text(), hex(0xE4E7EB));
    assert_eq!(dark.muted(), hex(0xA0A8B2));
    assert_eq!(dark.line(), hex(0x2C3037));
    assert_eq!(dark.accent(), hex(0x9CDBC9));
    assert_eq!(dark.on_accent(), hex(0x102C24));
    assert_eq!(dark.select(), hex(0x304C47));
    assert_eq!(dark.focus(), dark.text());
    assert_eq!(dark.danger(), hex(0xFFADAD));

    let light = roles_of(BuiltinTheme::Light, &defaults);
    assert_eq!(
        surfaces(&light),
        [hex(0xEEF0F3), hex(0xFFFFFF), hex(0xEEF0F3), hex(0xFFFFFF)]
    );
    assert_eq!(light.text(), hex(0x1E2329));
    assert_eq!(light.muted(), hex(0x56616C));
    assert_eq!(light.line(), hex(0xDCE0E5));
    assert_eq!(light.accent(), hex(0x145C4C));
    assert_eq!(light.on_accent(), hex(0xFFFFFF));
    assert_eq!(light.select(), hex(0xD6EBE4));
    assert_eq!(light.focus(), light.text());
    assert_eq!(light.danger(), hex(0xA51F31));

    let black = roles_of(BuiltinTheme::HighContrastBlack, &defaults);
    assert_eq!(
        surfaces(&black),
        [hex(0x000000), hex(0x080808), hex(0x151515), hex(0x000000)]
    );
    assert_eq!(black.text(), hex(0xFFFFFF));
    assert_eq!(black.muted(), hex(0xEEEEEE));
    assert_eq!(black.line(), hex(0xFFFFFF));
    assert_eq!(black.accent(), hex(0xFFFF00));
    assert_eq!(black.on_accent(), hex(0x000000));
    assert_eq!(black.select(), hex(0x253F60));
    assert_eq!(black.focus(), black.text());
    assert_eq!(black.danger(), hex(0xFFADAD));

    assert_eq!(light.success(), hex(0x008000));
    assert_eq!(dark.success(), hex(0x4DBA4D));
    assert_eq!(light.control(), hex(0x7A838D));
    assert_eq!(dark.control(), hex(0x757E89));
    assert_eq!(dark.hover(), Colour(0x0FE4_E7EB));
    assert_eq!(dark.pressed(), Colour(0x1EE4_E7EB));
    assert_eq!(light.hover(), Colour(0x0D1E_2329));
    assert_eq!(black.hover(), Colour(0x1FFF_FFFF));
    assert_eq!(black.control(), black.line());

    for builtin in BuiltinTheme::ALL {
        let r = roles_of(builtin, &defaults);
        assert_eq!(r.as_array().len(), ROLE_COUNT);
        for role in ThemeRole::ALL {
            assert_ne!(r.get(role).a(), 0, "{:?} {:?}", builtin, role);
        }
    }
}

// parity: ThemeTests::focusIsTheTextColour
#[test]
fn focus_is_the_text_colour() {
    let check = |r: &Roles, what: &str| {
        assert_eq!(r.focus(), r.text(), "{what}");
        assert_ne!(r.focus(), r.accent(), "{what}");
        assert_ne!(r.focus(), r.select(), "{what}");
        assert!(r.focus().contrast_ratio(r.select()) >= 4.5, "{what}");
        assert!(lowest_contrast(r.focus(), r) >= 4.5, "{what}");
    };
    let defaults = ThemeChoice::default();
    for builtin in BuiltinTheme::ALL {
        check(&roles_of(builtin, &defaults), builtin.id());
    }
    for builtin in [BuiltinTheme::Light, BuiltinTheme::Dark] {
        let file = builtin_file(builtin);
        for accent in &file.accents {
            let choice = ThemeChoice {
                accents: vec![format!("{}={}", builtin.id(), accent.id)],
                ..ThemeChoice::default()
            };
            check(
                &roles_of(builtin, &choice),
                &format!("{} {}", builtin.id(), accent.id),
            );
        }
    }
    let picked = ThemeChoice {
        colours: vec![
            "highContrastBlack/text=#FFD000".to_owned(),
            "highContrastWhite/text=#300060".to_owned(),
        ],
        ..ThemeChoice::default()
    };
    assert_eq!(
        roles_of(BuiltinTheme::HighContrastBlack, &picked).focus(),
        hex(0xFFD000)
    );
    assert_eq!(
        roles_of(BuiltinTheme::HighContrastWhite, &picked).focus(),
        hex(0x300060)
    );
}

// parity: ThemeTests::followingTheSystemSwitchesLightAndDarkOnly
#[test]
fn following_the_system_switches_light_and_dark_only() {
    use SystemColorScheme as S;
    let shown = |chosen: BuiltinTheme, follow: bool, scheme: S| {
        let choice = ThemeChoice {
            theme: chosen.id().to_owned(),
            follow_system: follow,
            ..ThemeChoice::default()
        };
        BuiltinTheme::from_id(&effective_theme_id(&choice, scheme, &[])).unwrap()
    };
    assert_eq!(
        shown(BuiltinTheme::Dark, true, S::Light),
        BuiltinTheme::Light
    );
    assert_eq!(
        shown(BuiltinTheme::Light, true, S::Dark),
        BuiltinTheme::Dark
    );
    assert_eq!(
        shown(BuiltinTheme::Light, true, S::Light),
        BuiltinTheme::Light
    );
    assert_eq!(
        shown(BuiltinTheme::HighContrastBlack, true, S::Light),
        BuiltinTheme::HighContrastWhite
    );
    assert_eq!(
        shown(BuiltinTheme::HighContrastWhite, true, S::Dark),
        BuiltinTheme::HighContrastBlack
    );
    assert_eq!(
        shown(BuiltinTheme::Dark, true, S::Unknown),
        BuiltinTheme::Dark
    );
    assert_eq!(
        shown(BuiltinTheme::Dark, false, S::Light),
        BuiltinTheme::Dark
    );
    assert_eq!(
        shown(BuiltinTheme::HighContrastBlack, false, S::Light),
        BuiltinTheme::HighContrastBlack
    );

    let manager = ThemeManager::new();
    manager.use_settings(Some(BTreeMap::new()));
    manager.reset_counters();
    assert_eq!(manager.current().id, BuiltinTheme::Dark.id());
    manager.force_system_scheme(Some(S::Light));
    assert_eq!(manager.current().id, BuiltinTheme::Light.id());
    assert_eq!(manager.changed_count(), 1);
    manager.force_system_scheme(Some(S::Dark));
    assert_eq!(manager.current().id, BuiltinTheme::Dark.id());
    assert_eq!(manager.changed_count(), 2);
    manager.set_setting(FOLLOW_SYSTEM_SETTING, ThemeSettingValue::Bool(false));
    manager.force_system_scheme(Some(S::Light));
    assert_eq!(manager.current().id, BuiltinTheme::Dark.id());
    manager.use_settings(None);
}

// parity: ThemeTests::followingTheSystemReadsTheSettingsPortal
#[test]
fn following_the_system_reads_the_settings_portal() {
    use SystemColorScheme as S;
    assert_eq!(
        PortalColourScheme::from_value(&PortalValue::U32(0)),
        S::Unknown
    );
    assert_eq!(
        PortalColourScheme::from_value(&PortalValue::U32(1)),
        S::Dark
    );
    assert_eq!(
        PortalColourScheme::from_value(&PortalValue::U32(2)),
        S::Light
    );
    assert_eq!(
        PortalColourScheme::from_value(&PortalValue::U32(3)),
        S::Unknown
    );
    assert_eq!(
        PortalColourScheme::from_value(&PortalValue::String("1".to_owned())),
        S::Unknown
    );
    assert_eq!(
        PortalColourScheme::from_value(&PortalValue::Variant(Box::new(PortalValue::U32(2)))),
        S::Light
    );

    let absent = FakePortalTransport::new(false, PortalValue::U32(1));
    let none = PortalColourScheme::new(absent, S::Unknown, None);
    assert_eq!(none.scheme(), S::Unknown);
    drop(none);

    let transport = FakePortalTransport::new(false, PortalValue::U32(1));
    let early = PortalColourScheme::new(Arc::clone(&transport) as _, S::Unknown, None);
    assert_eq!(early.scheme(), S::Unknown);
    transport.register_service();
    assert!(wait_until(Duration::from_secs(2), || early.scheme() == S::Dark));
    assert_eq!(transport.reads.load(Ordering::SeqCst), 1);

    let scheme = Arc::new(PortalColourScheme::new(
        Arc::clone(&transport) as _,
        S::Unknown,
        None,
    ));
    assert!(wait_until(Duration::from_secs(2), || scheme.scheme() == S::Dark));
    assert_eq!(transport.reads.load(Ordering::SeqCst), 2);

    let manager = ThemeManager::new();
    manager.use_settings(Some(BTreeMap::new()));
    manager.follow_portal(Some(Arc::clone(&scheme)));
    assert_eq!(manager.system_scheme(), S::Dark);
    assert_eq!(manager.current().id, BuiltinTheme::Dark.id());
    manager.reset_counters();

    transport.emit_change(2, PORTAL_APPEARANCE_NAMESPACE, PORTAL_COLOR_SCHEME_KEY);
    assert_eq!(manager.current().id, BuiltinTheme::Light.id());
    assert_eq!(manager.changed_count(), 1);
    transport.emit_change(1, PORTAL_APPEARANCE_NAMESPACE, PORTAL_COLOR_SCHEME_KEY);
    assert_eq!(manager.current().id, BuiltinTheme::Dark.id());
    transport.emit_change(2, PORTAL_APPEARANCE_NAMESPACE, PORTAL_COLOR_SCHEME_KEY);
    assert_eq!(manager.current().id, BuiltinTheme::Light.id());
    assert_eq!(manager.changed_count(), 3);

    transport.emit_change(1, "org.gnome.desktop.interface", "color-scheme");
    transport.emit_change(1, PORTAL_APPEARANCE_NAMESPACE, "accent-color");
    assert_eq!(manager.current().id, BuiltinTheme::Light.id());

    transport.emit_change(0, PORTAL_APPEARANCE_NAMESPACE, PORTAL_COLOR_SCHEME_KEY);
    assert_eq!(manager.current().id, BuiltinTheme::Dark.id());
    transport.emit_change(2, PORTAL_APPEARANCE_NAMESPACE, PORTAL_COLOR_SCHEME_KEY);
    assert_eq!(manager.current().id, BuiltinTheme::Light.id());

    manager.force_platform_scheme(Some(S::Dark));
    assert_eq!(manager.system_scheme(), S::Dark);
    assert_eq!(manager.current().id, BuiltinTheme::Dark.id());
    manager.force_platform_scheme(Some(S::Unknown));
    assert_eq!(manager.current().id, BuiltinTheme::Light.id());
    manager.force_platform_scheme(None);
    assert_eq!(manager.current().id, BuiltinTheme::Light.id());

    manager.set_setting(
        THEME_SETTING,
        ThemeSettingValue::Text(BuiltinTheme::HighContrastBlack.id().to_owned()),
    );
    assert_eq!(manager.current().id, BuiltinTheme::HighContrastWhite.id());
    manager.set_setting(
        THEME_SETTING,
        ThemeSettingValue::Text(BuiltinTheme::Dark.id().to_owned()),
    );
    assert_eq!(manager.current().id, BuiltinTheme::Light.id());

    manager.set_setting(FOLLOW_SYSTEM_SETTING, ThemeSettingValue::Bool(false));
    assert_eq!(manager.current().id, BuiltinTheme::Dark.id());
    transport.emit_change(1, PORTAL_APPEARANCE_NAMESPACE, PORTAL_COLOR_SCHEME_KEY);
    transport.emit_change(2, PORTAL_APPEARANCE_NAMESPACE, PORTAL_COLOR_SCHEME_KEY);
    assert_eq!(manager.current().id, BuiltinTheme::Dark.id());
    manager.set_setting(FOLLOW_SYSTEM_SETTING, ThemeSettingValue::Bool(true));
    assert_eq!(manager.current().id, BuiltinTheme::Light.id());

    manager.follow_portal(None);
    assert_eq!(manager.current().id, BuiltinTheme::Dark.id());

    let legacy_transport = FakePortalTransport::legacy(PortalValue::U32(2));
    let old_scheme = PortalColourScheme::new(legacy_transport, S::Unknown, None);
    assert!(wait_until(Duration::from_secs(2), || {
        old_scheme.scheme() == S::Light
    }));

    let slow_transport = FakePortalTransport::slow(PortalValue::U32(2), Duration::from_millis(80));
    let late = Arc::new(PortalColourScheme::new(slow_transport, S::Unknown, None));
    assert_eq!(late.scheme(), S::Unknown);
    manager.follow_portal(Some(Arc::clone(&late)));
    assert_eq!(manager.current().id, BuiltinTheme::Dark.id());
    assert!(wait_until(Duration::from_secs(2), || {
        late.scheme() == S::Light && manager.current().id == BuiltinTheme::Light.id()
    }));
    manager.follow_portal(None);
}

// parity: ThemeTests::portalReadDoesNotBlockTheGuiThread
#[test]
fn portal_read_does_not_block_the_gui_thread() {
    let slow_transport = FakePortalTransport::slow(PortalValue::U32(2), Duration::from_millis(120));
    let start = Instant::now();
    let late = PortalColourScheme::new(slow_transport, SystemColorScheme::Unknown, None);
    let construct_ms = start.elapsed().as_millis();
    assert!(
        construct_ms < 200,
        "PortalColourScheme blocked for {construct_ms} ms"
    );
    assert_eq!(late.scheme(), SystemColorScheme::Unknown);
    assert!(wait_until(Duration::from_secs(2), || {
        late.scheme() == SystemColorScheme::Light
    }));
}

// parity: ThemeTests::portalIsSkippedWhenNotFollowingSystemAndUsesCachedScheme
#[test]
fn portal_is_skipped_when_not_following_system_and_uses_cached_scheme() {
    use SystemColorScheme as S;
    let dir = TempDir::new();
    let cache_file = dir.join("portal-scheme.txt");
    fs::write(&cache_file, b"light\n").unwrap();

    let transport = FakePortalTransport::slow(PortalValue::U32(1), Duration::from_millis(80));
    let created = Arc::new(AtomicUsize::new(0));
    let initial_seen = Arc::new(Mutex::new(S::Unknown));

    let manager = ThemeManager::new();
    manager.use_scheme_cache(Some(cache_file.clone()));
    manager.force_system_scheme(None);
    manager.force_platform_scheme(Some(S::Unknown));

    let transport_for_factory = Arc::clone(&transport);
    let created_for_factory = Arc::clone(&created);
    let initial_for_factory = Arc::clone(&initial_seen);
    manager.set_portal_factory(Some(Arc::new(move |initial, on_change| {
        created_for_factory.fetch_add(1, Ordering::SeqCst);
        *initial_for_factory.lock().unwrap() = initial;
        Arc::new(PortalColourScheme::new(
            Arc::clone(&transport_for_factory) as _,
            initial,
            Some(on_change),
        ))
    })));

    let mut initial_settings = BTreeMap::new();
    initial_settings.insert(
        FOLLOW_SYSTEM_SETTING.to_owned(),
        ThemeSettingValue::Bool(false),
    );
    initial_settings.insert(
        THEME_SETTING.to_owned(),
        ThemeSettingValue::Text(BuiltinTheme::Dark.id().to_owned()),
    );
    manager.use_settings(Some(initial_settings));
    assert_eq!(created.load(Ordering::SeqCst), 0);
    assert_eq!(transport.reads.load(Ordering::SeqCst), 0);
    assert_eq!(manager.current().id, BuiltinTheme::Dark.id());

    manager.set_setting(FOLLOW_SYSTEM_SETTING, ThemeSettingValue::Bool(true));
    assert_eq!(created.load(Ordering::SeqCst), 1);
    assert_eq!(*initial_seen.lock().unwrap(), S::Light);
    assert_eq!(manager.current().id, BuiltinTheme::Light.id());
    assert!(wait_until(Duration::from_secs(2), || {
        manager.current().id == BuiltinTheme::Dark.id()
            && fs::read(&cache_file).ok().as_deref() == Some(b"dark\n".as_slice())
    }));
    assert_eq!(transport.reads.load(Ordering::SeqCst), 1);
    assert_eq!(fs::read(&cache_file).unwrap(), b"dark\n");
}

// parity: ThemeTests::choiceDefaults
#[test]
fn choice_defaults() {
    let choice = choice_from(
        |id| {
            if id == THEME_SETTING {
                Some(ThemeSettingValue::Text("LightSentro".to_owned()))
            } else {
                Some(ThemeSettingValue::Text("x".to_owned()))
            }
        },
        &[],
    );
    assert_eq!(choice.theme, "dark");
    assert_eq!(choice.pair, ThemeChoice::default().pair);
    assert_eq!(
        accent_choice_for(&choice.accents, "dark", &builtin_file(BuiltinTheme::Dark)),
        "green"
    );
    assert!(choice_from(|_| None, &[]).follow_system);
    for builtin in BuiltinTheme::ALL {
        assert_eq!(BuiltinTheme::from_id(builtin.id()), Some(builtin));
    }
    assert!(BuiltinTheme::from_id("highContrast").is_none());
}

// parity: ThemeTests::contentColoursAreFixedPerTheme
#[test]
fn content_colours_are_fixed_per_theme() {
    let defaults = ThemeChoice::default();
    let dark = content_of(BuiltinTheme::Dark, &defaults);
    assert_eq!(dark.audio.background, hex(0x36393E));
    assert_eq!(dark.audio.spectrum_echo, hex(0x674FD7));
    assert_eq!(dark.audio.selection_background, Some(Colour(0x379C_DBC9)));
    assert_eq!(dark.audio.selection_modified, Some(Colour(0x379C_DBC9)));
    assert_eq!(dark.audio.waveform_selected, Some(Colour(0xFF9C_DBC9)));
    assert_eq!(
        dark.grid.comparison,
        [
            hex(0x2700FF),
            hex(0x272B32),
            hex(0x3A3E45),
            hex(0x003176),
            hex(0x3662A1),
        ]
    );
    assert_eq!(dark.spellcheck, hex(0xFF6B6B));
    assert_eq!(dark.grammar, hex(0x6EA8FE));

    let light = content_of(BuiltinTheme::Light, &defaults);
    assert_eq!(
        light.grid.comparison,
        [
            hex(0xFFFFFF),
            hex(0xFF000C),
            hex(0xB7AC00),
            hex(0x9C0000),
            hex(0x817900),
        ]
    );
    assert_eq!(light.spellcheck, hex(0xD70000));
    assert_eq!(light.grammar, hex(0x1A56DB));

    for builtin in BuiltinTheme::ALL {
        let r = roles_of(builtin, &defaults);
        let c = content_of(builtin, &defaults);
        assert!(
            c.grammar.contrast_ratio(r.field()) >= 3.0,
            "{}",
            builtin.id()
        );
        for under in [r.field(), r.panel(), c.grid.alternate] {
            assert!(
                c.spellcheck.contrast_ratio(under) >= 3.0,
                "{}",
                builtin.id()
            );
        }
        assert_ne!(c.grammar, c.spellcheck);
    }
    assert_eq!(
        content_of(BuiltinTheme::HighContrastWhite, &defaults).grammar,
        hex(0x0000C8)
    );
    assert_eq!(
        content_of(BuiltinTheme::HighContrastBlack, &defaults).grammar,
        hex(0xFFFF00)
    );

    assert_eq!(
        dark.syntax.map(Option::unwrap),
        [
            roles_of(BuiltinTheme::Dark, &defaults).text(),
            hex(0x8791FD),
            hex(0x00C3FF),
            hex(0x00C3FF),
            hex(0x0076FF),
            hex(0xADABAB),
            hex(0xBDB76B),
            hex(0xFB4544),
            hex(0x00C3FF),
            hex(0x8D80D3),
            hex(0x11A243),
            hex(0x4EC9B0),
            hex(0xE5A0D9),
        ]
    );
    assert_eq!(
        light.syntax.map(Option::unwrap),
        [
            roles_of(BuiltinTheme::Light, &defaults).text(),
            hex(0x7E3B00),
            hex(0x787600),
            hex(0x787600),
            hex(0x34C200),
            hex(0x817F7F),
            hex(0xBDB76B),
            hex(0xFB4544),
            hex(0x00C3FF),
            hex(0x8D80D3),
            hex(0x11A243),
            hex(0x00796B),
            hex(0xAD1457),
        ]
    );

    for builtin in [
        BuiltinTheme::HighContrastWhite,
        BuiltinTheme::HighContrastBlack,
    ] {
        let r = roles_of(builtin, &defaults);
        let c = content_of(builtin, &defaults);
        assert_eq!(c.syntax[0], Some(r.text()));
        assert_ne!(
            c.syntax_colour(SyntaxRole::DrawingX),
            c.syntax_colour(SyntaxRole::DrawingY)
        );
        for colour in c.syntax.into_iter().flatten() {
            assert!(
                colour.contrast_ratio(r.field()) >= 4.5,
                "{} {}",
                builtin.id(),
                colour.to_hex()
            );
        }
    }

    let blue_choice = ThemeChoice {
        accents: vec!["dark=blue".to_owned()],
        ..ThemeChoice::default()
    };
    let blue = content_of(BuiltinTheme::Dark, &blue_choice);
    let blue_accent = roles_of(BuiltinTheme::Dark, &blue_choice).accent();
    assert_eq!(blue.audio.waveform_selected, Some(blue_accent));
    assert_eq!(
        blue.audio.selection_background,
        Some(blue_accent.with_alpha(0x37))
    );
    assert_eq!(
        blue.grid.comparison_selection,
        Some(blue_accent.with_alpha(75))
    );
    assert_eq!(blue.audio.background, dark.audio.background);
    assert_eq!(blue.audio.cursor, dark.audio.cursor);
    assert_eq!(blue.grid.comparison, dark.grid.comparison);

    for builtin in [
        BuiltinTheme::Light,
        BuiltinTheme::HighContrastWhite,
        BuiltinTheme::HighContrastBlack,
    ] {
        let c = content_of(builtin, &defaults);
        let min_waveform = if builtin.theme_type().is_high_contrast() {
            4.5
        } else {
            3.0
        };
        assert!(
            c.audio.waveform.contrast_ratio(c.audio.background) >= min_waveform,
            "{}",
            builtin.id()
        );
        assert!(
            c.audio
                .timescale_text
                .contrast_ratio(c.audio.timescale_background)
                >= 4.5,
            "{}",
            builtin.id()
        );
        assert!(
            c.audio.cursor.contrast_ratio(c.audio.background) >= 3.0,
            "{}",
            builtin.id()
        );
    }
}

// parity: ThemeTests::portColoursTellTypesApartExceptInHighContrast
#[test]
fn port_colours_tell_types_apart_except_in_high_contrast() {
    let defaults = ThemeChoice::default();
    for builtin in BuiltinTheme::ALL {
        let r = roles_of(builtin, &defaults);
        let c = content_of(builtin, &defaults);
        let mut distinct = BTreeSet::new();
        for colour in c.ports {
            assert!(
                colour.contrast_ratio(r.field()) >= 3.0,
                "{} {}",
                builtin.id(),
                colour.to_hex()
            );
            distinct.insert(colour.0);
        }
        let expected = if builtin.theme_type().is_high_contrast() {
            1
        } else {
            c.ports.len()
        };
        assert_eq!(distinct.len(), expected, "{}", builtin.id());
    }
}

// parity: ThemeTests::profilePreviewAndPalette
#[test]
fn profile_preview_and_palette() {
    let manager = ThemeManager::new();
    manager.use_settings(Some(BTreeMap::new()));
    manager.reset_counters();

    assert_eq!(manager.current().palette.window, hex(0x1E2127));
    assert_eq!(manager.current().palette.highlight, hex(0x9CDBC9));
    assert_eq!(
        manager.current().palette.disabled_window_text,
        hex(0x737B85)
    );

    manager.set_setting("audio.spectrumOn", ThemeSettingValue::Bool(true));
    assert_eq!(manager.changed_count(), 0);

    manager.set_setting(
        ACCENTS_SETTING,
        ThemeSettingValue::List(vec!["dark=gold".to_owned()]),
    );
    assert_eq!(manager.changed_count(), 1);
    let gold_accent = builtin_resolved(
        BuiltinTheme::Dark,
        &ThemePicks {
            accent: "gold".to_owned(),
            ..ThemePicks::default()
        },
    )
    .roles
    .accent();
    assert_eq!(manager.current().palette.accent, gold_accent);

    let mut preview = BTreeMap::new();
    preview.insert(
        THEME_SETTING.to_owned(),
        ThemeSettingValue::Text("light".to_owned()),
    );
    preview.insert(
        FOLLOW_SYSTEM_SETTING.to_owned(),
        ThemeSettingValue::Bool(false),
    );
    manager.preview(preview);
    assert_eq!(manager.current().id, BuiltinTheme::Light.id());
    assert_eq!(manager.current().palette.window, hex(0xFFFFFF));
    assert_eq!(manager.setting(THEME_SETTING), None);

    manager.end_preview();
    assert_eq!(manager.current().id, BuiltinTheme::Dark.id());
    assert_eq!(manager.current().palette.window, hex(0x1E2127));
    assert_eq!(manager.current().resolved.roles.accent(), gold_accent);

    manager.use_settings(None);
    assert_eq!(manager.current().resolved.roles.accent(), hex(0x9CDBC9));
}

// parity: ThemeTests::panelFocusMarkContrast
#[test]
fn panel_focus_mark_contrast() {
    let check = |builtin: BuiltinTheme, r: &Roles, accent: &str| {
        for (name, surface) in [
            ("field", r.field()),
            ("raised", r.raised()),
            ("panel", r.panel()),
            ("background", r.background()),
        ] {
            let ratio = r.accent().contrast_ratio(surface);
            assert!(
                ratio >= 3.0,
                "{} {accent} on {name}: {ratio:.2}",
                builtin.id()
            );
        }
    };
    for builtin in [BuiltinTheme::Light, BuiltinTheme::Dark] {
        let file = builtin_file(builtin);
        for accent in &file.accents {
            let choice = ThemeChoice {
                accents: vec![format!("{}={}", builtin.id(), accent.id)],
                ..ThemeChoice::default()
            };
            check(builtin, &roles_of(builtin, &choice), &accent.id);
        }
    }
    let defaults = ThemeChoice::default();
    for builtin in [
        BuiltinTheme::HighContrastWhite,
        BuiltinTheme::HighContrastBlack,
    ] {
        let r = roles_of(builtin, &defaults);
        let expected = if builtin == BuiltinTheme::HighContrastBlack {
            hex(0xFFFF00)
        } else {
            hex(0x0037B3)
        };
        assert_eq!(r.accent(), expected);
        check(builtin, &r, "accent pick");
    }
}

#[test]
fn scheme_cache_rejects_oversized_and_symlink_files() {
    let dir = TempDir::new();
    let big = dir.join("big.txt");
    fs::write(&big, vec![b'a'; 128]).unwrap();
    assert_eq!(read_cached_scheme(&big), SystemColorScheme::Unknown);

    let cache = dir.join("scheme.txt");
    assert!(write_cached_scheme(&cache, SystemColorScheme::Light));
    assert_eq!(read_cached_scheme(&cache), SystemColorScheme::Light);
    assert!(write_cached_scheme(&cache, SystemColorScheme::Dark));
    assert_eq!(read_cached_scheme(&cache), SystemColorScheme::Dark);
    assert!(!write_cached_scheme(&cache, SystemColorScheme::Unknown));

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let outside = dir.join("outside.txt");
        fs::write(&outside, b"light\n").unwrap();
        let link = dir.join("link.txt");
        symlink(&outside, &link).unwrap();
        assert_eq!(read_cached_scheme(&link), SystemColorScheme::Unknown);
        assert!(!write_cached_scheme(&link, SystemColorScheme::Dark));
        assert_eq!(fs::read(&outside).unwrap(), b"light\n");
    }
}
