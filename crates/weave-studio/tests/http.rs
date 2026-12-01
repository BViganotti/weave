//! End-to-end HTTP/SSE tests over a real loopback socket.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::thread;
use std::time::Duration;
use weave_studio::json::{self, Json};
use weave_studio::{ServerConfig, ServerHandle, Studio, StudioConfig};

const TOKEN: &str = "integration-token-abcdefghijklmnop";

struct TestServer {
    handle: ServerHandle,
    port: u16,
}

impl TestServer {
    fn start() -> Self {
        let studio = Studio::new(StudioConfig::memory()).expect("studio");
        let handle = ServerHandle::start(
            ServerConfig {
                port: 0,
                token: Some(TOKEN.to_string()),
                open_browser: false,
            },
            studio,
        )
        .expect("server");
        let port = handle.addr().port();
        TestServer { handle, port }
    }
}

struct Response {
    status: u16,
    headers: BTreeMap<String, String>,
    body: Vec<u8>,
}

impl Response {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    fn json(&self) -> Json {
        json::parse(&self.body).expect("json response")
    }
}

fn request(
    port: u16,
    method: &str,
    target: &str,
    headers: &[(&str, &str)],
    body: Option<&[u8]>,
) -> Response {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect");
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    stream
        .set_write_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let has_host = headers
        .iter()
        .any(|(name, _)| name.eq_ignore_ascii_case("host"));
    let mut head = format!("{method} {target} HTTP/1.1\r\n");
    if !has_host {
        head.push_str(&format!("Host: 127.0.0.1:{port}\r\n"));
    }
    for (name, value) in headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    if let Some(body) = body {
        head.push_str(&format!("Content-Length: {}\r\n", body.len()));
        head.push_str("Content-Type: application/json\r\n");
    }
    head.push_str("Connection: close\r\n\r\n");
    stream.write_all(head.as_bytes()).unwrap();
    if let Some(body) = body {
        stream.write_all(body).unwrap();
    }
    stream.flush().unwrap();
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).expect("read response");
    parse_response(&raw)
}

fn parse_response(raw: &[u8]) -> Response {
    let split = raw
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .expect("response header terminator");
    let head = std::str::from_utf8(&raw[..split]).expect("header utf8");
    let body = raw[split + 4..].to_vec();
    let mut lines = head.split("\r\n");
    let status_line = lines.next().expect("status line");
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse::<u16>().ok())
        .expect("status code");
    let mut headers = BTreeMap::new();
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
        }
    }
    Response {
        status,
        headers,
        body,
    }
}

fn auth_headers() -> [(&'static str, &'static str); 1] {
    [("Authorization", "Bearer integration-token-abcdefghijklmnop")]
}

fn commit(server: &TestServer, body: &str) -> Response {
    request(
        server.port,
        "POST",
        "/api/commit",
        &[
            ("Authorization", "Bearer integration-token-abcdefghijklmnop"),
            ("Origin", &format!("http://127.0.0.1:{}", server.port)),
        ],
        Some(body.as_bytes()),
    )
}

#[test]
fn health_requires_token() {
    let server = TestServer::start();
    let unauthorized = request(server.port, "GET", "/api/health", &[], None);
    assert_eq!(unauthorized.status, 401);
    let response = request(server.port, "GET", "/api/health", &auth_headers(), None);
    assert_eq!(response.status, 200);
    let body = response.json();
    assert_eq!(body.get("ok").unwrap().as_bool(), Some(true));
    assert!(body.get("nodes").unwrap().as_i64().unwrap() > 0);
}

#[test]
fn root_issues_strict_cookie() {
    let server = TestServer::start();
    let target = format!("/?token={TOKEN}");
    let response = request(server.port, "GET", &target, &[], None);
    assert_eq!(response.status, 200);
    assert!(response.text().contains("<!doctype html>"));
    let cookie = response.headers.get("set-cookie").expect("set-cookie");
    assert!(cookie.contains("HttpOnly"));
    assert!(cookie.contains("SameSite=Strict"));

    let state = request(
        server.port,
        "GET",
        "/api/state",
        &[("Cookie", "weave_token=integration-token-abcdefghijklmnop")],
        None,
    );
    assert_eq!(state.status, 200);
    assert!(state.json().get("graph").is_some());
}

#[test]
fn root_without_token_is_denied() {
    let server = TestServer::start();
    let response = request(server.port, "GET", "/", &[], None);
    assert_eq!(response.status, 401, "{}", response.text());
}

