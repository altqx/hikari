#![forbid(unsafe_code)]

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use hikari_ai::plugin_tools::{
    PLUGIN_TOOLS_CALL, PLUGIN_TOOLS_SET, PluginToolEntry, PluginTools, plugin_tool_name,
};
use hikari_ai::sidecar_host::{AiSidecarHost, SessionAdmission, SidecarOptions, rpc};
use hikari_ai::{ApiCaller, ApiError};
use serde_json::{Value, json};

const PATIENCE: Duration = Duration::from_secs(20);

fn tool(command: &str, trusted: bool) -> PluginToolEntry {
    PluginToolEntry {
        plugin: "org.example.words".to_owned(),
        plugin_name: "Words".to_owned(),
        english_plugin_name: String::new(),
        command: command.to_owned(),
        name: plugin_tool_name("org.example.words", command),
        description: "Counts words.".to_owned(),
        parameters: json!({
            "type": "object",
            "properties": { "text": { "type": "string" } },
            "required": ["text"],
        }),
        result: json!({ "type": "integer" }),
        declared_read_only: command == "count",
        trusted,
    }
}

struct Bench {
    host: AiSidecarHost,
    tools: PluginTools,
    gated: Arc<Mutex<Vec<(String, Value)>>>,
    ran: Arc<Mutex<Vec<String>>>,
}

impl Bench {
    /// The gate admits the thread "yes" only.
    fn new(answer: Value) -> Self {
        let options = SidecarOptions {
            program: PathBuf::from(env!("CARGO_BIN_EXE_fake_ai_sidecar")),
            ..SidecarOptions::default()
        };
        let host = AiSidecarHost::new(options, None, ApiCaller::new("ai", "AI", false));
        let gated = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&gated);
        host.set_session_gate(Some(Arc::new(
            move |session, operation, params, admit, _| {
                let asked = (operation.to_owned(), params["readOnly"].clone());
                seen.lock().unwrap().push(asked);
                admit(match session {
                    "yes" => Ok(SessionAdmission {
                        caller: ApiCaller::new("ai", "AI", false),
                        params: None,
                        ran: None,
                    }),
                    _ => Err(ApiError::new("refused", "The user said no.")),
                });
            },
        )));
        let tools = PluginTools::default();
        tools.attach(&host);
        let ready = tools.clone();
        host.on_ready(Arc::new(move || ready.host_ready()));
        let ran = Arc::new(Mutex::new(Vec::new()));
        let runs = Arc::clone(&ran);
        tools.set_run(Arc::new(move |tool, _, done| {
            runs.lock().unwrap().push(tool.command);
            done(Ok(answer.clone()));
        }));
        Self {
            host,
            tools,
            gated,
            ran,
        }
    }

    fn call(&self, session: &str, command: &str, arguments: Value) -> Result<Value, Value> {
        let name = plugin_tool_name("org.example.words", command);
        let mut params = json!({ "tool": name, "arguments": arguments });
        if !session.is_empty() {
            params["sessionId"] = json!(session);
        }
        let answer = self.host.request_sync(PLUGIN_TOOLS_CALL, params, PATIENCE);
        answer.map_err(|error| match error.data["code"].as_str() {
            Some(code) => json!(code),
            None => json!(error.code),
        })
    }

    fn announced(&self) -> Vec<Value> {
        let received = self.host.request_sync("received", json!({}), PATIENCE);
        let received = received.unwrap();
        let sets = received.as_array().unwrap().iter();
        sets.filter(|call| call["method"] == PLUGIN_TOOLS_SET)
            .map(|call| call["params"]["tools"].clone())
            .collect()
    }
}

#[test]
fn the_component_learns_the_tools_and_only_trusted_marks_count() {
    let bench = Bench::new(json!(2));
    bench.tools.set_tools(vec![tool("count", false)]);
    let until = Instant::now() + PATIENCE;
    while bench.announced().is_empty() {
        assert!(Instant::now() < until, "the tools never came");
        thread::sleep(Duration::from_millis(10));
    }
    bench
        .tools
        .set_tools(vec![tool("count", true), tool("fix", true)]);
    bench.tools.set_tools(Vec::new());

    let announced = bench.announced();
    assert_eq!(announced[0][0]["description"], "Words: Counts words.");
    let marks: Vec<Vec<&Value>> = announced
        .iter()
        .map(|tools| tools.as_array().unwrap().iter())
        .map(|tools| tools.map(|tool| &tool["readOnly"]).collect())
        .collect();
    assert_eq!(
        marks,
        [
            vec![&json!(false)],
            vec![&json!(true), &json!(false)],
            vec![]
        ]
    );
}

#[test]
fn a_call_is_checked_then_asked_about_then_run() {
    let bench = Bench::new(json!(2));
    bench
        .tools
        .set_tools(vec![tool("count", true), tool("fix", true)]);
    let good = || json!({ "text": "a b" });

    assert_eq!(
        bench.call("yes", "gone", good()),
        Err(json!(rpc::INVALID_PARAMS))
    );
    assert_eq!(
        bench.call("yes", "fix", json!({ "text": 1 })),
        Err(json!("invalid_params"))
    );
    assert!(bench.gated.lock().unwrap().is_empty());

    assert_eq!(bench.call("no", "fix", good()), Err(json!("refused")));
    assert_eq!(bench.call("", "fix", good()), Err(json!("not_granted")));
    assert!(bench.ran.lock().unwrap().is_empty());

    let two = json!({ "result": 2 });
    assert_eq!(bench.call("yes", "fix", good()), Ok(two.clone()));
    assert_eq!(bench.call("yes", "count", good()), Ok(two.clone()));
    assert_eq!(bench.call("", "count", good()), Ok(two));
    assert_eq!(*bench.ran.lock().unwrap(), ["fix", "count", "count"]);
    let asked = |read_only| ("plugin.tool".to_owned(), json!(read_only));
    assert_eq!(
        *bench.gated.lock().unwrap(),
        [asked(false), asked(false), asked(true)]
    );
}

#[test]
fn an_answer_that_breaks_the_tools_own_schema_is_not_passed_on() {
    let bench = Bench::new(json!("two"));
    bench.tools.set_tools(vec![tool("count", true)]);
    assert_eq!(
        bench.call("yes", "count", json!({ "text": "a b" })),
        Err(json!("unavailable"))
    );
}
