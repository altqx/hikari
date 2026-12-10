fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--list") {
        for name in hikari_lua_spike::unwind_suite::all_case_names() {
            println!("{name}");
        }
        return;
    }

    let include_panic = args.iter().all(|a| a != "--no-rust-panic");
    if let Some(pos) = args.iter().position(|a| a == "--case") {
        let Some(case) = args.get(pos + 1) else {
            eprintln!("missing argument after --case");
            std::process::exit(2);
        };
        match hikari_lua_spike::unwind_suite::run_named_check(case, include_panic) {
            Ok(()) => {
                println!("unwind_probe CASE PASS: {case}");
                return;
            }
            Err(err) => {
                eprintln!("unwind_probe CASE FAIL ({case}): {err}");
                std::process::exit(1);
            }
        }
    }

    match hikari_lua_spike::unwind_suite::run_all_unwind_checks(include_panic) {
        Ok(passed) => {
            println!(
                "unwind_probe PASS ({} checks, rust_panic={include_panic}): {}",
                passed.len(),
                passed.join(", ")
            );
        }
        Err(err) => {
            eprintln!("unwind_probe FAIL: {err}");
            std::process::exit(1);
        }
    }
}