#[test]
fn static_assets_are_public_and_correctly_typed() {
    let server = TestServer::start();
    let js = request(server.port, "GET", "/app.js", &[], None);
    assert_eq!(js.status, 200, "{}", js.text());
    assert!(js
        .headers
        .get("content-type")
        .unwrap()
        .contains("javascript"));
    let css = request(server.port, "GET", "/style.css", &[], None);
    assert_eq!(css.status, 200);
    assert!(css
        .headers
        .get("content-type")
        .unwrap()
        .contains("text/css"));
    let icon = request(server.port, "GET", "/favicon.svg", &[], None);
    assert_eq!(icon.status, 200);
    assert!(icon.headers.get("content-type").unwrap().contains("svg"));
    for response in [&js, &css, &icon] {
        assert_eq!(
            response
                .headers
                .get("x-content-type-options")
                .map(String::as_str),
            Some("nosniff")
        );
    }
}

#[test]
fn commit_updates_state_and_reports_invalidation() {
    let server = TestServer::start();
    let response = commit(
        &server,
        r#"{"ops":[{"op":"set_value","node":"A1","value":20}]}"#,
    );
    assert_eq!(response.status, 200, "{}", response.text());
    let body = response.json();
    let report = body.get("report").unwrap();
    assert_eq!(report.get("kind").unwrap().as_str(), Some("commit"));
    assert!(report.get("dirty").unwrap().as_array().unwrap().len() >= 2);
    assert!(report.get("trace").unwrap().as_str().unwrap().len() == 64);

    let state = request(server.port, "GET", "/api/state", &auth_headers(), None);
    assert_eq!(state.status, 200);
    let state = state.json();
    let nodes = state
        .get("graph")
        .unwrap()
        .get("nodes")
        .unwrap()
        .as_array()
        .unwrap();
    let grand = nodes
        .iter()
        .find(|node| node.get("label").unwrap().as_str() == Some("Grand"))
        .expect("Grand node");
    assert_eq!(grand.get("value").unwrap().as_i64(), Some(51));
}

