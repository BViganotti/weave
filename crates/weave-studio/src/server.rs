//! A bounded HTTP/1.1 + SSE server for the local Studio.
//!
//! Security posture:
//! * binds only to `127.0.0.1`;
//! * every API request requires the random bearer token, the same token in a
//!   query parameter, or the Strict SameSite cookie issued to the authorized
//!   root document;
//! * Host and Origin headers are checked to block DNS rebinding and cross-site
//!   request forgery;
//! * requests, headers, bodies, connections and SSE queues are all bounded.
//!
//! The server is intentionally single-request-per-connection and closes the
//! socket after every response except SSE.

use crate::api;
use crate::assets;
use crate::json::{self, Json};
use crate::session::Studio;
use std::collections::BTreeMap;
use std::fs::File;
use std::hash::{BuildHasher, Hasher};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use weave_cache::{sha256, Hash};
use weave_core::error::{Error, ErrorKind, Result};
use weave_core::limits::{MAX_HTTP_BODY, MAX_HTTP_CONNECTIONS, MAX_HTTP_HEADERS};

const REQUEST_LINE_MAX: usize = 8192;
const HEADER_LINE_MAX: usize = 4096;
const QUERY_MAX: usize = 8192;
const CONNECTION_TIMEOUT: Duration = Duration::from_secs(5);
const SSE_TICK: Duration = Duration::from_millis(150);
const SSE_HEARTBEAT: Duration = Duration::from_secs(10);
const SSE_MAX_DURATION: Duration = Duration::from_secs(60 * 60);
const ACCEPT_BACKOFF: Duration = Duration::from_millis(15);

/// Server configuration.
#[derive(Clone, Debug)]
pub struct ServerConfig {
    /// TCP port; 0 selects an ephemeral port.
    pub port: u16,
    /// Fixed auth token. `None` generates a 256-bit random token.
    pub token: Option<String>,
    /// Open the default browser after the listener is ready.
    pub open_browser: bool,
}

impl Default for ServerConfig {
    fn default() -> Self {
        ServerConfig {
            port: 0,
            token: None,
            open_browser: false,
        }
    }
}

/// A running Studio server.
pub struct ServerHandle {
    addr: SocketAddr,
    token: String,
    shutdown: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl ServerHandle {
    /// Bind the loopback listener and start accepting connections.
    pub fn start(config: ServerConfig, studio: Studio) -> Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, config.port)).map_err(|error| {
            Error::new(
                ErrorKind::Io,
                format!("cannot bind 127.0.0.1:{}: {error}", config.port),
            )
        })?;
        listener
            .set_nonblocking(true)
            .map_err(|error| Error::new(ErrorKind::Io, error.to_string()))?;
        let addr = listener
            .local_addr()
            .map_err(|error| Error::new(ErrorKind::Io, error.to_string()))?;
        let token = match config.token {
            Some(token) => token,
            None => generate_token(),
        };
        if token.len() < 8
            || token.len() > 256
            || !token
                .bytes()
                .all(|byte| byte.is_ascii_graphic() && byte != b'"' && byte != b';')
        {
            return Err(Error::new(
                ErrorKind::InvalidValue,
                "auth token must be 8..=256 printable characters",
            ));
        }
        let state = Arc::new(Mutex::new(studio));
        let shutdown = Arc::new(AtomicBool::new(false));
        let connections = Arc::new(AtomicUsize::new(0));
        let thread_shutdown = Arc::clone(&shutdown);
        let thread_token = token.clone();
        let thread_state = Arc::clone(&state);
        let thread_connections = Arc::clone(&connections);
        let thread = thread::Builder::new()
            .name("weave-http".into())
            .spawn(move || {
                accept_loop(
                    listener,
                    thread_state,
                    thread_token,
                    address_port(addr),
                    thread_shutdown,
                    thread_connections,
                )
            })
            .map_err(|error| Error::new(ErrorKind::Io, error.to_string()))?;
        let handle = ServerHandle {
            addr,
            token,
            shutdown,
            thread: Some(thread),
        };
        if config.open_browser {
            let _ = open_browser(&handle.url());
        }
        Ok(handle)
    }

    /// Bound socket address.
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// Auth token for programmatic clients.
    pub fn token(&self) -> &str {
        &self.token
    }

    /// Full launch URL including the token.
    pub fn url(&self) -> String {
        format!(
            "http://127.0.0.1:{}/?token={}",
            self.addr.port(),
            self.token
        )
    }

    /// Ask the accept loop to stop and wait for it.
    pub fn shutdown(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }

    /// Block until shutdown is requested (the normal launcher path).
    pub fn wait(mut self) {
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for ServerHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn address_port(addr: SocketAddr) -> u16 {
    addr.port()
}

/// Generate a 256-bit token from the OS where available.
pub fn generate_token() -> String {
    #[cfg(unix)]
    {
        if let Ok(mut file) = File::open("/dev/urandom") {
            let mut bytes = [0u8; 32];
            if file.read_exact(&mut bytes).is_ok() {
                return Hash::from_bytes(bytes).to_hex();
            }
        }
    }
    let mut seed = Vec::with_capacity(64);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    for round in 0..8u64 {
        let state = std::collections::hash_map::RandomState::new();
        let mut hasher = state.build_hasher();
        hasher.write_u128(now);
        hasher.write_u32(std::process::id());
        hasher.write_u64(COUNTER.fetch_add(1, Ordering::Relaxed));
        hasher.write_u64(round);
        seed.extend_from_slice(&hasher.finish().to_le_bytes());
    }
    sha256(&seed).to_hex()
}

/// Open the default browser. Failures are non-fatal for the launcher.
pub fn open_browser(url: &str) -> std::io::Result<()> {
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(url)
            .spawn()
            .map(|_| ())
    }
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("cmd")
            .args(["/C", "start", "", url])
            .spawn()
            .map(|_| ())
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(url)
            .spawn()
            .map(|_| ())
    }
    #[cfg(not(any(unix, target_os = "windows")))]
    {
        let _ = url;
        Ok(())
    }
}

