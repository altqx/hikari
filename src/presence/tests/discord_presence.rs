use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::rc::Rc;

use hikari_presence::{
    Activity, Choices, DEFAULT_CLIENT_ID, DiscordPresence, IpcConnection, IpcMessage, IpcTransport,
    MAX_PAYLOAD, Opcode, PresenceConfig, ProjectChoice, ProjectChoiceKind, ReadStatus, Scene,
    TabState, WorkspacePresenceState, compose, decode, default_candidates, encode, episode_in,
    shown_activity,
};
use hikari_settings::{MemoryStorage, SettingValue, Settings};
use serde_json::{Map, Value, json};

#[derive(Default)]
struct FakeDiscordState {
    listening: bool,
    answer_handshake: bool,
    connections: usize,
    client_connected: bool,
    server_to_client: Vec<u8>,
    client_to_server: Vec<u8>,
    received: Vec<IpcMessage>,
    dropped_by_server: bool,
}

impl FakeDiscordState {
    fn new() -> Rc<RefCell<Self>> {
        Rc::new(RefCell::new(Self {
            listening: false,
            answer_handshake: true,
            connections: 0,
            client_connected: false,
            server_to_client: Vec::new(),
            client_to_server: Vec::new(),
            received: Vec::new(),
            dropped_by_server: false,
        }))
    }

    fn activities(&self) -> Vec<Map<String, Value>> {
        self.received
            .iter()
            .filter(|m| {
                m.opcode == Opcode::Frame
                    && m.payload.get("cmd").and_then(Value::as_str) == Some("SET_ACTIVITY")
            })
            .map(|m| {
                m.payload
                    .get("args")
                    .and_then(Value::as_object)
                    .and_then(|a| a.get("activity"))
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default()
            })
            .collect()
    }

    fn send(&mut self, opcode: Opcode, payload: Map<String, Value>) {
        self.server_to_client
            .extend_from_slice(&encode(opcode, &payload));
    }
}

struct FakeDiscordTransport {
    state: Rc<RefCell<FakeDiscordState>>,
}

struct FakeDiscordConnection {
    state: Rc<RefCell<FakeDiscordState>>,
    closed: bool,
}

impl IpcConnection for FakeDiscordConnection {
    fn write_frame(&mut self, bytes: &[u8]) -> io::Result<()> {
        if self.closed {
            return Err(io::Error::new(io::ErrorKind::BrokenPipe, "closed"));
        }
        let mut s = self.state.borrow_mut();
        if s.dropped_by_server {
            return Err(io::Error::new(io::ErrorKind::BrokenPipe, "dropped"));
        }
        s.client_to_server.extend_from_slice(bytes);
        loop {
            let mut broken = false;
            let msg = decode(&mut s.client_to_server, &mut broken);
            assert!(!broken, "client sent broken IPC frame");
            let Some(msg) = msg else {
                break;
            };
            let is_handshake = msg.opcode == Opcode::Handshake;
            s.received.push(msg);
            if is_handshake && s.answer_handshake {
                let mut ready = Map::new();
                ready.insert("cmd".into(), json!("DISPATCH"));
                ready.insert("evt".into(), json!("READY"));
                ready.insert("data".into(), json!({ "v": 1 }));
                s.send(Opcode::Frame, ready);
            }
        }
        Ok(())
    }

    fn read_available(&mut self, out: &mut Vec<u8>) -> io::Result<ReadStatus> {
        if self.closed {
            return Ok(ReadStatus::Eof);
        }
        let mut s = self.state.borrow_mut();
        if s.dropped_by_server {
            self.closed = true;
            s.client_connected = false;
            return Ok(ReadStatus::Eof);
        }
        if s.server_to_client.is_empty() {
            return Ok(ReadStatus::WouldBlock);
        }
        let n = s.server_to_client.len();
        out.append(&mut s.server_to_client);
        Ok(ReadStatus::Bytes(n))
    }

    fn close(&mut self) {
        if !self.closed {
            self.closed = true;
            self.state.borrow_mut().client_connected = false;
        }
    }
}

impl IpcTransport for FakeDiscordTransport {
    fn connect(&mut self, candidates: &[String]) -> Option<Box<dyn IpcConnection>> {
        if candidates.is_empty() {
            return None;
        }
        let mut s = self.state.borrow_mut();
        if !s.listening {
            return None;
        }
        s.connections += 1;
        s.client_connected = true;
        s.dropped_by_server = false;
        s.server_to_client.clear();
        s.client_to_server.clear();
        Some(Box::new(FakeDiscordConnection {
            state: Rc::clone(&self.state),
            closed: false,
        }))
    }
}

const START_MS: i64 = 1_793_610_000_000;

fn make_config(now_ms: Rc<Cell<i64>>, update_gap_ms: i64) -> PresenceConfig {
    PresenceConfig {
        client_id: String::from("123456789"),
        candidates: vec![String::from("fake-discord-ipc-0")],
        retry_ms: 50,
        update_gap_ms,
        minute_ms: 60 * 1000,
        handshake_timeout_ms: 5000,
        pid: 4242,
        now_ms: Box::new(move || now_ms.get()),
    }
}

