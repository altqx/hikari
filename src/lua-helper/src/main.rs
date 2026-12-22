#![forbid(unsafe_code)]

use hikari_lua_helper::run_helper;
use hikari_lua_protocol::{HELPER_NAME, PROTOCOL_VERSION};
use hikari_luajit::{leave_current_folder_out_of_library_search, protect_protocol_stdout};
use std::io;
use std::process;

fn main() {
    let Some(output) = protect_protocol_stdout() else {
        process::exit(1);
    };
    if !leave_current_folder_out_of_library_search() {
        process::exit(1);
    }
    let output = io::BufWriter::with_capacity(64 * 1024, output);
    let exit = run_helper(
        HELPER_NAME.as_bytes(),
        PROTOCOL_VERSION as u16,
        io::stdin(),
        output,
    );
    match exit.code() {
        Some(code) => process::exit(code),
        None => process::abort(),
    }
}
