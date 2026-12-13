use hikari_plugin_api::{HikariPlugin, InitContext, Value, call, edit_lock, export_plugin, json};

pub struct MacroChainsPlugin;

impl HikariPlugin for MacroChainsPlugin {
    fn init(_ctx: InitContext) -> Result<Vec<String>, String> {
        Ok(vec!["run-chain".to_owned()])
    }

    fn run_command(id: &str, args: Value, _context: Value) -> Result<Value, String> {
        if id != "run-chain" {
            return Err(format!("unknown command {id}"));
        }
        let steps = args
            .get("steps")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        edit_lock::lock()?;
        let mut executed = 0usize;
        for step in &steps {
            let Some(op) = step.get("op").and_then(Value::as_str) else {
                continue;
            };
            let params = step.get("params").cloned().unwrap_or_else(|| json!({}));
            if let Err(err) = call(op, params) {
                edit_lock::unlock();
                return Err(err.message);
            }
            executed += 1;
        }
        edit_lock::unlock();
        Ok(json!({ "executed": executed }))
    }
}

export_plugin!(MacroChainsPlugin);