fn tab(file_name: &str, id: u64) -> TabState {
    TabState {
        open: true,
        id,
        file_name: file_name.to_owned(),
        title: String::new(),
        project_name: String::new(),
    }
}

fn sample_scene(file_name: &str) -> Scene {
    Scene {
        tab_open: true,
        layout_mode: String::from("Timing"),
        activity: None,
        file_name: file_name.to_owned(),
        title: String::from("Show title"),
        project_name: String::from("Show S1"),
        project: ProjectChoice::default(),
        plugin_text: String::new(),
        idle: false,
        since: Some(100),
    }
}

fn field<'a>(activity: &'a Map<String, Value>, name: &str) -> &'a str {
    activity
        .get(name)
        .and_then(Value::as_str)
        .unwrap_or_default()
}

fn small_image(activity: &Map<String, Value>) -> &str {
    activity
        .get("assets")
        .and_then(Value::as_object)
        .and_then(|a| a.get("small_image"))
        .and_then(Value::as_str)
        .unwrap_or_default()
}

fn compact_json(obj: &Map<String, Value>) -> String {
    serde_json::to_string(&Value::Object(obj.clone())).expect("serialize")
}

// parity: DiscordPresenceTest::framesRoundTrip
#[test]
fn frames_round_trip() {
    let mut payload = Map::new();
    payload.insert("cmd".into(), json!("SET_ACTIVITY"));
    let mut buffer = encode(Opcode::Frame, &payload);
    let json_len = serde_json::to_vec(&Value::Object(payload.clone()))
        .expect("json")
        .len();
    assert_eq!(buffer.len(), 8 + json_len);
    assert_eq!(buffer[0], 1);

    let mut partial = buffer[..buffer.len() - 1].to_vec();
    let mut broken = true;
    assert!(decode(&mut partial, &mut broken).is_none());
    assert!(!broken);

    buffer.extend_from_slice(&encode(Opcode::Ping, &Map::new()));
    let first = decode(&mut buffer, &mut broken).expect("first frame");
    assert!(!broken);
    assert_eq!(first.opcode, Opcode::Frame);
    assert_eq!(first.payload, payload);
    let second = decode(&mut buffer, &mut broken).expect("second frame");
    assert!(!broken);
    assert_eq!(second.opcode, Opcode::Ping);
    assert!(buffer.is_empty());

    let mut huge = encode(Opcode::Frame, &Map::new());
    huge[4..8].copy_from_slice(&((MAX_PAYLOAD as u32) + 1).to_le_bytes());
    assert!(decode(&mut huge, &mut broken).is_none());
    assert!(broken);

    let mut not_json = vec![1, 0, 0, 0, 3, 0, 0, 0, b'a', b'b', b'c'];
    assert!(decode(&mut not_json, &mut broken).is_none());
    assert!(broken);
}

// parity: DiscordPresenceTest::candidatesCoverEachPlatform
#[test]
fn candidates_cover_each_platform() {
    let mut env = BTreeMap::new();
    env.insert("XDG_RUNTIME_DIR".into(), "/run/user/1000".into());
    env.insert("TMPDIR".into(), "/tmp/".into());
    let candidates = default_candidates(&env);
    #[cfg(windows)]
    {
        assert_eq!(candidates.len(), 10);
        assert_eq!(
            candidates.first().map(String::as_str),
            Some(r"\\.\pipe\discord-ipc-0")
        );
        assert_eq!(
            candidates.last().map(String::as_str),
            Some(r"\\.\pipe\discord-ipc-9")
        );
    }
    #[cfg(not(windows))]
    {
        assert_eq!(
            candidates.first().map(String::as_str),
            Some("/run/user/1000/discord-ipc-0")
        );
        for path in [
            "/run/user/1000/discord-ipc-9",
            "/run/user/1000/app/com.discordapp.Discord/discord-ipc-0",
            "/run/user/1000/snap.discord/discord-ipc-0",
            "/tmp/discord-ipc-0",
        ] {
            assert!(candidates.iter().any(|c| c == path), "missing {path}");
        }
        assert_eq!(
            candidates
                .iter()
                .filter(|c| c.as_str() == "/tmp/discord-ipc-0")
                .count(),
            1
        );
    }
}

// parity: DiscordPresenceTest::theBuildCarriesTheHikariSubApplication
#[test]
fn the_build_carries_the_hikari_sub_application() {
    assert_eq!(DEFAULT_CLIENT_ID, "1566681222510411967");
}

// parity: DiscordPresenceTest::offByDefault
#[test]
fn off_by_default() {
    let discord = FakeDiscordState::new();
    discord.borrow_mut().listening = true;
    let settings = Rc::new(RefCell::new(Settings::new(MemoryStorage::default())));
    assert!(!settings.borrow().boolean("privacy.discordPresence"));
    assert!(!settings.borrow().boolean("privacy.discordFileName"));
    let now = Rc::new(Cell::new(START_MS));
    let mut presence = DiscordPresence::new(
        Rc::clone(&settings),
        make_config(Rc::clone(&now), 0),
        FakeDiscordTransport {
            state: Rc::clone(&discord),
        },
    );
    now.set(now.get() + 200);
    presence.tick();
    assert_eq!(discord.borrow().connections, 0);
    assert!(presence.activity().is_empty());
}