fn accept_loop(
    listener: TcpListener,
    state: Arc<Mutex<Studio>>,
    token: String,
    port: u16,
    shutdown: Arc<AtomicBool>,
    connections: Arc<AtomicUsize>,
) {
    while !shutdown.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((stream, _peer)) => {
                let active = connections.fetch_add(1, Ordering::SeqCst).saturating_add(1);
                if active > MAX_HTTP_CONNECTIONS {
                    connections.fetch_sub(1, Ordering::SeqCst);
                    let _ = reject_busy(stream);
                    continue;
                }
                let guard = ConnectionGuard {
                    count: Arc::clone(&connections),
                };
                let state = Arc::clone(&state);
                let token = token.clone();
                let shutdown = Arc::clone(&shutdown);
                let _ = thread::Builder::new()
                    .name("weave-http-conn".into())
                    .spawn(move || {
                        let _guard = guard;
                        handle_connection(stream, &state, &token, port, &shutdown);
                    });
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(ACCEPT_BACKOFF);
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => thread::sleep(Duration::from_millis(50)),
        }
    }
}

struct ConnectionGuard {
    count: Arc<AtomicUsize>,
}

impl Drop for ConnectionGuard {
    fn drop(&mut self) {
        self.count.fetch_sub(1, Ordering::SeqCst);
    }
}

fn reject_busy(mut stream: TcpStream) -> std::io::Result<()> {
    let body = b"server busy\n";
    let _ = write!(
        stream,
        "HTTP/1.1 503 Service Unavailable\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(body)
}

fn studio_lock(state: &Arc<Mutex<Studio>>) -> MutexGuard<'_, Studio> {
    state.lock().unwrap_or_else(|poison| poison.into_inner())
}

struct Request {
    method: String,
    path: String,
    query: BTreeMap<String, String>,
    headers: BTreeMap<String, String>,
    body: Vec<u8>,
}

impl Request {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).map(String::as_str)
    }

    fn query(&self, name: &str) -> Option<&str> {
        self.query.get(name).map(String::as_str)
    }
}

#[derive(Debug)]
struct Failure {
    status: u16,
    kind: ErrorKind,
    message: String,
}

impl Failure {
    fn new(status: u16, message: impl Into<String>) -> Self {
        Failure {
            status,
            kind: kind_for_status(status),
            message: message.into(),
        }
    }
}

fn kind_for_status(status: u16) -> ErrorKind {
    match status {
        401 | 403 | 405 => ErrorKind::Unsupported,
        404 => ErrorKind::NotFound,
        413 => ErrorKind::Limit,
        500 => ErrorKind::Io,
        _ => ErrorKind::InvalidValue,
    }
}

