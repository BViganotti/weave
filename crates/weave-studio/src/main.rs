//! Weave Studio launcher.
//!
//! There is deliberately no command language: the product is the browser
//! workbench. Configuration is via environment variables for tests and CI:
//!
//! * `WEAVE_PORT` — fixed port (default: ephemeral).
//! * `WEAVE_NO_OPEN` — set to `1` to suppress the browser.
//! * `WEAVE_MEMORY_CACHE` — set to `1` for a memory-only cache.
//! * `WEAVE_CACHE_DIR` — persistent cache directory.
//! * `WEAVE_TOKEN` — fixed token for scripted browser tests (unset in normal use).

use std::env;
use std::io::{self, Write};
use weave_cache::CacheConfig;
use weave_studio::{
    default_cache_dir, open_browser, ServerConfig, ServerHandle, Studio, StudioConfig,
};

fn main() {
    if let Err(error) = run() {
        eprintln!("weave-studio: {error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let port = match env::var("WEAVE_PORT") {
        Ok(text) => match text.parse::<u16>() {
            Ok(port) => port,
            Err(_) => {
                eprintln!("weave-studio: ignoring invalid WEAVE_PORT={text:?}");
                0
            }
        },
        Err(_) => 0,
    };
    let open = match env::var("WEAVE_NO_OPEN") {
        Ok(value) => !(value == "1" || value.eq_ignore_ascii_case("true")),
        Err(_) => true,
    };
    let cache = match env::var("WEAVE_MEMORY_CACHE") {
        Ok(value) if value == "1" || value.eq_ignore_ascii_case("true") => {
            Some(CacheConfig::memory())
        }
        _ => Some(CacheConfig::persistent(default_cache_dir())),
    };
    let token = match env::var("WEAVE_TOKEN") {
        Ok(token) if !token.is_empty() => Some(token),
        _ => None,
    };
    let studio = Studio::new(StudioConfig { cache })?;
    if let Some(notice) = studio.cache_notice() {
        eprintln!("weave-studio: {notice}");
    }
    let server = ServerHandle::start(
        ServerConfig {
            port,
            token,
            open_browser: false,
        },
        studio,
    )?;
    let url = server.url();
    {
        let mut out = io::stdout().lock();
        let _ = writeln!(out, "Weave Studio");
        let _ = writeln!(out, "  {url}");
        let _ = writeln!(out, "  loopback only · token required · ctrl-c to stop");
        let _ = out.flush();
    }
    if open {
        if let Err(error) = open_browser(&url) {
            eprintln!("weave-studio: could not open a browser automatically: {error}");
            eprintln!("weave-studio: open the URL above manually");
        }
    }
    server.wait();
    Ok(())
}