// parity: DiscordPresenceTest::showsTheModeAfterTheHandshake
#[test]
fn shows_the_mode_after_the_handshake() {
    let discord = FakeDiscordState::new();
    discord.borrow_mut().listening = true;
    let settings = Rc::new(RefCell::new(Settings::new(MemoryStorage::default())));
    let now = Rc::new(Cell::new(START_MS));
    let mut presence = DiscordPresence::new(
        Rc::clone(&settings),
        make_config(Rc::clone(&now), 0),
        FakeDiscordTransport {
            state: Rc::clone(&discord),
        },
    );
    presence.set_mode("Timing");
    presence.set_tab(tab("episode01.ass", 1));
    let before = now.get() / 1000;
    let _ = settings
        .borrow_mut()
        .set("privacy.discordPresence", SettingValue::Bool(true));
    presence.setting_changed("privacy.discordPresence");
    presence.tick();

    let state = discord.borrow();
    let activities = state.activities();
    assert_eq!(activities.len(), 1);
    let handshake = &state.received[0];
    assert_eq!(handshake.opcode, Opcode::Handshake);
    assert_eq!(handshake.payload.get("v"), Some(&json!(1)));
    assert_eq!(
        handshake.payload.get("client_id"),
        Some(&json!("123456789"))
    );

    let set = &state.received[1];
    assert_eq!(set.payload["args"]["pid"], 4242);
    assert!(!set.payload["nonce"].as_str().unwrap_or("").is_empty());

    let a = &activities[0];
    assert_eq!(field(a, "details"), "Editing subtitles");
    assert_eq!(field(a, "state"), "Timing");
    let start = a["timestamps"]["start"].as_i64().expect("start");
    assert_eq!(start, before);
    let assets = a["assets"].as_object().expect("assets");
    assert_eq!(assets["large_image"], "hikari");
    assert_eq!(assets["small_image"], "timing");
    assert_eq!(assets["small_text"], "Timing");
    assert_eq!(
        a["buttons"],
        json!([{ "label": "Get HikariSub", "url": "https://hikarisub.org" }])
    );
    assert!(!compact_json(a).contains("episode01"));
}

// parity: DiscordPresenceTest::eachModeHasItsImage
#[test]
fn each_mode_has_its_image() {
    let cases = [
        ("Editing", "editing"),
        ("Timing", "timing"),
        ("Translation", "translation"),
        ("Typesetting", "typesetting"),
        ("Karaoke", "karaoke"),
        ("Mine", "editing"),
    ];
    for (preset, image) in cases {
        let discord = FakeDiscordState::new();
        let settings = Rc::new(RefCell::new(Settings::new(MemoryStorage::default())));
        let _ = settings
            .borrow_mut()
            .set("privacy.discordPresence", SettingValue::Bool(true));
        let now = Rc::new(Cell::new(START_MS));
        let mut presence = DiscordPresence::new(
            Rc::clone(&settings),
            make_config(now, 0),
            FakeDiscordTransport { state: discord },
        );
        presence.set_tab(tab("", 1));
        presence.set_mode(preset);
        assert_eq!(small_image(&presence.activity()), image, "preset={preset}");
    }
}

// parity: DiscordPresenceTest::theFileNameNeedsItsOwnOptIn
#[test]
fn the_file_name_needs_its_own_opt_in() {
    let discord = FakeDiscordState::new();
    discord.borrow_mut().listening = true;
    let settings = Rc::new(RefCell::new(Settings::new(MemoryStorage::default())));
    let _ = settings
        .borrow_mut()
        .set("privacy.discordPresence", SettingValue::Bool(true));
    let now = Rc::new(Cell::new(START_MS));
    let mut presence = DiscordPresence::new(
        Rc::clone(&settings),
        make_config(Rc::clone(&now), 0),
        FakeDiscordTransport {
            state: Rc::clone(&discord),
        },
    );
    presence.set_mode("Karaoke");
    presence.set_tab(tab("episode01.ass", 1));
    presence.tick();
    assert!(!compact_json(discord.borrow().activities().last().unwrap()).contains("episode01"));

    let _ = settings
        .borrow_mut()
        .set("privacy.discordFileName", SettingValue::Bool(true));
    presence.setting_changed("privacy.discordFileName");
    presence.tick();
    assert_eq!(
        field(discord.borrow().activities().last().unwrap(), "state"),
        "Karaoke · episode01.ass"
    );

    presence.set_tab(tab("", 1));
    presence.tick();
    assert_eq!(
        field(discord.borrow().activities().last().unwrap(), "state"),
        "Karaoke"
    );

    presence.set_tab(tab(&"x".repeat(300), 1));
    presence.tick();
    assert_eq!(
        field(discord.borrow().activities().last().unwrap(), "state")
            .chars()
            .count(),
        128
    );
}