fn handle_connection(
    mut stream: TcpStream,
    state: &Arc<Mutex<Studio>>,
    token: &str,
    port: u16,
    shutdown: &Arc<AtomicBool>,
) {
    // BSD-derived kernels can inherit O_NONBLOCK from the listener. Clear it
    // explicitly so blocking reads with timeouts behave consistently.
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(CONNECTION_TIMEOUT));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
    let request = match read_request(&mut stream) {
        Ok(request) => request,
        Err(failure) => {
            let _ = respond_error(&mut stream, failure.status, &failure.message);
            return;
        }
    };
    if !host_allowed(&request, port) {
        let _ = respond_error(&mut stream, 403, "Host is not the Studio loopback address");
        return;
    }
    if request.path == "/" || request.path == "/index.html" {
        if request.method != "GET" {
            let _ = respond_error(&mut stream, 405, "method not allowed");
            return;
        }
        if !authorized(&request, token) {
            let _ = respond_unauthorized(&mut stream);
            return;
        }
        let cookie =
            format!("weave_token={token}; HttpOnly; SameSite=Strict; Path=/; Max-Age=86400");
        let _ = respond(
            &mut stream,
            200,
            "text/html; charset=utf-8",
            &[("Set-Cookie", cookie)],
            assets::INDEX_HTML.as_bytes(),
        );
        return;
    }
    match request.path.as_str() {
        "/app.js" => {
            if request.method != "GET" {
                let _ = respond_error(&mut stream, 405, "method not allowed");
                return;
            }
            let _ = respond(
                &mut stream,
                200,
                "text/javascript; charset=utf-8",
                &[],
                assets::APP_JS.as_bytes(),
            );
            return;
        }
        "/style.css" => {
            if request.method != "GET" {
                let _ = respond_error(&mut stream, 405, "method not allowed");
                return;
            }
            let _ = respond(
                &mut stream,
                200,
                "text/css; charset=utf-8",
                &[],
                assets::STYLE_CSS.as_bytes(),
            );
            return;
        }
        "/favicon.svg" => {
            if request.method != "GET" {
                let _ = respond_error(&mut stream, 405, "method not allowed");
                return;
            }
            let _ = respond(
                &mut stream,
                200,
                "image/svg+xml",
                &[],
                assets::FAVICON_SVG.as_bytes(),
            );
            return;
        }
        _ => {}
    }
    if request.path.starts_with("/api/") {
        handle_api(stream, request, state, token, port, shutdown);
    } else {
        let _ = respond_error(&mut stream, 404, "not found");
    }
}

fn read_request(stream: &mut TcpStream) -> std::result::Result<Request, Failure> {
    let clone = stream
        .try_clone()
        .map_err(|error| Failure::new(400, format!("cannot read request: {error}")))?;
    let mut reader = BufReader::new(clone);
    let line = read_line_limited(&mut reader, REQUEST_LINE_MAX)
        .map_err(|error| Failure::new(400, format!("request line: {error}")))?
        .ok_or_else(|| Failure::new(400, "empty request"))?;
    let line =
        std::str::from_utf8(&line).map_err(|_| Failure::new(400, "request line is not UTF-8"))?;
    let mut parts = line.split(' ');
    let method = parts
        .next()
        .filter(|part| !part.is_empty())
        .ok_or_else(|| Failure::new(400, "missing method"))?;
    let target = parts
        .next()
        .ok_or_else(|| Failure::new(400, "missing request target"))?;
    let version = parts
        .next()
        .ok_or_else(|| Failure::new(400, "missing HTTP version"))?;
    if parts.next().is_some() {
        return Err(Failure::new(400, "malformed request line"));
    }
    if version != "HTTP/1.1" && version != "HTTP/1.0" {
        return Err(Failure::new(505, "unsupported HTTP version"));
    }
    if !matches!(method, "GET" | "POST") {
        return Err(Failure::new(405, "only GET and POST are supported"));
    }
    if !target.starts_with('/') {
        return Err(Failure::new(400, "request target must start with `/`"));
    }
    let (path, query_text) = match target.split_once('?') {
        Some((path, query)) => (path, Some(query)),
        None => (target, None),
    };
    if path.len() > 2048 || !path.is_ascii() {
        return Err(Failure::new(414, "request path is too long or not ASCII"));
    }
    let query = match query_text {
        Some(text) => parse_query(text)?,
        None => BTreeMap::new(),
    };

    let mut headers: BTreeMap<String, String> = BTreeMap::new();
    let mut header_bytes = 0usize;
    let mut headers_done = false;
    for _ in 0..128 {
        let line = read_line_limited(&mut reader, HEADER_LINE_MAX)
            .map_err(|error| Failure::new(400, format!("header: {error}")))?
            .ok_or_else(|| Failure::new(400, "truncated headers"))?;
        header_bytes = header_bytes.saturating_add(line.len() + 2);
        if header_bytes > MAX_HTTP_HEADERS {
            return Err(Failure::new(431, "request headers are too large"));
        }
        if line.is_empty() {
            headers_done = true;
            break;
        }
        let text =
            std::str::from_utf8(&line).map_err(|_| Failure::new(400, "header is not UTF-8"))?;
        let (name, value) = text
            .split_once(':')
            .ok_or_else(|| Failure::new(400, "malformed header"))?;
        let name = name.trim();
        if name.is_empty()
            || !name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        {
            return Err(Failure::new(400, "invalid header name"));
        }
        let value = value.trim();
        if value.chars().any(|ch| ch.is_control() && ch != '\t') {
            return Err(Failure::new(400, "control character in header"));
        }
        let name = name.to_ascii_lowercase();
        if let Some(previous) = headers.get(&name) {
            if previous != value {
                return Err(Failure::new(400, "conflicting duplicate header"));
            }
        }
        headers.insert(name, value.to_string());
    }
    if !headers_done {
        return Err(Failure::new(431, "too many request headers"));
    }
    if headers.get("transfer-encoding").is_some() {
        return Err(Failure::new(
            411,
            "chunked request bodies are not supported",
        ));
    }
    let content_length = match headers.get("content-length") {
        Some(text) => text
            .parse::<usize>()
            .map_err(|_| Failure::new(400, "invalid Content-Length"))?,
        None => 0,
    };
    if content_length > MAX_HTTP_BODY {
        return Err(Failure::new(413, "request body is too large"));
    }
    let mut body = vec![0u8; content_length];
    if content_length > 0 {
        reader
            .read_exact(&mut body)
            .map_err(|error| Failure::new(400, format!("request body: {error}")))?;
    }
    Ok(Request {
        method: method.to_string(),
        path: path.to_string(),
        query,
        headers,
        body,
    })
}

