#pragma once

extern "C" {
// A panic outside every bridge guard calls record_crash, then aborts (rust/bridges/foundation/src/lib.rs).
void hikari_rust_install_panic_hook(void (*record_crash)());
}
