#![forbid(unsafe_code)]
#![cfg(feature = "vcpkg")]

//! Out-of-process LuaJIT automation and node-effect helper.

mod dialog;
mod host_cache;
mod host_proxy;
mod kara_templater;
mod karaskel_tables;
mod lua_nodes;
mod runtime;
mod shape_tables;
mod subs;
mod util_impl;

pub use runtime::run_helper;
pub use shape_tables::install as install_shape_tables;
