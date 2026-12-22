#![deny(unsafe_op_in_unsafe_fn)]

mod client;
mod environment;
mod proxy;
mod rules;
#[cfg(any(windows, test))]
mod settings;
mod tunnel;
#[cfg(windows)]
mod windows;

pub use client::{client_config, send, send_through};
pub use proxy::{SystemProxy, system_proxy_for};
