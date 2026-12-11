use hikari_ffms2::{Ffms2, media};
use std::process::ExitCode;

fn main() -> ExitCode {
    media::init();
    let Some(output) = media::protect_protocol_stdout() else {
        return ExitCode::from(1);
    };
    let exit = hikari_media_helper::run(Ffms2, std::io::stdin(), output);
    match exit.code() {
        Some(code) => ExitCode::from(u8::try_from(code).unwrap_or(1)),
        None => std::process::abort(),
    }
}