fn read_line_limited(
    reader: &mut BufReader<TcpStream>,
    limit: usize,
) -> std::io::Result<Option<Vec<u8>>> {
    let mut line = Vec::new();
    let read = reader
        .by_ref()
        .take(limit as u64 + 1)
        .read_until(b'\n', &mut line)?;
    if read == 0 {
        return Ok(None);
    }
    if line.len() > limit {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "line exceeds limit",
        ));
    }
    if line.last() != Some(&b'\n') {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "line is not newline terminated",
        ));
    }
    if line.ends_with(b"\r\n") {
        line.truncate(line.len() - 2);
    } else {
        line.truncate(line.len() - 1);
    }
    Ok(Some(line))
}

fn parse_query(text: &str) -> std::result::Result<BTreeMap<String, String>, Failure> {
    if text.len() > QUERY_MAX {
        return Err(Failure::new(414, "query is too long"));
    }
    let mut query = BTreeMap::new();
    if text.is_empty() {
        return Ok(query);
    }
    for pair in text.split('&').take(64) {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        let key = percent_decode(key).ok_or_else(|| Failure::new(400, "invalid query escape"))?;
        let value =
            percent_decode(value).ok_or_else(|| Failure::new(400, "invalid query escape"))?;
        if key.is_empty() {
            continue;
        }
        query.insert(key, value);
    }
    Ok(query)
}

fn percent_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'+' => {
                out.push(b' ');
                index += 1;
            }
            b'%' => {
                let high = *bytes.get(index + 1)?;
                let low = *bytes.get(index + 2)?;
                let high = (high as char).to_digit(16)? as u8;
                let low = (low as char).to_digit(16)? as u8;
                out.push((high << 4) | low);
                index += 3;
            }
            byte => {
                out.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8(out).ok()
}

fn host_allowed(request: &Request, port: u16) -> bool {
    let Some(host) = request.header("host") else {
        return false;
    };
    let allowed = [
        format!("127.0.0.1:{port}"),
        format!("localhost:{port}"),
        "127.0.0.1".to_string(),
        "localhost".to_string(),
    ];
    allowed.iter().any(|candidate| candidate == host)
}

fn origin_allowed(request: &Request, port: u16) -> bool {
    match request.header("origin") {
        None => true,
        Some(origin) => {
            origin == format!("http://127.0.0.1:{port}")
                || origin == format!("http://localhost:{port}")
        }
    }
}

