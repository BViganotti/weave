//! Weave Studio: a loopback browser workbench for the incremental engine.

#![forbid(unsafe_code)]

pub mod api;
pub mod assets;
pub mod demo;
pub mod json;
pub mod server;
pub mod session;

pub use server::{open_browser, ServerConfig, ServerHandle};
pub use session::{default_cache_dir, Studio, StudioConfig};