// parity: DiscordPresenceTest::turningItOffClearsAtOnce
#[test]
fn turning_it_off_clears_at_once() {
    let discord = FakeDiscordState::new();
    discord.borrow_mut().listening = true;
    let settings = Rc::new(RefCell::new(Settings::new(MemoryStorage::default())));
    let _ = settings
        .borrow_mut()
        .set("privacy.discordPresence", SettingValue::Bool(true));
    let now = Rc::new(Cell::new(START_MS));
    let mut presence = DiscordPresence::new(
        Rc::clone(&settings),
        make_config(Rc::clone(&now), 60 * 1000),
        FakeDiscordTransport {
            state: Rc::clone(&discord),
        },
    );
    presence.tick();
    assert_eq!(discord.borrow().activities().len(), 1);

    let _ = settings
        .borrow_mut()
        .set("privacy.discordPresence", SettingValue::Bool(false));
    presence.setting_changed("privacy.discordPresence");
    assert_eq!(discord.borrow().activities().len(), 2);
    assert!(discord.borrow().activities().last().unwrap().is_empty());
    assert!(!discord.borrow().client_connected);
    now.set(now.get() + 200);
    presence.tick();
    assert_eq!(discord.borrow().connections, 1);
    assert!(presence.activity().is_empty());
}

// parity: DiscordPresenceTest::updatesAreRateLimited
#[test]
fn updates_are_rate_limited() {
    let discord = FakeDiscordState::new();
    discord.borrow_mut().listening = true;
    let settings = Rc::new(RefCell::new(Settings::new(MemoryStorage::default())));
    let _ = settings
        .borrow_mut()
        .set("privacy.discordPresence", SettingValue::Bool(true));
    let now = Rc::new(Cell::new(START_MS));
    let mut presence = DiscordPresence::new(
        Rc::clone(&settings),
        make_config(Rc::clone(&now), 600),
        FakeDiscordTransport {
            state: Rc::clone(&discord),
        },
    );
    presence.set_tab(tab("", 1));
    presence.tick();
    assert_eq!(discord.borrow().activities().len(), 1);

    for mode in ["Timing", "Typesetting", "Translation", "Karaoke"] {
        presence.set_mode(mode);
    }
    now.set(now.get() + 300);
    presence.tick();
    assert_eq!(discord.borrow().activities().len(), 1);

    now.set(now.get() + 300);
    presence.tick();
    assert_eq!(discord.borrow().activities().len(), 2);
    assert_eq!(
        field(discord.borrow().activities().last().unwrap(), "state"),
        "Karaoke"
    );

    presence.set_mode("Karaoke");
    now.set(now.get() + 800);
    presence.tick();
    assert_eq!(discord.borrow().activities().len(), 2);
}

// parity: DiscordPresenceTest::waitsForDiscordToStart
#[test]
fn waits_for_discord_to_start() {
    let discord = FakeDiscordState::new();
    let settings = Rc::new(RefCell::new(Settings::new(MemoryStorage::default())));
    let _ = settings
        .borrow_mut()
        .set("privacy.discordPresence", SettingValue::Bool(true));
    let now = Rc::new(Cell::new(START_MS));
    let mut presence = DiscordPresence::new(
        Rc::clone(&settings),
        make_config(Rc::clone(&now), 0),
        FakeDiscordTransport {
            state: Rc::clone(&discord),
        },
    );
    now.set(now.get() + 200);
    presence.tick();
    assert!(!presence.connected());

    discord.borrow_mut().listening = true;
    now.set(now.get() + 50);
    presence.tick();
    assert_eq!(discord.borrow().activities().len(), 1);
    assert!(presence.connected());
}

// parity: DiscordPresenceTest::reconnectsWhenDiscordRestarts
#[test]
fn reconnects_when_discord_restarts() {
    let discord = FakeDiscordState::new();
    discord.borrow_mut().listening = true;
    let settings = Rc::new(RefCell::new(Settings::new(MemoryStorage::default())));
    let _ = settings
        .borrow_mut()
        .set("privacy.discordPresence", SettingValue::Bool(true));
    let now = Rc::new(Cell::new(START_MS));
    let mut presence = DiscordPresence::new(
        Rc::clone(&settings),
        make_config(Rc::clone(&now), 0),
        FakeDiscordTransport {
            state: Rc::clone(&discord),
        },
    );
    presence.tick();
    assert_eq!(discord.borrow().activities().len(), 1);

    discord.borrow_mut().dropped_by_server = true;
    presence.tick();
    assert!(!presence.connected());
    now.set(now.get() + 50);
    presence.tick();
    assert_eq!(discord.borrow().connections, 2);
    assert_eq!(discord.borrow().activities().len(), 2);

    let mut close_payload = Map::new();
    close_payload.insert("code".into(), json!(1000));
    discord.borrow_mut().send(Opcode::Close, close_payload);
    presence.tick();
    assert!(!presence.connected());
    now.set(now.get() + 50);
    presence.tick();
    assert_eq!(discord.borrow().connections, 3);
    assert_eq!(discord.borrow().activities().len(), 3);
}

// parity: DiscordPresenceTest::answersPings
#[test]
fn answers_pings() {
    let discord = FakeDiscordState::new();
    discord.borrow_mut().listening = true;
    let settings = Rc::new(RefCell::new(Settings::new(MemoryStorage::default())));
    let _ = settings
        .borrow_mut()
        .set("privacy.discordPresence", SettingValue::Bool(true));
    let now = Rc::new(Cell::new(START_MS));
    let mut presence = DiscordPresence::new(
        Rc::clone(&settings),
        make_config(Rc::clone(&now), 0),
        FakeDiscordTransport {
            state: Rc::clone(&discord),
        },
    );
    presence.tick();
    assert_eq!(discord.borrow().activities().len(), 1);

    let mut ping = Map::new();
    ping.insert("n".into(), json!(7));
    discord.borrow_mut().send(Opcode::Ping, ping.clone());
    presence.tick();
    assert!(
        discord
            .borrow()
            .received
            .iter()
            .any(|m| m.opcode == Opcode::Pong && m.payload == ping)
    );
}

