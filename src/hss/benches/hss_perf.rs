#![forbid(unsafe_code)]

use hikari_hss::{CompileOptions, NoopGeneratorProvider, compile_to_ass, encode_hss, parse_hss};
use hikari_perf::bench::{BenchSpec, BenchUnit, run};

const LINES: usize = 50_000;

fn hss_timestamp(ms: u64) -> String {
    let secs = ms / 1_000;
    let frac = ms % 1_000;
    let h = secs / 3_600;
    let m = (secs / 60) % 60;
    let sc = secs % 60;
    let mut out = if h > 0 {
        format!("{h}:{m:02}:{sc:02}")
    } else if m > 0 {
        format!("{m}:{sc:02}")
    } else {
        format!("{sc}")
    };
    if frac > 0 {
        let mut f = format!("{frac:03}");
        while f.ends_with('0') {
            f.pop();
        }
        out.push('.');
        out.push_str(&f);
    }
    out
}

fn core_perf_hss(lines: usize) -> Vec<u8> {
    const BASE32: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";
    let mut s = String::with_capacity(lines * 96 + 64);
    s.push_str("HikariSub Source 1\nseed: a2b3c4d5\n");
    for i in 0..lines {
        let mut id = [b'a'; 8];
        let mut v = i;
        for slot in id.iter_mut().rev() {
            *slot = BASE32[v & 31];
            v >>= 5;
        }
        let id_str = std::str::from_utf8(&id).expect("ASCII base32");
        let start = i as u64 * 1_000;
        let end = start + 900;
        s.push_str(&format!(
            "\n@{id_str} {} {}\nstyle: Default\n> {{\\i1}}Line {i}{{\\i0}} with some text\n",
            hss_timestamp(start),
            hss_timestamp(end)
        ));
    }
    s.into_bytes()
}

fn run_bench<T>(name: &str, quick: bool, op: impl FnMut() -> T) {
    let spec = BenchSpec {
        heap_pass: quick,
        heap_pass_ops: 15,
        ..BenchSpec::standard(name, BenchUnit::Ms)
    };
    let result = run(&spec, op).expect("bench");
    println!(
        "{name}: p50={:.2} ms  p95={:.2} ms  spread={:.1}%",
        result.p50, result.p95, result.p95_spread_percent
    );
}

fn main() {
    let quick = std::env::args().any(|a| a == "--quick");

    let hss_script = core_perf_hss(LINES);
    let hss_doc = parse_hss(&hss_script).document;
    let compile_opts = CompileOptions::default();

    run_bench("core.hss_parse.50k_lines", quick, || {
        let parsed = parse_hss(&hss_script);
        assert_eq!(parsed.document.blocks.len(), LINES);
        parsed
    });
    run_bench("core.hss_write.50k_lines", quick, || {
        let out = encode_hss(&hss_doc);
        assert_eq!(out.len(), hss_script.len());
        out
    });
    run_bench("core.hss_compile_to_ass.50k_lines", quick, || {
        let compiled = compile_to_ass(&hss_doc, None, &NoopGeneratorProvider, &compile_opts)
            .expect("50k fixture compiles");
        assert!(!compiled.ass_bytes.is_empty());
        compiled
    });
}
