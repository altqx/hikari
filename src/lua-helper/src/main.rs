#![forbid(unsafe_code)]

use hikari_lua_helper::run_helper;
use hikari_lua_protocol::{HELPER_NAME, PROTOCOL_VERSION};
use hikari_luajit::{leave_current_folder_out_of_library_search, protect_protocol_stdout};
use std::io::{self, ErrorKind, Read};
use std::process;
use std::thread;
use std::time::Duration;

const TIME_TO_END_WITHOUT_HOST: Duration = Duration::from_secs(1);

struct HostInput;

impl Read for HostInput {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let read = io::stdin().read(buffer);
        let host_is_gone = match &read {
            Ok(count) => *count == 0,
            Err(error) => error.kind() != ErrorKind::Interrupted,
        };
        if host_is_gone {
            end_even_if_a_script_loops();
        }
        read
    }
}

fn end_even_if_a_script_loops() {
    thread::spawn(|| {
        thread::sleep(TIME_TO_END_WITHOUT_HOST);
        process::exit(0);
    });
}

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
        HostInput,
        output,
    );
    match exit.code() {
        Some(code) => process::exit(code),
        None => process::abort(),
    }
}