// parity: DiscordPresenceTest::givesUpOnASilentServer
#[test]
fn gives_up_on_a_silent_server() {
    let discord = FakeDiscordState::new();
    {
        let mut s = discord.borrow_mut();
        s.listening = true;
        s.answer_handshake = false;
    }
    let settings = Rc::new(RefCell::new(Settings::new(MemoryStorage::default())));
    let _ = settings
        .borrow_mut()
        .set("privacy.discordPresence", SettingValue::Bool(true));
    let now = Rc::new(Cell::new(START_MS));
    let mut presence = DiscordPresence::new(
        Rc::clone(&settings),
        make_config(Rc::clone(&now), 0),
        FakeDiscordTransport {
            state: Rc::clone(&discord),
        },
    );
    assert_eq!(discord.borrow().connections, 1);
    now.set(now.get() + 5000);
    presence.tick();
    now.set(now.get() + 50);
    presence.tick();
    assert_eq!(discord.borrow().connections, 2);
    assert!(discord.borrow().activities().is_empty());
}

// parity: DiscordPresenceTest::clearsWhenClosed
#[test]
fn clears_when_closed() {
    let discord = FakeDiscordState::new();
    discord.borrow_mut().listening = true;
    let settings = Rc::new(RefCell::new(Settings::new(MemoryStorage::default())));
    let _ = settings
        .borrow_mut()
        .set("privacy.discordPresence", SettingValue::Bool(true));
    let now = Rc::new(Cell::new(START_MS));
    {
        let mut presence = DiscordPresence::new(
            Rc::clone(&settings),
            make_config(Rc::clone(&now), 0),
            FakeDiscordTransport {
                state: Rc::clone(&discord),
            },
        );
        presence.tick();
        assert_eq!(discord.borrow().activities().len(), 1);
    }
    assert_eq!(discord.borrow().activities().len(), 2);
    assert!(discord.borrow().activities().last().unwrap().is_empty());
    assert!(!discord.borrow().client_connected);
}

// parity: DiscordPresenceTest::quietWithoutDiscord
#[test]
fn quiet_without_discord() {
    let discord = FakeDiscordState::new();
    let settings = Rc::new(RefCell::new(Settings::new(MemoryStorage::default())));
    let _ = settings
        .borrow_mut()
        .set("privacy.discordPresence", SettingValue::Bool(true));
    let now = Rc::new(Cell::new(START_MS));
    let mut cfg = make_config(Rc::clone(&now), 0);
    cfg.candidates = vec![String::from("none-0"), String::from("none-1")];
    cfg.retry_ms = 20;
    let mut presence = DiscordPresence::new(
        Rc::clone(&settings),
        cfg,
        FakeDiscordTransport { state: discord },
    );
    for _ in 0..15 {
        now.set(now.get() + 20);
        presence.tick();
    }
    assert!(!presence.connected());
    let _ = settings
        .borrow_mut()
        .set("privacy.discordPresence", SettingValue::Bool(false));
    presence.setting_changed("privacy.discordPresence");
    assert!(!presence.enabled());
}

// parity: DiscordPresenceTest::theStandardStateJoinsWhatTheUserAllows
#[test]
fn the_standard_state_joins_what_the_user_allows() {
    let mut c = Choices::default();
    let s = sample_scene("[Team] Show - 03.ass");
    assert_eq!(field(&compose(&c, &s), "state"), "Timing");
    c.file_name = true;
    c.project_name = true;
    assert_eq!(
        field(&compose(&c, &s), "state"),
        "Timing · [Team] Show - 03.ass · Show S1"
    );
    c.mode = false;
    assert_eq!(
        field(&compose(&c, &s), "state"),
        "[Team] Show - 03.ass · Show S1"
    );
    c.file_name = false;
    c.project_name = false;
    assert!(!compose(&c, &s).contains_key("state"));
    assert_eq!(field(&compose(&c, &s), "details"), "Editing subtitles");
}

// parity: DiscordPresenceTest::ownTextFillsOnlyAllowedPlaceholders
#[test]
fn own_text_fills_only_allowed_placeholders() {
    let mut c = Choices {
        own_text: true,
        details: String::from("{show} ep {episode}"),
        state: String::from("{mode} {file} {project} {title} {unknown}"),
        ..Choices::default()
    };
    let s = sample_scene("[Team] Show - 03.ass");
    let a = compose(&c, &s);
    assert_eq!(field(&a, "details"), "Show title ep");
    assert_eq!(field(&a, "state"), "Timing   Show title {unknown}");
    c.file_name = true;
    c.project_name = true;
    let a = compose(&c, &s);
    assert_eq!(field(&a, "details"), "Show title ep 03");
    assert_eq!(
        field(&a, "state"),
        "Timing [Team] Show - 03.ass Show S1 Show title {unknown}"
    );
}

