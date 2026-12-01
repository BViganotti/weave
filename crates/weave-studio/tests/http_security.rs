//! Raw HTTP protocol and security tests for the Studio listener.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;
use weave_studio::{ServerConfig, ServerHandle, Studio, StudioConfig};

const TOKEN: &str = "security-token-0123456789abcdef";

struct Response {
    status: u16,
    headers: BTreeMap<String, String>,
    body: String,
}

fn start() -> (ServerHandle, u16) {
    let studio = Studio::new(StudioConfig::memory()).unwrap();
    let server = ServerHandle::start(
        ServerConfig {
            port: 0,
            token: Some(TOKEN.into()),
            open_browser: false,
        },
        studio,
    )
    .unwrap();
    let port = server.addr().port();
    (server, port)
}

fn raw(port: u16, request: &str) -> Response {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    stream.write_all(request.as_bytes()).unwrap();
    stream.flush().unwrap();
    let mut bytes = Vec::new();
    stream.read_to_end(&mut bytes).unwrap();
    parse(&bytes)
}

fn parse(bytes: &[u8]) -> Response {
    let split = bytes
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .expect("header terminator");
    let head = std::str::from_utf8(&bytes[..split]).unwrap();
    let mut lines = head.split("\r\n");
    let status = lines
        .next()
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    let mut headers = BTreeMap::new();
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
        }
    }
    Response {
        status,
        headers,
        body: String::from_utf8_lossy(&bytes[split + 4..]).into_owned(),
    }
}

fn get(port: u16, target: &str, headers: &str) -> Response {
    raw(
        port,
        &format!("GET {target} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{headers}\r\n"),
    )
}

#[test]
fn malformed_requests_get_structured_errors() {
    let (_server, port) = start();
    let bad_line = raw(port, "NOTHTTP\r\n\r\n");
    assert_eq!(bad_line.status, 400);

    let no_host = raw(port, "GET /api/health HTTP/1.1\r\n\r\n");
    assert_eq!(no_host.status, 403);

    let chunked = raw(
        port,
        &format!(
            "POST /api/commit HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {TOKEN}\r\nTransfer-Encoding: chunked\r\n\r\n"
        ),
    );
    assert_eq!(chunked.status, 411);

    let put = raw(
        port,
        "PUT /api/health HTTP/1.1\r\nHost: 127.0.0.1:8799\r\n\r\n",
    );
    assert_eq!(put.status, 405);

    let bad_query = get(port, "/api/health?token=%zz", "");
    assert_eq!(bad_query.status, 400);
}

#[test]
fn oversized_and_conflicting_headers_are_rejected() {
    let (_server, port) = start();
    let long = "x".repeat(5000);
    let oversized = raw(
        port,
        &format!("GET /api/health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-Long: {long}\r\n\r\n"),
    );
    assert_eq!(oversized.status, 400);

    let conflict = raw(
        port,
        &format!(
            "GET /api/health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nHost: evil.example\r\n\r\n"
        ),
    );
    assert_eq!(conflict.status, 400);
}

#[test]
fn paths_are_not_filesystem_paths() {
    let (_server, port) = start();
    let traversal = get(port, "/../../../../etc/passwd", "");
    assert_eq!(traversal.status, 404);
    assert!(!traversal.body.contains("root:"));
    let missing = get(
        port,
        "/api/does-not-exist",
        &format!("Authorization: Bearer {TOKEN}\r\n"),
    );
    assert_eq!(missing.status, 404);
    assert!(missing.body.contains("unknown API endpoint"));
}

#[test]
fn token_query_cookie_and_origin_policy() {
    let (_server, port) = start();
    let query = get(port, &format!("/api/health?token={TOKEN}"), "");
    assert_eq!(query.status, 200);
    let unauthorized = get(port, "/api/health", "");
    assert_eq!(unauthorized.status, 401);

    let root = get(port, &format!("/?token={TOKEN}"), "");
    assert_eq!(root.status, 200);
    let cookie = root.headers.get("set-cookie").unwrap();
    assert!(cookie.contains("HttpOnly"));
    let state = get(
        port,
        "/api/state",
        &format!("Cookie: weave_token={TOKEN}\r\n"),
    );
    assert_eq!(state.status, 200);

    let cross_site = raw(
        port,
        &format!(
            "POST /api/commit HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {TOKEN}\r\nOrigin: http://evil.example\r\nContent-Type: application/json\r\nContent-Length: 9\r\n\r\n{{\"ops\":[]}}"
        ),
    );
    assert_eq!(cross_site.status, 403);
}

#[test]
fn security_headers_and_csp_are_present() {
    let (_server, port) = start();
    let root = get(port, &format!("/?token={TOKEN}"), "");
    for header in [
        "content-security-policy",
        "x-content-type-options",
        "x-frame-options",
        "referrer-policy",
        "cache-control",
    ] {
        assert!(root.headers.contains_key(header), "missing {header}");
    }
    let csp = root.headers.get("content-security-policy").unwrap();
    assert!(csp.contains("default-src 'self'"));
    assert!(csp.contains("frame-ancestors 'none'"));
    assert!(!root.body.contains("http://cdn."));
    assert!(!root.body.contains("https://cdn."));

    let short = get(port, "/api/health?token=short", "");
    assert_eq!(short.status, 401);
    assert!(!short.body.contains(TOKEN));

    let export = get(port, &format!("/api/export?token={TOKEN}"), "");
    assert_eq!(export.status, 200);
    assert!(export
        .headers
        .get("content-type")
        .unwrap()
        .contains("graphviz"));
    assert!(export.body.starts_with("digraph weave"));
    assert!(export.body.contains("style=dashed"));
    assert!(export
        .headers
        .get("content-disposition")
        .unwrap()
        .contains("weave.dot"));

    let state = get(port, &format!("/api/state?token={TOKEN}"), "");
    assert_eq!(state.status, 200);
    let key = {
        let marker = "\"key\":\"";
        let start = state.body.find(marker).expect("cache key") + marker.len();
        state.body[start..start + 64].to_string()
    };
    let body = format!("{{\"key\":\"{key}\"}}");
    let request = format!(
        "POST /api/cache/remove HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {TOKEN}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    let removed = raw(port, &request);
    assert_eq!(removed.status, 200, "{}", removed.body);
    let again = raw(port, &request);
    assert_eq!(again.status, 404);
}
