use hikari_api::{
    Api, ApiHost, ApiResult, AutomationHost, Caller, LuaRun, LuaScript, LuaStart, MacroInfo,
    MacroRequest, MacroStart, errors,
};
use serde_json::{Value, json};

struct FakeAutomation {
    start: LuaStart,
    next: LuaRun,
    runs: Vec<LuaScript>,
}

impl Default for FakeAutomation {
    fn default() -> Self {
        Self {
            start: LuaStart::Started,
            next: LuaRun {
                outcome: "applied".to_owned(),
                file: "x.lua".to_owned(),
                ..LuaRun::default()
            },
            runs: Vec::new(),
        }
    }
}

impl AutomationHost for FakeAutomation {
    fn macros(&self) -> Vec<MacroInfo> {
        Vec::new()
    }

    fn run_macro(&mut self, _request: MacroRequest) -> Result<LuaRun, MacroStart> {
        Err(MacroStart::NotFound)
    }

    fn run_script(&mut self, script: LuaScript) -> Result<LuaRun, LuaStart> {
        if self.start == LuaStart::Started {
            self.runs.push(script);
            Ok(self.next.clone())
        } else {
            Err(self.start)
        }
    }
}

fn script_params() -> Value {
    json!({
        "name": "Fade signs",
        "script": "script_name = 'Fade'",
        "macro": "Fade",
    })
}

fn approved() -> Caller {
    Caller {
        id: "ai:t".to_owned(),
        label: "AI".to_owned(),
        reviewed: true,
        script_approved: true,
        ..Caller::default()
    }
}

fn call(
    api: &mut Api,
    automation: &mut FakeAutomation,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    let mut host = ApiHost {
        automation: Some(automation),
        ..Default::default()
    };
    api.call(&mut host, caller, "automation.run", params)
}

// parity: AutomationRun.RefusesAScriptTheUserDidNotApprove
#[test]
fn refuses_a_script_the_user_did_not_approve() {
    let mut api = Api::new();
    let mut automation = FakeAutomation::default();
    let callers = [
        Caller {
            id: "plugin:x".to_owned(),
            label: "X".to_owned(),
            all_documents: true,
            ..Caller::default()
        },
        Caller {
            id: "ai:t".to_owned(),
            label: "AI".to_owned(),
            reviewed: true,
            skills: true,
            ..Caller::default()
        },
        Caller {
            id: "mcp:c".to_owned(),
            label: "C".to_owned(),
            ..Caller::default()
        },
    ];
    for caller in &callers {
        let err = call(&mut api, &mut automation, caller, &script_params()).unwrap_err();
        assert_eq!(err.code, errors::NOT_GRANTED, "caller={}", caller.id);
    }
    assert!(automation.runs.is_empty());
}

// parity: AutomationRun.RunsAnApprovedScriptAndAnswersWithItsOutcome
#[test]
fn runs_an_approved_script_and_answers_with_its_outcome() {
    let mut api = Api::new();
    let mut automation = FakeAutomation {
        next: LuaRun {
            outcome: "failed".to_owned(),
            message: "attempt to index nil".to_owned(),
            log: "line 3".to_owned(),
            file: "Fade signs.lua".to_owned(),
            ..LuaRun::default()
        },
        ..FakeAutomation::default()
    };
    let result = call(&mut api, &mut automation, &approved(), &script_params()).unwrap();
    assert_eq!(automation.runs.len(), 1);
    assert_eq!(automation.runs[0].name, "Fade signs");
    assert_eq!(automation.runs[0].text, "script_name = 'Fade'");
    assert_eq!(automation.runs[0].macro_name, "Fade");
    assert_eq!(result["outcome"], "failed");
    assert_eq!(result["message"], "attempt to index nil");
    assert_eq!(result["file"], "Fade signs.lua");
}

// parity: AutomationRun.ABusyHostOrNoDocumentRefuses
#[test]
fn a_busy_host_or_no_document_refuses() {
    let mut api = Api::new();
    let mut automation = FakeAutomation {
        start: LuaStart::Busy,
        ..FakeAutomation::default()
    };
    let err = call(&mut api, &mut automation, &approved(), &script_params()).unwrap_err();
    assert_eq!(err.code, errors::BUSY);

    automation.start = LuaStart::NoDocument;
    let err = call(&mut api, &mut automation, &approved(), &script_params()).unwrap_err();
    assert_eq!(err.code, errors::REFUSED);
}

// parity: AutomationRun.ANameThatLeavesTheFolderIsInvalid
#[test]
fn a_name_that_leaves_the_folder_is_invalid() {
    let mut api = Api::new();
    let mut automation = FakeAutomation::default();
    for name in ["../autoload/x", "a/b", ".hidden", ""] {
        let mut params = script_params();
        params["name"] = Value::String(name.to_owned());
        let err = call(&mut api, &mut automation, &approved(), &params).unwrap_err();
        assert_eq!(err.code, errors::INVALID_PARAMS, "name={name}");
    }
    assert!(automation.runs.is_empty());
}