fn authorized(request: &Request, token: &str) -> bool {
    if let Some(value) = request.header("x-weave-token") {
        if constant_time_eq(value.as_bytes(), token.as_bytes()) {
            return true;
        }
    }
    if let Some(value) = request.header("authorization") {
        let value = value
            .strip_prefix("Bearer ")
            .or_else(|| value.strip_prefix("bearer "));
        if let Some(value) = value {
            if constant_time_eq(value.as_bytes(), token.as_bytes()) {
                return true;
            }
        }
    }
    if let Some(value) = request.query("token") {
        if constant_time_eq(value.as_bytes(), token.as_bytes()) {
            return true;
        }
    }
    if let Some(cookie) = request.header("cookie") {
        for part in cookie.split(';').take(32) {
            let (name, value) = match part.trim().split_once('=') {
                Some(pair) => pair,
                None => continue,
            };
            if name == "weave_token" && constant_time_eq(value.as_bytes(), token.as_bytes()) {
                return true;
            }
        }
    }
    false
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut difference = 0u8;
    for (a, b) in left.iter().zip(right) {
        difference |= a ^ b;
    }
    difference == 0
}

fn handle_api(
    mut stream: TcpStream,
    request: Request,
    state: &Arc<Mutex<Studio>>,
    token: &str,
    port: u16,
    shutdown: &Arc<AtomicBool>,
) {
    if !authorized(&request, token) {
        let _ = respond_unauthorized(&mut stream);
        return;
    }
    if request.method == "POST" && !origin_allowed(&request, port) {
        let _ = respond_error(&mut stream, 403, "cross-origin request rejected");
        return;
    }
    let path = request.path.as_str();
    let result: std::result::Result<(), Failure> = match (request.method.as_str(), path) {
        ("GET", "/api/health") => {
            let studio = studio_lock(state);
            respond_json(&mut stream, 200, &api::health_json(&studio)).map_err(io_failure)
        }
        ("GET", "/api/state") => {
            let studio = studio_lock(state);
            respond_json(&mut stream, 200, &api::state_json(&studio)).map_err(io_failure)
        }
        ("GET", "/api/scenarios") => {
            respond_json(&mut stream, 200, &api::scenarios_only()).map_err(io_failure)
        }
        ("GET", "/api/export") => {
            let body = {
                let studio = studio_lock(state);
                api::dot(&studio)
            };
            respond(
                &mut stream,
                200,
                "text/vnd.graphviz; charset=utf-8",
                &[(
                    "Content-Disposition",
                    "attachment; filename=\"weave.dot\"".to_string(),
                )],
                body.as_bytes(),
            )
            .map_err(io_failure)
        }
        ("GET", "/api/events") => {
            serve_events(stream, state, shutdown);
            return;
        }
        ("POST", "/api/commit") => with_json(&request, |body| {
            let transaction = api::parse_transaction(body).map_err(core_to_http)?;
            let mut studio = studio_lock(state);
            let report = studio.commit(&transaction).map_err(core_to_http)?;
            respond_json(
                &mut stream,
                200,
                &Json::object([
                    ("ok", Json::Bool(true)),
                    ("report", api::report_json(&report)),
                ]),
            )
            .map_err(io_failure)
        }),
        ("POST", "/api/rebuild") => {
            let mut studio = studio_lock(state);
            match studio.rebuild() {
                Ok(report) => respond_json(
                    &mut stream,
                    200,
                    &Json::object([
                        ("ok", Json::Bool(true)),
                        ("report", api::report_json(&report)),
                    ]),
                )
                .map_err(io_failure),
                Err(error) => respond_core_error(&mut stream, &error).map_err(io_failure),
            }
        }
        ("POST", "/api/reset") => with_json(&request, |body| {
            let scenario = api::parse_scenario(body).map_err(core_to_http)?;
            let mut studio = studio_lock(state);
            studio.reset(&scenario).map_err(core_to_http)?;
            respond_json(
                &mut stream,
                200,
                &Json::object([("ok", Json::Bool(true)), ("scenario", Json::from(scenario))]),
            )
            .map_err(io_failure)
        }),
        ("POST", "/api/query") => with_json(&request, |body| {
            let mut studio = studio_lock(state);
            let (name, kind, inputs) = api::parse_query(body, &studio).map_err(core_to_http)?;
            let id = studio
                .add_query(&name, kind, inputs)
                .map_err(core_to_http)?;
            respond_json(
                &mut stream,
                200,
                &Json::object([("ok", Json::Bool(true)), ("id", Json::from(id))]),
            )
            .map_err(io_failure)
        }),
        ("POST", "/api/query/remove") => with_json(&request, |body| {
            let id = api::parse_query_id(body).map_err(core_to_http)?;
            let mut studio = studio_lock(state);
            studio.remove_query(id).map_err(core_to_http)?;
            respond_json(&mut stream, 200, &Json::object([("ok", Json::Bool(true))]))
                .map_err(io_failure)
        }),
        ("POST", "/api/cache/verify") => {
            let mut studio = studio_lock(state);
            match studio.verify_cache() {
                Some(report) => respond_json(
                    &mut stream,
                    200,
                    &Json::object([
                        ("ok", Json::Bool(true)),
                        ("checked", Json::from(report.checked)),
                        ("valid", Json::from(report.valid)),
                        ("corrupt", Json::from(report.corrupt)),
                        ("removed", Json::from(report.removed)),
                    ]),
                )
                .map_err(io_failure),
                None => respond_json(
                    &mut stream,
                    200,
                    &Json::object([
                        ("ok", Json::Bool(false)),
                        ("error", Json::from("cache disabled")),
                    ]),
                )
                .map_err(io_failure),
            }
        }
        ("POST", "/api/cache/remove") => with_json(&request, |body| {
            let key = body.get("key").and_then(Json::as_str).ok_or_else(|| {
                core_to_http(Error::new(ErrorKind::InvalidValue, "missing cache key"))
            })?;
            let mut studio = studio_lock(state);
            let removed = studio.remove_cache_entry(key).map_err(core_to_http)?;
            if !removed {
                return Err(core_to_http(Error::new(
                    ErrorKind::NotFound,
                    "cache entry not found",
                )));
            }
            respond_json(
                &mut stream,
                200,
                &Json::object([("ok", Json::Bool(true)), ("removed", Json::Bool(true))]),
            )
            .map_err(io_failure)
        }),
        ("POST", "/api/cache/clear") => {
            let mut studio = studio_lock(state);
            match studio.clear_cache() {
                Some(removed) => respond_json(
                    &mut stream,
                    200,
                    &Json::object([("ok", Json::Bool(true)), ("removed", Json::from(removed))]),
                )
                .map_err(io_failure),
                None => respond_json(
                    &mut stream,
                    200,
                    &Json::object([
                        ("ok", Json::Bool(false)),
                        ("error", Json::from("cache disabled")),
                    ]),
                )
                .map_err(io_failure),
            }
        }
        (_, path) if is_api_path(path) => {
            let _ = respond_error(&mut stream, 405, "method not allowed");
            return;
        }
        _ => {
            let _ = respond_error(&mut stream, 404, "unknown API endpoint");
            return;
        }
    };
    if let Err(error) = result {
        let _ = respond_failure(&mut stream, &error);
    }
}

