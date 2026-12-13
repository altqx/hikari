#![forbid(unsafe_code)]

fn main() {
    std::process::exit(hikari_os_hooks::sandbox::run_confine_helper());
}