// parity: DiscordPresenceTest::ownLinesAreCutAndShortOnesLeftOut
#[test]
fn own_lines_are_cut_and_short_ones_left_out() {
    let c = Choices {
        own_text: true,
        details: String::from("{file}x"),
        state: "y".repeat(200),
        ..Choices::default()
    };
    let a = compose(&c, &sample_scene("[Team] Show - 03.ass"));
    assert!(!a.contains_key("details"));
    let state = field(&a, "state");
    assert_eq!(state.chars().count(), 128);
    assert!(state.ends_with('\u{2026}'));
}

// parity: DiscordPresenceTest::findsTheEpisode
#[test]
fn finds_the_episode() {
    assert_eq!(episode_in("[Group] Show - 03 [1080p].ass"), "03");
    assert_eq!(episode_in("Show E12.ass"), "12");
    assert_eq!(episode_in("Show.S01E07.ass"), "07");
    assert_eq!(episode_in("Movie 2024.ass"), "");
    assert_eq!(episode_in("Episode.ass"), "");
}

// parity: DiscordPresenceTest::pluginTextShowsOnlyInItsPlaceholder
#[test]
fn plugin_text_shows_only_in_its_placeholder() {
    let mut c = Choices::default();
    let mut s = sample_scene("[Team] Show - 03.ass");
    s.plugin_text = String::from("Ep 5 of 12");
    assert!(!compact_json(&compose(&c, &s)).contains("Ep 5"));
    c.own_text = true;
    c.details = String::from("Tracker: {plugin}");
    assert_eq!(field(&compose(&c, &s), "details"), "Tracker: Ep 5 of 12");
}

// parity: DiscordPresenceTest::buttonsFollowTheirRows
#[test]
fn buttons_follow_their_rows() {
    let mut c = Choices {
        link: true,
        link_label: String::from("Our fansub team and all its many shows"),
        link_url: String::from("http://example.org"),
        ..Choices::default()
    };
    let s = sample_scene("[Team] Show - 03.ass");
    let buttons = compose(&c, &s)["buttons"].as_array().cloned().unwrap();
    assert_eq!(buttons.len(), 1);

    c.link_url = String::from("https://example.org/team");
    let buttons = compose(&c, &s)["buttons"].as_array().cloned().unwrap();
    assert_eq!(buttons.len(), 2);
    assert_eq!(buttons[1]["label"].as_str().unwrap().chars().count(), 32);
    assert_eq!(buttons[1]["url"], "https://example.org/team");

    c.get_button = false;
    c.link = false;
    assert!(!compose(&c, &s).contains_key("buttons"));
}

// parity: DiscordPresenceTest::homeHasNoSmallImage
#[test]
fn home_has_no_small_image() {
    let mut c = Choices::default();
    let a = compose(&c, &Scene::default());
    assert_eq!(field(&a, "details"), "In HikariSub");
    assert_eq!(field(&a, "state"), "Home");
    assert!(small_image(&a).is_empty());
    c.mode_icon = false;
    assert!(small_image(&compose(&c, &sample_scene("[Team] Show - 03.ass"))).is_empty());
}

// parity: DiscordPresenceTest::idleShowsClearsOrKeeps
#[test]
fn idle_shows_clears_or_keeps() {
    let mut c = Choices::default();
    let mut s = sample_scene("[Team] Show - 03.ass");
    s.idle = true;
    let idle = compose(&c, &s);
    assert_eq!(field(&idle, "details"), "Idle");
    assert!(!idle.contains_key("state"));
    assert!(!idle.contains_key("timestamps"));
    assert!(small_image(&idle).is_empty());

    c.idle = String::from("clear");
    assert!(compose(&c, &s).is_empty());

    c.idle = String::from("keep");
    assert_eq!(field(&compose(&c, &s), "state"), "Timing");
}

// parity: DiscordPresenceTest::aProjectHidesOrSetsItsText
#[test]
fn a_project_hides_or_sets_its_text() {
    let c = Choices::default();
    let mut s = sample_scene("[Team] Show - 03.ass");
    s.project.kind = ProjectChoiceKind::Hide;
    assert!(compose(&c, &s).is_empty());

    s.project = ProjectChoice {
        kind: ProjectChoiceKind::Own,
        show: String::from("Secret show"),
        details: String::from("Working on {show}"),
        state: String::new(),
    };
    let a = compose(&c, &s);
    assert_eq!(field(&a, "details"), "Working on Secret show");
    assert_eq!(field(&a, "state"), "Timing");
}

// parity: DiscordPresenceTest::activitiesShowInOrderAndCanBeUnticked
#[test]
fn activities_show_in_order_and_can_be_unticked() {
    let mut c = Choices {
        activities: vec![
            "watching".into(),
            "effects".into(),
            "styling".into(),
            "spelling".into(),
            "reviewing".into(),
            "exporting".into(),
        ],
        ..Choices::default()
    };
    assert_eq!(
        shown_activity(&c, |a| matches!(a, Activity::Exporting | Activity::Styling)),
        Some(Activity::Styling)
    );
    assert_eq!(shown_activity(&c, |a| a == Activity::Agent), None);
    c.activities.retain(|a| a != "styling");
    assert_eq!(
        shown_activity(&c, |a| matches!(a, Activity::Exporting | Activity::Styling)),
        Some(Activity::Exporting)
    );
    let mut s = sample_scene("[Team] Show - 03.ass");
    s.activity = Some(Activity::Spelling);
    let a = compose(&c, &s);
    assert_eq!(field(&a, "state"), "Spell-checking");
    assert_eq!(small_image(&a), "spelling");
}