fn io_failure(error: std::io::Error) -> Failure {
    Failure::new(500, format!("response write failed: {error}"))
}

fn is_api_path(path: &str) -> bool {
    matches!(
        path,
        "/api/health"
            | "/api/state"
            | "/api/scenarios"
            | "/api/export"
            | "/api/events"
            | "/api/commit"
            | "/api/rebuild"
            | "/api/reset"
            | "/api/query"
            | "/api/query/remove"
            | "/api/cache/verify"
            | "/api/cache/remove"
            | "/api/cache/clear"
    )
}

fn with_json<F>(request: &Request, action: F) -> std::result::Result<(), Failure>
where
    F: FnOnce(&Json) -> std::result::Result<(), Failure>,
{
    let body = json::parse(&request.body).map_err(core_to_http)?;
    action(&body)
}

fn core_to_http(error: Error) -> Failure {
    let status = match error.kind() {
        ErrorKind::NotFound => 404,
        ErrorKind::Cycle | ErrorKind::Unsupported | ErrorKind::Duplicate => 409,
        ErrorKind::Limit => 413,
        ErrorKind::Io | ErrorKind::Corrupt => 500,
        _ => 400,
    };
    Failure {
        status,
        kind: error.kind(),
        message: error.message().to_string(),
    }
}

fn respond_core_error(stream: &mut TcpStream, error: &Error) -> std::io::Result<()> {
    let status = match error.kind() {
        ErrorKind::NotFound => 404,
        ErrorKind::Cycle | ErrorKind::Unsupported | ErrorKind::Duplicate => 409,
        ErrorKind::Limit => 413,
        ErrorKind::Io | ErrorKind::Corrupt => 500,
        _ => 400,
    };
    let body = api::error_json(error).to_string();
    respond(
        stream,
        status,
        "application/json; charset=utf-8",
        &[],
        body.as_bytes(),
    )
}

