#![forbid(unsafe_code)]

use std::hint::black_box;
use std::time::Instant;

use hikari_perf::stats::distribution_of;
use hikari_plugin_protocol::{GrantScope, GrantSet, RpcResponse, check_rpc_grant};
use hikari_webview_core::{
    InitPayload, ThemeTokens, build_init_script, parse_ipc_envelope, reply_script,
    serve_plugin_request, theme_push_script,
};
use serde_json::json;

const WARMUP: usize = 30;
const SAMPLES: usize = 300;

fn bench(name: &str, mut f: impl FnMut(usize)) {
    for i in 0..WARMUP {
        f(i);
    }
    let mut samples_us = Vec::with_capacity(SAMPLES);
    for i in 0..SAMPLES {
        let start = Instant::now();
        f(WARMUP + i);
        samples_us.push(start.elapsed().as_secs_f64() * 1e6);
    }
    let dist = distribution_of(samples_us);
    println!(
        "{name}: p50={:.2} us  p95={:.2} us  max={:.2} us  (n={})",
        dist.p50, dist.p95, dist.max, dist.samples
    );
}

fn main() {
    let base = std::env::temp_dir().join(format!("hikari-webview-bench-{}", std::process::id()));
    let root = base.join("plugin");
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(root.join("ui")).unwrap();
    std::fs::write(
        root.join("ui/panel.html"),
        "<!doctype html><html><body><div>Hikari Panel</div></body></html>".repeat(64),
    )
    .unwrap();

    bench("webview.protocol.serve_asset", |_| {
        let resp = serve_plugin_request(
            "com.example.board",
            &root,
            Some("com.example.board"),
            "/ui/panel.html",
        );
        debug_assert_eq!(resp.status, 200);
        black_box(resp);
    });

    let init_payload = InitPayload {
        plugin_id: "com.example.board".into(),
        panel_id: "board".into(),
        locale: "en-US".into(),
        theme: ThemeTokens::dark_default(),
        settings: json!({}),
    };
    bench("webview.bridge.build_init_script", |_| {
        black_box(build_init_script(&init_payload));
    });

    let light = ThemeTokens::light_default();
    let mut grants = GrantSet::default();
    grants.allow(GrantScope::ApiRead);
    let rpc_raw = r#"{"kind":"rpc","id":42,"method":"lines.list","params":{"start":0,"limit":50}}"#;
    bench("webview.bridge.theme_push_and_rpc", |_| {
        let theme_js = theme_push_script(&light);
        let env = parse_ipc_envelope(rpc_raw).unwrap();
        if let hikari_webview_core::IpcEnvelope::Rpc { id, method, params } = env {
            let reply = match check_rpc_grant(&grants, &method, &params) {
                Ok(()) => RpcResponse::ok(id, json!({ "count": 50 })),
                Err(err) => RpcResponse::err(id, err),
            };
            black_box((theme_js, reply_script(&reply)));
        }
    });

    let _ = std::fs::remove_dir_all(&base);
}