// parity: DiscordPresenceTest::theAgentIsOffByDefaultAndTheRestOn
#[test]
fn the_agent_is_off_by_default_and_the_rest_on() {
    let settings = Settings::new(MemoryStorage::default());
    let c = Choices::from_settings(&settings);
    assert_eq!(
        c.activities,
        vec![
            "watching",
            "effects",
            "styling",
            "spelling",
            "reviewing",
            "exporting"
        ]
    );
    assert!(c.mode && c.mode_icon && c.get_button);
    assert!(!c.file_name && !c.project_name && !c.own_text && !c.link);
    assert_eq!(c.time, "started");
    assert_eq!(c.idle, "idle");
    assert_eq!(settings.integer("privacy.discordIdleMinutes"), 10);
}

// parity: DiscordPresenceTest::goesIdleWithoutInputAndBackOnInput
#[test]
fn goes_idle_without_input_and_back_on_input() {
    let discord = FakeDiscordState::new();
    discord.borrow_mut().listening = true;
    let settings = Rc::new(RefCell::new(Settings::new(MemoryStorage::default())));
    {
        let mut s = settings.borrow_mut();
        let _ = s.set("privacy.discordPresence", SettingValue::Bool(true));
        let _ = s.set("privacy.discordIdleMinutes", SettingValue::Int(2));
    }
    let now = Rc::new(Cell::new(START_MS));
    let mut cfg = make_config(Rc::clone(&now), 0);
    cfg.minute_ms = 100;
    let mut presence = DiscordPresence::new(
        Rc::clone(&settings),
        cfg,
        FakeDiscordTransport {
            state: Rc::clone(&discord),
        },
    );
    presence.set_tab(tab("", 1));
    presence.tick();
    assert_eq!(
        field(discord.borrow().activities().last().unwrap(), "state"),
        "Editing"
    );

    now.set(now.get() + 200);
    presence.tick();
    assert!(presence.idle());
    assert_eq!(
        field(discord.borrow().activities().last().unwrap(), "details"),
        "Idle"
    );

    presence.note_input();
    assert!(!presence.idle());
    presence.tick();
    assert_eq!(
        field(discord.borrow().activities().last().unwrap(), "state"),
        "Editing"
    );
}

// parity: DiscordPresenceTest::theBackgroundCountsOnlyWhenAsked
#[test]
fn the_background_counts_only_when_asked() {
    let discord = FakeDiscordState::new();
    let settings = Rc::new(RefCell::new(Settings::new(MemoryStorage::default())));
    {
        let mut s = settings.borrow_mut();
        let _ = s.set("privacy.discordPresence", SettingValue::Bool(true));
        let _ = s.set("privacy.discordIdleMinutes", SettingValue::Int(1));
    }
    let now = Rc::new(Cell::new(START_MS));
    let mut cfg = make_config(Rc::clone(&now), 0);
    cfg.minute_ms = 50;
    let mut presence = DiscordPresence::new(
        Rc::clone(&settings),
        cfg,
        FakeDiscordTransport { state: discord },
    );
    presence.set_in_background(true);
    now.set(now.get() + 200);
    presence.tick();
    assert!(!presence.idle());

    let _ = settings
        .borrow_mut()
        .set("privacy.discordIdleBackground", SettingValue::Bool(true));
    presence.setting_changed("privacy.discordIdleBackground");
    now.set(now.get() + 50);
    presence.tick();
    assert!(presence.idle());
}

// parity: DiscordPresenceTest::timeFollowsItsChoice
#[test]
fn time_follows_its_choice() {
    let discord = FakeDiscordState::new();
    let settings = Rc::new(RefCell::new(Settings::new(MemoryStorage::default())));
    let _ = settings
        .borrow_mut()
        .set("privacy.discordPresence", SettingValue::Bool(true));
    let now = Rc::new(Cell::new(START_MS));
    let mut presence = DiscordPresence::new(
        Rc::clone(&settings),
        make_config(Rc::clone(&now), 0),
        FakeDiscordTransport { state: discord },
    );
    presence.set_tab(tab("", 1));
    assert!(presence.activity().contains_key("timestamps"));

    let _ = settings
        .borrow_mut()
        .set("privacy.discordTime", SettingValue::Text("hidden".into()));
    presence.setting_changed("privacy.discordTime");
    assert!(!presence.activity().contains_key("timestamps"));

    let _ = settings
        .borrow_mut()
        .set("privacy.discordTime", SettingValue::Text("file".into()));
    presence.setting_changed("privacy.discordTime");
    now.set(now.get() + 1100);
    let opened = now.get() / 1000;
    presence.set_tab(tab("", 2));
    let start = presence.activity()["timestamps"]["start"].as_i64().unwrap();
    assert!(start >= opened);
}

