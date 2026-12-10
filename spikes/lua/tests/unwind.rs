#[test]
fn unwind_and_drop_safety() {
    let passed = hikari_lua_spike::unwind_suite::run_all_unwind_checks(true)
        .expect("all unwind checks must pass");
    assert!(passed.len() >= 9, "unexpectedly few checks: {passed:?}");
}
