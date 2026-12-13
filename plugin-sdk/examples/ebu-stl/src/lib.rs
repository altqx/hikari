use hikari_plugin_api::{HikariPlugin, InitContext, Value, export_plugin, json};

const GSI_LEN: usize = 1024;
const TTI_LEN: usize = 128;

fn ms_to_tc(ms: i64) -> [u8; 4] {
    let clamped = ms.max(0) as u64;
    let total_secs = clamped / 1000;
    let h = ((total_secs / 3600) % 24) as u8;
    let m = ((total_secs / 60) % 60) as u8;
    let s = (total_secs % 60) as u8;
    let f = (((clamped % 1000) * 25) / 1000) as u8;
    [h, m, s, f]
}

fn tc_to_ms(tc: &[u8]) -> i64 {
    let h = i64::from(tc[0]);
    let m = i64::from(tc[1]);
    let s = i64::from(tc[2]);
    let f = i64::from(tc[3]);
    ((h * 3600 + m * 60 + s) * 1000) + (f * 40)
}

pub struct EbuStlPlugin;

impl HikariPlugin for EbuStlPlugin {
    fn init(_ctx: InitContext) -> Result<Vec<String>, String> {
        Ok(Vec::new())
    }

    fn export_format(id: &str, snapshot: Value, _options: Value) -> Result<Vec<u8>, String> {
        if id != "ebu-stl" {
            return Err(format!("unknown format {id}"));
        }
        let lines = snapshot
            .get("lines")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut out = vec![b' '; GSI_LEN];
        out[0..3].copy_from_slice(b"850");
        out[3..11].copy_from_slice(b"STL25.01");
        out[11] = b'1';
        out[12..14].copy_from_slice(b"00");
        let count_str = format!("{:05}", lines.len().min(99_999));
        out[238..243].copy_from_slice(count_str.as_bytes());
        out[243..248].copy_from_slice(count_str.as_bytes());

        for (idx, line) in lines.iter().enumerate() {
            let mut tti = [0x8Fu8; TTI_LEN];
            let sn = (idx + 1) as u16;
            tti[0] = 0;
            tti[1..3].copy_from_slice(&sn.to_le_bytes());
            tti[3] = 0xFF;
            tti[4] = 0;
            let start = line.get("start").and_then(Value::as_i64).unwrap_or(0);
            let end = line
                .get("end")
                .and_then(Value::as_i64)
                .unwrap_or(start + 1000);
            tti[5..9].copy_from_slice(&ms_to_tc(start));
            tti[9..13].copy_from_slice(&ms_to_tc(end));
            tti[13] = 20;
            tti[14] = 0x02;
            tti[15] = 0;
            let text = line.get("text").and_then(Value::as_str).unwrap_or("");
            let bytes = text.as_bytes();
            let copy_len = bytes.len().min(112);
            tti[16..16 + copy_len].copy_from_slice(&bytes[..copy_len]);
            out.extend_from_slice(&tti);
        }
        Ok(out)
    }

    fn import_format(id: &str, bytes: Vec<u8>, _filename: &str) -> Result<Value, String> {
        if id != "ebu-stl" {
            return Err(format!("unknown format {id}"));
        }
        if bytes.len() < GSI_LEN || &bytes[3..11] != b"STL25.01" {
            return Err("invalid EBU-STL GSI header".to_owned());
        }
        let mut lines = Vec::new();
        for chunk in bytes[GSI_LEN..].as_chunks::<TTI_LEN>().0 {
            let start = tc_to_ms(&chunk[5..9]);
            let end = tc_to_ms(&chunk[9..13]);
            let end_idx = chunk[16..].iter().position(|&b| b == 0x8F).unwrap_or(112);
            let text = String::from_utf8_lossy(&chunk[16..16 + end_idx]).into_owned();
            lines.push(json!({
                "start": start,
                "end": end,
                "text": text,
            }));
        }
        Ok(json!({ "lines": lines }))
    }
}

export_plugin!(EbuStlPlugin);