#[test]
fn commit_validation_and_auth_errors_are_json() {
    let server = TestServer::start();
    let unauthorized = request(
        server.port,
        "POST",
        "/api/commit",
        &[("Content-Type", "application/json")],
        Some(br#"{"ops":[]}"#),
    );
    assert_eq!(unauthorized.status, 401);

    let bad_origin = request(
        server.port,
        "POST",
        "/api/commit",
        &[
            ("Authorization", "Bearer integration-token-abcdefghijklmnop"),
            ("Origin", "http://evil.example"),
        ],
        Some(br#"{"ops":[]}"#),
    );
    assert_eq!(bad_origin.status, 403);

    let bad_json = commit(&server, "{nope");
    assert_eq!(bad_json.status, 400);
    assert_eq!(
        bad_json
            .json()
            .get("error")
            .unwrap()
            .get("kind")
            .unwrap()
            .as_str(),
        Some("invalid_value")
    );

    let bad_node = commit(
        &server,
        r#"{"ops":[{"op":"set_value","node":"Missing","value":1}]}"#,
    );
    assert_eq!(bad_node.status, 404);
    assert_eq!(
        bad_node
            .json()
            .get("error")
            .unwrap()
            .get("kind")
            .unwrap()
            .as_str(),
        Some("not_found")
    );

    let type_error = commit(
        &server,
        r#"{"ops":[{"op":"set_value","node":"A1","value":"text"}]}"#,
    );
    assert_eq!(type_error.status, 400, "{}", type_error.text());
    assert_eq!(
        type_error
            .json()
            .get("error")
            .unwrap()
            .get("kind")
            .unwrap()
            .as_str(),
        Some("eval")
    );
}

#[test]
fn bad_host_header_is_rejected() {
    let server = TestServer::start();
    let response = request(
        server.port,
        "GET",
        "/api/state",
        &[
            ("Host", "attacker.example:80"),
            ("Authorization", "Bearer integration-token-abcdefghijklmnop"),
        ],
        None,
    );
    assert_eq!(response.status, 403);
}

#[test]
fn methods_and_paths_are_checked() {
    let server = TestServer::start();
    let wrong_method = request(server.port, "GET", "/api/commit", &auth_headers(), None);
    assert_eq!(wrong_method.status, 405);
    let missing = request(server.port, "GET", "/api/nope", &auth_headers(), None);
    assert_eq!(missing.status, 404);
    let wrong_root_method = request(server.port, "POST", "/", &auth_headers(), None);
    assert_eq!(
        wrong_root_method.status,
        405,
        "{}",
        wrong_root_method.text()
    );
}

#[test]
fn oversized_body_is_rejected_without_reading_it() {
    let server = TestServer::start();
    let mut stream = TcpStream::connect(("127.0.0.1", server.port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let head = format!(
        "POST /api/commit HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {TOKEN}\r\nContent-Length: 2000000\r\n\r\n",
        server.port
    );
    stream.write_all(head.as_bytes()).unwrap();
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).unwrap();
    let response = parse_response(&raw);
    assert_eq!(response.status, 413);
}

#[test]
fn query_endpoints_work() {
    let server = TestServer::start();
    let created = request(
        server.port,
        "POST",
        "/api/query",
        &[
            ("Authorization", "Bearer integration-token-abcdefghijklmnop"),
            ("Origin", &format!("http://127.0.0.1:{}", server.port)),
        ],
        Some(br#"{"name":"A1 only","kind":"sum","inputs":["A1"]}"#),
    );
    assert_eq!(created.status, 200, "{}", created.text());
    let id = created.json().get("id").unwrap().as_i64().unwrap();

    let state = request(server.port, "GET", "/api/state", &auth_headers(), None).json();
    let queries = state.get("queries").unwrap().as_array().unwrap();
    assert!(queries
        .iter()
        .any(|query| query.get("name").unwrap().as_str() == Some("A1 only")));

    let removed = request(
        server.port,
        "POST",
        "/api/query/remove",
        &[
            ("Authorization", "Bearer integration-token-abcdefghijklmnop"),
            ("Origin", &format!("http://127.0.0.1:{}", server.port)),
        ],
        Some(format!("{{\"id\":{id}}}").as_bytes()),
    );
    assert_eq!(removed.status, 200);
}

#[test]
fn scenario_reset_and_cache_endpoints_work() {
    let server = TestServer::start();
    let reset = request(
        server.port,
        "POST",
        "/api/reset",
        &[
            ("Authorization", "Bearer integration-token-abcdefghijklmnop"),
            ("Origin", &format!("http://127.0.0.1:{}", server.port)),
        ],
        Some(br#"{"scenario":"metrics"}"#),
    );
    assert_eq!(reset.status, 200, "{}", reset.text());
    let state = request(server.port, "GET", "/api/state", &auth_headers(), None).json();
    assert_eq!(
        state.get("scenario").unwrap().get("id").unwrap().as_str(),
        Some("metrics")
    );
    let verify = request(
        server.port,
        "POST",
        "/api/cache/verify",
        &[
            ("Authorization", "Bearer integration-token-abcdefghijklmnop"),
            ("Origin", &format!("http://127.0.0.1:{}", server.port)),
        ],
        Some(b"{}"),
    );
    assert_eq!(verify.status, 200);
    assert_eq!(verify.json().get("corrupt").unwrap().as_i64(), Some(0));
}

#[test]
fn sse_streams_a_commit_event() {
    let server = TestServer::start();
    let mut stream = TcpStream::connect(("127.0.0.1", server.port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let request = format!(
        "GET /api/events?token={TOKEN} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAccept: text/event-stream\r\n\r\n",
        server.port
    );
    stream.write_all(request.as_bytes()).unwrap();
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    assert!(line.contains("200 OK"), "{line}");
    loop {
        line.clear();
        let read = reader.read_line(&mut line).unwrap();
        assert!(read > 0, "headers ended unexpectedly");
        if line == "\r\n" || line == "\n" {
            break;
        }
    }
    // The retry line is written after subscription.
    line.clear();
    // A heartbeat/retry line may take a moment on a busy test machine.
    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) => panic!("SSE stream closed before retry"),
            Ok(_) => {
                if line.starts_with("retry:") {
                    break;
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => continue,
            Err(error) => panic!("SSE read failed: {error}"),
        }
    }

    thread::sleep(Duration::from_millis(80));
    let committed = commit(
        &server,
        r#"{"ops":[{"op":"set_value","node":"B1","value":5}]}"#,
    );
    assert_eq!(committed.status, 200);

    let mut data = None;
    for _ in 0..80 {
        line.clear();
        let read = reader.read_line(&mut line).unwrap();
        if read == 0 {
            break;
        }
        if let Some(payload) = line.strip_prefix("data: ") {
            let parsed = json::parse(payload.trim().as_bytes()).unwrap();
            data = Some(parsed);
            break;
        }
    }
    let event = data.expect("SSE change event");
    assert_eq!(event.get("type").unwrap().as_str(), Some("change"));
    assert!(event.get("tx_seq").unwrap().as_i64().unwrap() >= 1);
    assert!(event.get("label").unwrap().as_str().is_some());
}

#[test]
fn server_url_contains_token_and_loopback() {
    let server = TestServer::start();
    let url = server.handle.url();
    assert!(url.starts_with("http://127.0.0.1:"));
    assert!(url.contains(TOKEN));
    assert_eq!(server.handle.token(), TOKEN);
}