// parity: DiscordPresenceTest::onlyThePickedPluginsTextShows
#[test]
fn only_the_picked_plugins_text_shows() {
    let discord = FakeDiscordState::new();
    let settings = Rc::new(RefCell::new(Settings::new(MemoryStorage::default())));
    {
        let mut s = settings.borrow_mut();
        let _ = s.set("privacy.discordPresence", SettingValue::Bool(true));
        let _ = s.set("privacy.discordText", SettingValue::Text("own".into()));
        let _ = s.set(
            "privacy.discordDetails",
            SettingValue::Text("Ep: {plugin}".into()),
        );
    }
    let now = Rc::new(Cell::new(START_MS));
    let mut presence = DiscordPresence::new(
        Rc::clone(&settings),
        make_config(now, 0),
        FakeDiscordTransport { state: discord },
    );
    presence.set_tab(tab("", 1));
    presence.set_plugin_text("tracker", "5 of 12");
    presence.set_plugin_text("other", "nope");
    assert_eq!(field(&presence.activity(), "details"), "Ep:");

    let _ = settings.borrow_mut().set(
        "privacy.discordPlugin",
        SettingValue::Text("tracker".into()),
    );
    presence.setting_changed("privacy.discordPlugin");
    assert_eq!(field(&presence.activity(), "details"), "Ep: 5 of 12");

    let mut running = BTreeSet::new();
    running.insert(String::from("other"));
    presence.keep_plugin_texts(&running);
    assert_eq!(field(&presence.activity(), "details"), "Ep:");
    assert!(!compact_json(&presence.activity()).contains("nope"));
}

// parity: DiscordPresenceTest::thePreviewUsesStagedValues
#[test]
fn the_preview_uses_staged_values() {
    let discord = FakeDiscordState::new();
    let settings = Rc::new(RefCell::new(Settings::new(MemoryStorage::default())));
    let now = Rc::new(Cell::new(START_MS));
    let mut presence = DiscordPresence::new(
        Rc::clone(&settings),
        make_config(now, 0),
        FakeDiscordTransport { state: discord },
    );
    presence.set_tab(tab("", 1));
    let mut staged = BTreeMap::new();
    staged.insert(
        "privacy.discordText".into(),
        SettingValue::Text("own".into()),
    );
    staged.insert(
        "privacy.discordDetails".into(),
        SettingValue::Text("Typesetting OP".into()),
    );
    assert_eq!(
        field(&presence.preview(&staged), "details"),
        "Typesetting OP"
    );
    assert!(presence.activity().is_empty());
}

// parity: DiscordPresenceTest::followsTheWorkspaceAndTheDocument
#[test]
fn follows_the_workspace_and_the_document() {
    let discord = FakeDiscordState::new();
    discord.borrow_mut().listening = true;
    let settings = Rc::new(RefCell::new(Settings::new(MemoryStorage::default())));
    let now = Rc::new(Cell::new(START_MS));
    let mut presence = DiscordPresence::new(
        Rc::clone(&settings),
        make_config(Rc::clone(&now), 0),
        FakeDiscordTransport {
            state: Rc::clone(&discord),
        },
    );
    {
        let mut s = settings.borrow_mut();
        let _ = s.set("privacy.discordPresence", SettingValue::Bool(true));
        let _ = s.set("privacy.discordFileName", SettingValue::Bool(true));
    }
    presence.setting_changed("privacy.discordPresence");
    presence.setting_changed("privacy.discordFileName");
    presence.tick();
    assert_eq!(discord.borrow().activities().len(), 1);
    assert_eq!(
        field(discord.borrow().activities().last().unwrap(), "state"),
        "Home"
    );
    assert!(small_image(discord.borrow().activities().last().unwrap()).is_empty());

    let mut ws = WorkspacePresenceState {
        preset: String::from("Typesetting"),
        tab: tab("episode02.ass", 1),
        ..WorkspacePresenceState::default()
    };
    presence.apply_workspace(&ws);
    presence.tick();
    assert_eq!(
        field(discord.borrow().activities().last().unwrap(), "state"),
        "Typesetting · episode02.ass"
    );

    ws.reported_activities.insert(String::from("styling"));
    presence.apply_workspace(&ws);
    presence.tick();
    assert_eq!(
        field(discord.borrow().activities().last().unwrap(), "state"),
        "Styling · episode02.ass"
    );
    assert_eq!(
        small_image(discord.borrow().activities().last().unwrap()),
        "styling"
    );

    ws.reported_activities.remove("styling");
    presence.apply_workspace(&ws);
    presence.tick();
    assert_eq!(
        field(discord.borrow().activities().last().unwrap(), "state"),
        "Typesetting · episode02.ass"
    );

    ws.preset = String::from("Editing");
    presence.apply_workspace(&ws);
    presence.tick();
    assert_eq!(
        field(discord.borrow().activities().last().unwrap(), "state"),
        "Editing · episode02.ass"
    );

    ws.reported_activities.insert(String::from("typesetting"));
    presence.apply_workspace(&ws);
    presence.tick();
    assert_eq!(
        field(discord.borrow().activities().last().unwrap(), "state"),
        "Typesetting · episode02.ass"
    );

    ws.reported_activities.remove("typesetting");
    presence.apply_workspace(&ws);
    presence.tick();
    assert_eq!(
        field(discord.borrow().activities().last().unwrap(), "state"),
        "Editing · episode02.ass"
    );
}
