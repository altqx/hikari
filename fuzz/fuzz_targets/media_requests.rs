#![no_main]

use hikari_media_protocol::{Request, RequestError};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|payload: &[u8]| {
    match Request::decode(payload) {
        Ok(request) => {
            let encoded = request.encode();
            assert!(encoded.len() <= payload.len(), "{request:?} re-encodes longer");
            assert_eq!(Request::decode(&encoded), Ok(request));
            assert_eq!(Request::decode(&payload[..encoded.len()]), Ok(request));
        }
        Err(RequestError::UnknownCommand(byte)) => {
            assert_eq!(byte, payload.first().copied().unwrap_or(0));
        }
        Err(RequestError::Malformed(command)) => {
            assert_eq!(payload.first().copied(), Some(command as u8));
        }
    }
});