fn respond_json(stream: &mut TcpStream, status: u16, body: &Json) -> std::io::Result<()> {
    let text = body.to_string();
    respond(
        stream,
        status,
        "application/json; charset=utf-8",
        &[],
        text.as_bytes(),
    )
}

fn respond_failure(stream: &mut TcpStream, failure: &Failure) -> std::io::Result<()> {
    let error = Error::new(failure.kind, failure.message.as_str());
    let body = api::error_json(&error).to_string();
    respond(
        stream,
        failure.status,
        "application/json; charset=utf-8",
        &[],
        body.as_bytes(),
    )
}

fn respond_error(stream: &mut TcpStream, status: u16, message: &str) -> std::io::Result<()> {
    let body = api::error_json(&Error::new(kind_for_status(status), message)).to_string();
    respond(
        stream,
        status,
        "application/json; charset=utf-8",
        &[],
        body.as_bytes(),
    )
}

fn respond_unauthorized(stream: &mut TcpStream) -> std::io::Result<()> {
    let body = b"unauthorized: open the tokenized Studio URL\n";
    respond(
        stream,
        401,
        "text/plain; charset=utf-8",
        &[("WWW-Authenticate", "Bearer".to_string())],
        body,
    )
}

fn status_reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        204 => "No Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        409 => "Conflict",
        411 => "Length Required",
        413 => "Payload Too Large",
        414 => "URI Too Long",
        417 => "Expectation Failed",
        431 => "Request Header Fields Too Large",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        505 => "HTTP Version Not Supported",
        _ => "Error",
    }
}

fn security_headers() -> String {
    "X-Content-Type-Options: nosniff\r\n\
     Referrer-Policy: no-referrer\r\n\
     X-Frame-Options: DENY\r\n\
     Cache-Control: no-store\r\n\
     Content-Security-Policy: default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data:; connect-src 'self'; base-uri 'none'; frame-ancestors 'none'; form-action 'none'\r\n"
        .to_string()
}

fn respond(
    stream: &mut TcpStream,
    status: u16,
    content_type: &str,
    extra: &[(&str, String)],
    body: &[u8],
) -> std::io::Result<()> {
    let mut head = format!(
        "HTTP/1.1 {status} {}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\nServer: weave-studio\r\n{}",
        status_reason(status),
        body.len(),
        security_headers()
    );
    for (name, value) in extra {
        if value.contains('\r') || value.contains('\n') {
            continue;
        }
        head.push_str(name);
        head.push_str(": ");
        head.push_str(value);
        head.push_str("\r\n");
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()
}

fn respond_sse_headers(stream: &mut TcpStream) -> std::io::Result<()> {
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache, no-transform\r\nConnection: keep-alive\r\nServer: weave-studio\r\n{}\r\nretry: 800\r\n\r\n",
        security_headers()
    );
    stream.write_all(head.as_bytes())?;
    stream.flush()
}

