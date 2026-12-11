#![forbid(unsafe_code)]

//! Out-of-process LuaJIT automation and node-effect helper.

#[cfg(feature = "vcpkg")]
mod dialog;
#[cfg(feature = "vcpkg")]
mod host_cache;
#[cfg(feature = "vcpkg")]
mod host_proxy;
#[cfg(feature = "vcpkg")]
mod kara_templater;
#[cfg(feature = "vcpkg")]
mod karaskel_tables;
#[cfg(feature = "vcpkg")]
mod lua_nodes;
#[cfg(feature = "vcpkg")]
mod runtime;
#[cfg(feature = "vcpkg")]
mod shape_tables;
#[cfg(feature = "vcpkg")]
mod subs;
#[cfg(feature = "vcpkg")]
mod util_impl;

#[cfg(feature = "vcpkg")]
pub use runtime::{LuaHelperHandler, run_helper};
#[cfg(feature = "vcpkg")]
pub use shape_tables::install as install_shape_tables;