fn serve_events(mut stream: TcpStream, state: &Arc<Mutex<Studio>>, shutdown: &Arc<AtomicBool>) {
    let watcher = {
        let mut studio = studio_lock(state);
        match studio.subscribe_events() {
            Ok(id) => id,
            Err(_) => {
                let _ = respond_error(&mut stream, 503, "too many observers");
                return;
            }
        }
    };
    if respond_sse_headers(&mut stream).is_err() {
        let mut studio = studio_lock(state);
        let _ = studio.unsubscribe_events(watcher);
        return;
    }
    let start = Instant::now();
    let mut last_heartbeat = Instant::now();
    while !shutdown.load(Ordering::Relaxed) && start.elapsed() < SSE_MAX_DURATION {
        thread::sleep(SSE_TICK);
        let events = {
            let mut studio = studio_lock(state);
            match studio.drain_events(watcher, 32) {
                Ok(events) => events,
                Err(_) => break,
            }
        };
        for event in events {
            let data = api::event_json(&event).to_string();
            if write!(stream, "event: change\ndata: {data}\n\n").is_err() {
                let mut studio = studio_lock(state);
                let _ = studio.unsubscribe_events(watcher);
                return;
            }
        }
        if last_heartbeat.elapsed() >= SSE_HEARTBEAT {
            if write!(stream, ": heartbeat\n\n").is_err() {
                let mut studio = studio_lock(state);
                let _ = studio.unsubscribe_events(watcher);
                return;
            }
            last_heartbeat = Instant::now();
        }
        if stream.flush().is_err() {
            let mut studio = studio_lock(state);
            let _ = studio.unsubscribe_events(watcher);
            return;
        }
    }
    let mut studio = studio_lock(state);
    let _ = studio.unsubscribe_events(watcher);
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOKEN: &str = "test-token-1234567890";

    fn request(method: &str, target: &str) -> Request {
        Request {
            method: method.into(),
            path: target.split('?').next().unwrap().into(),
            query: target
                .split_once('?')
                .map(|(_, query)| parse_query(query).unwrap())
                .unwrap_or_default(),
            headers: BTreeMap::new(),
            body: Vec::new(),
        }
    }

    #[test]
    fn token_forms_are_accepted() {
        let mut req = request("GET", "/api/state");
        assert!(!authorized(&req, TOKEN));
        req.headers.insert("x-weave-token".into(), TOKEN.into());
        assert!(authorized(&req, TOKEN));
        req.headers.clear();
        req.headers
            .insert("authorization".into(), format!("Bearer {TOKEN}"));
        assert!(authorized(&req, TOKEN));
        req.headers.clear();
        req.headers.insert(
            "cookie".into(),
            format!("theme=dark; weave_token={TOKEN}; x=1"),
        );
        assert!(authorized(&req, TOKEN));
        req.headers.clear();
        let req = request("GET", &format!("/api/state?token={TOKEN}"));
        assert!(authorized(&req, TOKEN));
    }

    #[test]
    fn wrong_tokens_are_rejected() {
        let mut req = request("GET", "/api/state?token=nope");
        assert!(!authorized(&req, TOKEN));
        req.headers
            .insert("authorization".into(), "Bearer other".into());
        assert!(!authorized(&req, TOKEN));
    }

    #[test]
    fn host_and_origin_are_checked() {
        let mut req = request("GET", "/api/state");
        assert!(!host_allowed(&req, 9000));
        req.headers.insert("host".into(), "127.0.0.1:9000".into());
        assert!(host_allowed(&req, 9000));
        assert!(!host_allowed(&req, 9001));
        req.headers
            .insert("host".into(), "evil.example:9000".into());
        assert!(!host_allowed(&req, 9000));
        req.headers
            .insert("origin".into(), "http://127.0.0.1:9000".into());
        assert!(origin_allowed(&req, 9000));
        req.headers
            .insert("origin".into(), "http://evil.example".into());
        assert!(!origin_allowed(&req, 9000));
        req.headers.remove("origin");
        assert!(origin_allowed(&req, 9000));
    }

    #[test]
    fn query_decoder_is_bounded_and_strict() {
        let query = parse_query("token=a%2Fb&x=hello+world").unwrap();
        assert_eq!(query.get("token").map(String::as_str), Some("a/b"));
        assert_eq!(query.get("x").map(String::as_str), Some("hello world"));
        assert!(parse_query("x=%zz").is_err());
        assert!(parse_query("x=%2").is_err());
        assert!(parse_query(&"a".repeat(QUERY_MAX + 1)).is_err());
    }

    #[test]
    fn token_generation_is_long_and_unique() {
        let a = generate_token();
        let b = generate_token();
        assert_eq!(a.len(), 64);
        assert!(a.bytes().all(|byte| byte.is_ascii_hexdigit()));
        assert_ne!(a, b);
    }

    #[test]
    fn constant_time_comparison() {
        assert!(constant_time_eq(b"abc", b"abc"));
        assert!(!constant_time_eq(b"abc", b"abd"));
        assert!(!constant_time_eq(b"abc", b"ab"));
        assert!(!constant_time_eq(b"", b"a"));
    }

    #[test]
    fn percent_decoding_preserves_utf8() {
        assert_eq!(percent_decode("caf%C3%A9").unwrap(), "café");
        assert!(percent_decode("%ff").is_none());
    }

    #[test]
    fn request_without_body_is_safe() {
        let req = request("POST", "/api/commit");
        assert_eq!(req.body.len(), 0);
        assert!(req.path == "/api/commit");
    }

    #[test]
    fn failure_status_maps_to_error_kinds() {
        let mapped = core_to_http(Error::new(ErrorKind::Cycle, "x"));
        assert_eq!(mapped.status, 409);
        let mapped = core_to_http(Error::new(ErrorKind::Limit, "x"));
        assert_eq!(mapped.status, 413);
    }
}
