use serde_json::Value;
use std::{
    io::{Read, Write},
    net::TcpListener,
    process::{Command, Output},
    sync::{Arc, Mutex},
    thread,
};

fn server(body: String, expected: &'static str) -> (String, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let handle = thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        socket
            .set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .unwrap();
        let mut request = Vec::new();
        let mut buffer = [0u8; 4096];
        loop {
            let n = socket.read(&mut buffer).unwrap();
            if n == 0 {
                break;
            }
            request.extend_from_slice(&buffer[..n]);
            if request.windows(4).any(|w| w == b"\r\n\r\n") {
                break;
            }
        }
        assert!(
            String::from_utf8_lossy(&request).contains(expected),
            "{}",
            String::from_utf8_lossy(&request)
        );
        write!(
            socket,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        )
        .unwrap();
    });
    (url, handle)
}
fn paged_server(bodies: Vec<String>) -> (String, Arc<Mutex<Vec<String>>>, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let requests = Arc::new(Mutex::new(Vec::new()));
    let captured = Arc::clone(&requests);
    let handle = thread::spawn(move || {
        for body in bodies {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                .unwrap();
            let mut request = Vec::new();
            let mut buffer = [0u8; 4096];
            loop {
                let n = socket.read(&mut buffer).unwrap();
                if n == 0 {
                    break;
                }
                request.extend_from_slice(&buffer[..n]);
                if request.windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
            captured
                .lock()
                .unwrap()
                .push(String::from_utf8_lossy(&request).into_owned());
            write!(
                socket,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            )
            .unwrap();
        }
    });
    (url, requests, handle)
}
struct StubResponse {
    status: u16,
    body: String,
    delay: std::time::Duration,
}
fn stub_response(status: u16, body: &str) -> StubResponse {
    StubResponse {
        status,
        body: body.into(),
        delay: std::time::Duration::ZERO,
    }
}
fn paged_status_server(
    responses: Vec<StubResponse>,
) -> (String, Arc<Mutex<Vec<String>>>, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let requests = Arc::new(Mutex::new(Vec::new()));
    let captured = Arc::clone(&requests);
    let handle = thread::spawn(move || {
        for response in responses {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                .unwrap();
            let mut request = Vec::new();
            let mut buffer = [0u8; 4096];
            loop {
                let n = socket.read(&mut buffer).unwrap();
                if n == 0 {
                    break;
                }
                request.extend_from_slice(&buffer[..n]);
                if request.windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
            captured
                .lock()
                .unwrap()
                .push(String::from_utf8_lossy(&request).into_owned());
            if !response.delay.is_zero() {
                thread::sleep(response.delay);
            }
            // The client may already have timed out; a failed write is fine.
            let _ = write!(
                socket,
                "HTTP/1.1 {} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                response.status,
                response.body.len(),
                response.body
            );
        }
    });
    (url, requests, handle)
}
fn write_config(dir: &std::path::Path, name: &str, kind: &str, url: &str) -> std::path::PathBuf {
    let config = dir.join("config.toml");
    std::fs::write(
        &config,
        format!("[[providers]]\nname='{name}'\nkind='{kind}'\nurl='{url}'"),
    )
    .unwrap();
    config
}
fn run(dir: &std::path::Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_magnet"))
        .arg("--cache")
        .arg(dir.join("cache.json"))
        .args(args)
        .output()
        .unwrap()
}
#[test]
fn aggregates_http_providers_and_gets_cached_id() {
    let hash = "a".repeat(40);
    let (nyaa, n) = server(
        format!(
            r#"<rss xmlns:nyaa="https://nyaa.si/xmlns/nyaa"><channel><item><title>Ubuntu Linux</title><nyaa:infoHash>{hash}</nyaa:infoHash><nyaa:seeders>4</nyaa:seeders><nyaa:size>1 GiB</nyaa:size><link>magnet:?xt=urn:btih:{hash}&amp;tr=udp%3A%2F%2Fa</link></item></channel></rss>"#
        ),
        "page=rss",
    );
    let (knaben,k) = server(serde_json::json!({"hits":[{"title":"Linux Ubuntu","hash":hash,"seeders":20,"bytes":1073741824,"magnetUrl":format!("magnet:?xt=urn:btih:{hash}&tr=udp%3A%2F%2Fb") }]}).to_string(),"POST /");
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config.toml");
    std::fs::write(&config,format!("[[providers]]\nname='nyaa'\nkind='nyaa'\nurl='{nyaa}'\n[[providers]]\nname='knaben'\nkind='knaben'\nurl='{knaben}'\n")).unwrap();
    let output = run(
        dir.path(),
        &[
            "--config",
            config.to_str().unwrap(),
            "search",
            "Ubuntu Linux",
            "--json",
            "--min-seeds",
            "10",
            "--max-size",
            "2G",
        ],
    );
    n.join().unwrap();
    k.join().unwrap();
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let rows: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(rows.as_array().unwrap().len(), 1);
    assert_eq!(rows[0]["seeders"], 20);
    assert_eq!(rows[0]["trackers"].as_array().unwrap().len(), 2);
    assert_eq!(rows[0]["sources"], serde_json::json!(["knaben", "nyaa"]));
    let get = run(dir.path(), &["get", "1"]);
    assert_eq!(get.status.code(), Some(0));
    assert_eq!(
        String::from_utf8(get.stdout).unwrap().trim(),
        rows[0]["magnet"].as_str().unwrap()
    );
}
#[test]
fn rss_filters_locally_and_empty_search_clears_snapshot() {
    let (url, handle) = server(
        "<rss><channel><item><title>Other title</title></item></channel></rss>".into(),
        "GET /",
    );
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config.toml");
    std::fs::write(
        &config,
        format!("[[providers]]\nname='feed'\nkind='rss'\nurl='{url}'"),
    )
    .unwrap();
    let output = run(
        dir.path(),
        &[
            "--config",
            config.to_str().unwrap(),
            "search",
            "Ubuntu",
            "--json",
        ],
    );
    handle.join().unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(output.stdout, b"[]\n");
    assert_eq!(run(dir.path(), &["get", "1"]).status.code(), Some(1));
}

#[test]
fn dmhy_search_sends_cjk_keyword_to_rss_endpoint() {
    let hash = "c".repeat(40);
    let (url, handle) = server(
        format!(
            r#"<rss><channel><item><title>[我推的孩子] OST</title><link>magnet:?xt=urn:btih:{hash}</link></item></channel></rss>"#
        ),
        "keyword=%E6%88%91%E6%8E%A8%E7%9A%84%E5%AD%A9%E5%AD%90",
    );
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config.toml");
    std::fs::write(
        &config,
        format!("[[providers]]\nname='dmhy'\nkind='dmhy'\nurl='{url}'"),
    )
    .unwrap();
    let output = run(
        dir.path(),
        &[
            "--config",
            config.to_str().unwrap(),
            "search",
            "我推的孩子",
            "--source",
            "dmhy",
            "--json",
        ],
    );
    handle.join().unwrap();
    assert_eq!(output.status.code(), Some(0));
    let rows: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(rows[0]["title"], "[我推的孩子] OST");
}

#[test]
fn mikan_search_sends_cjk_searchstr_to_rss_endpoint() {
    let hash = "d".repeat(40);
    let (url, handle) = server(
        format!(
            r#"<rss><channel><item><title>我推的孩子 第1集</title><link>magnet:?xt=urn:btih:{hash}</link></item></channel></rss>"#
        ),
        "searchstr=%E6%88%91%E6%8E%A8%E7%9A%84%E5%AD%A9%E5%AD%90",
    );
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config.toml");
    std::fs::write(
        &config,
        format!("[[providers]]\nname='mikan'\nkind='mikan'\nurl='{url}'"),
    )
    .unwrap();
    let output = run(
        dir.path(),
        &[
            "--config",
            config.to_str().unwrap(),
            "search",
            "我推的孩子",
            "--source",
            "mikan",
            "--json",
        ],
    );
    handle.join().unwrap();
    assert_eq!(output.status.code(), Some(0));
    let rows: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(rows[0]["title"], "我推的孩子 第1集");
}

#[test]
fn api_errors_are_not_empty_successes_and_secrets_are_redacted() {
    let (url, handle) = server(
        "<error code='100' description='secret-value'/>".into(),
        "t=search",
    );
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config.toml");
    std::fs::write(
        &config,
        format!(
            "[[providers]]\nname='private'\nkind='torznab'\nurl='{url}/api?apikey=secret-value'"
        ),
    )
    .unwrap();
    let output = run(
        dir.path(),
        &[
            "--config",
            config.to_str().unwrap(),
            "search",
            "Ubuntu",
            "--json",
        ],
    );
    handle.join().unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(output.stdout, b"[]\n");
    assert!(!String::from_utf8_lossy(&output.stderr).contains("secret-value"));
}
#[test]
fn btgoogle_keeps_valid_rows_when_one_magnet_is_malformed() {
    let good = "a".repeat(40);
    let body = format!(
        r#"<div class="row"><a class="rname" href="/good">Ubuntu Good Row</a><span class="size">1.5 MB</span><span class="seed">7</span><span class="src">Nyaa</span><span class="src">2026-09-13</span><button data-magnet="magnet:?xt=urn:btih:{good}&amp;tr=udp%3A%2F%2Ftracker.example%2Fannounce"></button></div><div class="row"><a class="rname" href="/bad">Ubuntu Bad Row</a><span class="src">Nyaa</span><button data-magnet="magnet:?xt=urn:btih:NOTAHASH"></button></div>"#
    );
    let (url, handle) = server(body, "q=Ubuntu");
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config.toml");
    std::fs::write(
        &config,
        format!("[[providers]]\nname='btgoogle'\nkind='btgoogle'\nurl='{url}'"),
    )
    .unwrap();
    let output = run(
        dir.path(),
        &[
            "--config",
            config.to_str().unwrap(),
            "search",
            "Ubuntu",
            "--json",
        ],
    );
    handle.join().unwrap();
    // One bad magnet must cost only its own row, not the whole provider.
    assert_eq!(output.status.code(), Some(0));
    let rows: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(rows.as_array().unwrap().len(), 1);
    assert_eq!(rows[0]["title"], "Ubuntu Good Row");
    assert_eq!(rows[0]["info_hash"], good);
    assert_eq!(rows[0]["published_at"], "2026-09-13T00:00:00Z");
    let warnings = String::from_utf8_lossy(&output.stderr);
    assert!(
        warnings.contains("btgoogle: skipped 1 invalid result(s)"),
        "{warnings}"
    );
}

#[test]
fn later_page_failures_keep_earlier_pages() {
    let hash = "a".repeat(40);
    let cases: Vec<(&str, &str, String, StubResponse, &str)> = vec![
        (
            "torznab",
            "torznab",
            format!(
                r#"<rss><channel><item><title>Ubuntu First</title><link>magnet:?xt=urn:btih:{hash}</link></item></channel></rss>"#
            ),
            stub_response(503, "oops"),
            "torznab: page 2: HTTP 503",
        ),
        (
            "knaben",
            "knaben",
            serde_json::json!({"hits":[{"title":"Ubuntu First","hash":hash}]}).to_string(),
            stub_response(200, "not json"),
            "knaben: page 2: invalid Knaben JSON response",
        ),
        (
            "bitsearch",
            "bitsearch",
            format!(
                r#"{{"success":true,"results":[{{"title":"Ubuntu First","infohash":"{hash}"}}],"pagination":{{"hasNext":true}}}}"#
            ),
            stub_response(200, r#"{"success":false,"results":[]}"#),
            "bitsearch: page 2: Bitsearch API returned an error",
        ),
        (
            "btgoogle",
            "btgoogle",
            format!(
                r#"<div class="row"><a class="rname" href="/good">Ubuntu First</a><button data-magnet="magnet:?xt=urn:btih:{hash}"></button></div>"#
            ),
            stub_response(200, "<html>maintenance</html>"),
            "btgoogle: page 2: unrecognized BtGoogle response page",
        ),
    ];
    for (name, kind, first_page, second_page, warning) in cases {
        let (url, _requests, handle) =
            paged_status_server(vec![stub_response(200, &first_page), second_page]);
        let dir = tempfile::tempdir().unwrap();
        let config = write_config(dir.path(), name, kind, &url);
        let output = run(
            dir.path(),
            &[
                "--config",
                config.to_str().unwrap(),
                "search",
                "Ubuntu",
                "--pages",
                "2",
                "--json",
            ],
        );
        handle.join().unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(0), "{name}: {stderr}");
        let rows: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(rows.as_array().unwrap().len(), 1, "{name}: {rows}");
        assert_eq!(rows[0]["title"], "Ubuntu First");
        assert!(stderr.contains(warning), "{name}: {stderr}");
    }
}

#[test]
fn torznab_page_timeouts_keep_earlier_pages_and_first_page_timeout_fails() {
    let hash = "a".repeat(40);
    let first = format!(
        r#"<rss><channel><item><title>Ubuntu First</title><link>magnet:?xt=urn:btih:{hash}</link></item></channel></rss>"#
    );
    // Second page stalls past the 1s provider timeout: first page survives.
    let (url, _requests, handle) = paged_status_server(vec![
        stub_response(200, &first),
        StubResponse {
            status: 200,
            body: first.clone(),
            delay: std::time::Duration::from_secs(3),
        },
    ]);
    let dir = tempfile::tempdir().unwrap();
    let config = write_config(dir.path(), "torznab", "torznab", &url);
    let output = run(
        dir.path(),
        &[
            "--config",
            config.to_str().unwrap(),
            "search",
            "Ubuntu",
            "--pages",
            "2",
            "--timeout",
            "1",
            "--json",
        ],
    );
    handle.join().unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(0), "{stderr}");
    let rows: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(rows.as_array().unwrap().len(), 1);
    assert!(
        stderr.contains("torznab: page 2: request timed out"),
        "{stderr}"
    );

    // First page stalls: nothing was ever fetched, so the provider fails.
    let (url, _requests, handle) = paged_status_server(vec![StubResponse {
        status: 200,
        body: first,
        delay: std::time::Duration::from_secs(3),
    }]);
    let dir = tempfile::tempdir().unwrap();
    let config = write_config(dir.path(), "torznab", "torznab", &url);
    let output = run(
        dir.path(),
        &[
            "--config",
            config.to_str().unwrap(),
            "search",
            "Ubuntu",
            "--timeout",
            "1",
            "--json",
        ],
    );
    handle.join().unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(4), "{stderr}");
    assert_eq!(output.stdout, b"[]\n");
    assert!(stderr.contains("torznab: request timed out"), "{stderr}");
}

#[test]
fn overall_deadline_keeps_pages_fetched_before_it() {
    let hash = "a".repeat(40);
    let first = format!(
        r#"<rss><channel><item><title>Ubuntu First</title><link>magnet:?xt=urn:btih:{hash}</link></item></channel></rss>"#
    );
    let (url, _requests, handle) = paged_status_server(vec![
        stub_response(200, &first),
        StubResponse {
            status: 200,
            body: first,
            delay: std::time::Duration::from_secs(3),
        },
    ]);
    let dir = tempfile::tempdir().unwrap();
    let config = write_config(dir.path(), "torznab", "torznab", &url);
    let output = run(
        dir.path(),
        &[
            "--config",
            config.to_str().unwrap(),
            "search",
            "Ubuntu",
            "--pages",
            "2",
            "--deadline",
            "1",
            "--json",
        ],
    );
    handle.join().unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(0), "{stderr}");
    let rows: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(rows.as_array().unwrap().len(), 1);
    assert!(stderr.contains("torznab: page 2:"), "{stderr}");
}

#[test]
fn btgoogle_empty_page_exits_one_and_maintenance_page_exits_two() {
    let empty = r#"<div class="bar"><h2 class="cnt">No results for "Ubuntu"</h2></div><div class="list" id="resultsList"><div class="empty"><h2>Crawling nine sources</h2></div></div>"#;
    let (url, handle) = server(empty.into(), "q=Ubuntu");
    let dir = tempfile::tempdir().unwrap();
    let config = write_config(dir.path(), "btgoogle", "btgoogle", &url);
    let output = run(
        dir.path(),
        &[
            "--config",
            config.to_str().unwrap(),
            "search",
            "Ubuntu",
            "--json",
        ],
    );
    handle.join().unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(output.stdout, b"[]\n");
    assert!(
        !String::from_utf8_lossy(&output.stderr).contains("unrecognized"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let (url, handle) = server("<html>maintenance</html>".into(), "q=Ubuntu");
    let dir = tempfile::tempdir().unwrap();
    let config = write_config(dir.path(), "btgoogle", "btgoogle", &url);
    let output = run(
        dir.path(),
        &[
            "--config",
            config.to_str().unwrap(),
            "search",
            "Ubuntu",
            "--json",
        ],
    );
    handle.join().unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(output.stdout, b"[]\n");
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("btgoogle: unrecognized BtGoogle response page"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn stats_report_raw_invalid_and_unmatched_kept() {
    let good = "a".repeat(40);
    let filler = "c".repeat(40);
    let body = format!(
        r#"<rss xmlns:nyaa="https://nyaa.si/xmlns/nyaa"><channel><item><title>Ubuntu Good</title><nyaa:infoHash>{good}</nyaa:infoHash></item><item><title>Ubuntu Bad</title><link>magnet:?xt=urn:btih:NOTAHASH</link></item><item><title>Completely Other</title><nyaa:infoHash>{filler}</nyaa:infoHash></item></channel></rss>"#
    );
    let (url, handle) = server(body, "GET /");
    let dir = tempfile::tempdir().unwrap();
    let config = write_config(dir.path(), "nyaa", "nyaa", &url);
    let output = run(
        dir.path(),
        &[
            "--config",
            config.to_str().unwrap(),
            "search",
            "Ubuntu",
            "--json",
            "--stats",
        ],
    );
    handle.join().unwrap();
    assert_eq!(output.status.code(), Some(0));
    // stdout JSON is unchanged by --stats; counters go to stderr.
    let rows: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(rows.as_array().unwrap().len(), 1);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("stats: nyaa:")
            && stderr.contains("raw=3")
            && stderr.contains("invalid=1")
            && stderr.contains("unmatched=1")
            && stderr.contains("kept=1"),
        "{stderr}"
    );
}

#[test]
fn doctor_classifies_providers_without_leaking_secrets() {
    let hash = "a".repeat(40);
    let (ok_url, ok_handle) = server(
        format!(
            r#"<rss><channel><item><title>Ubuntu Ok</title><link>magnet:?xt=urn:btih:{hash}</link></item></channel></rss>"#
        ),
        "GET /",
    );
    let (empty_url, empty_handle) = server("<rss><channel></channel></rss>".into(), "GET /");
    let (http_url, _http_requests, http_handle) =
        paged_status_server(vec![stub_response(503, "oops")]);
    let (broken_url, broken_handle) = server("<html>maintenance</html>".into(), "GET /");
    let (slow_url, _slow_requests, slow_handle) = paged_status_server(vec![StubResponse {
        status: 200,
        body: "<rss><channel></channel></rss>".into(),
        delay: std::time::Duration::from_secs(3),
    }]);
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config.toml");
    std::fs::write(
        &config,
        format!(
            "[[providers]]\nname='okfeed'\nkind='rss'\nurl='{ok_url}'\n[[providers]]\nname='emptyfeed'\nkind='rss'\nurl='{empty_url}'\n[[providers]]\nname='private'\nkind='torznab'\nurl='{http_url}/api?apikey=secret-value'\n[[providers]]\nname='broken'\nkind='rss'\nurl='{broken_url}'\n[[providers]]\nname='slow'\nkind='rss'\nurl='{slow_url}'"
        ),
    )
    .unwrap();
    let output = run(
        dir.path(),
        &[
            "--config",
            config.to_str().unwrap(),
            "doctor",
            "--timeout",
            "1",
            "--json",
        ],
    );
    for handle in [
        ok_handle,
        empty_handle,
        http_handle,
        broken_handle,
        slow_handle,
    ] {
        handle.join().unwrap();
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    // Some providers responded and some did not.
    assert_eq!(output.status.code(), Some(1), "{stdout} {stderr}");
    assert!(!stdout.contains("secret-value") && !stderr.contains("secret-value"));
    let rows: Value = serde_json::from_slice(&output.stdout).unwrap();
    let by_name = |name: &str| {
        rows.as_array()
            .unwrap()
            .iter()
            .find(|row| row["name"] == name)
            .unwrap()
            .clone()
    };
    assert_eq!(by_name("okfeed")["status"], "ok");
    assert_eq!(by_name("okfeed")["results"], 1);
    assert!(by_name("okfeed")["elapsed_ms"].is_number());
    assert_eq!(by_name("emptyfeed")["status"], "empty");
    assert_eq!(by_name("emptyfeed")["results"], 0);
    assert_eq!(by_name("private")["status"], "http_error");
    assert!(
        by_name("private")["message"]
            .as_str()
            .unwrap()
            .starts_with("HTTP 503"),
        "{}",
        by_name("private")["message"]
    );
    assert_eq!(by_name("broken")["status"], "parse_error");
    assert_eq!(by_name("slow")["status"], "timeout");

    // Argument errors mirror search: unknown source and empty query exit 3.
    let output = run(
        dir.path(),
        &[
            "--config",
            config.to_str().unwrap(),
            "doctor",
            "--source",
            "nope",
        ],
    );
    assert_eq!(output.status.code(), Some(3));
    let output = run(
        dir.path(),
        &[
            "--config",
            config.to_str().unwrap(),
            "doctor",
            "--query",
            " ",
        ],
    );
    assert_eq!(output.status.code(), Some(3));
}

#[test]
fn doctor_all_network_failures_exit_four() {
    let (url, _requests, handle) = paged_status_server(vec![stub_response(503, "oops")]);
    let dir = tempfile::tempdir().unwrap();
    let config = write_config(dir.path(), "private", "torznab", &url);
    let output = run(
        dir.path(),
        &[
            "--config",
            config.to_str().unwrap(),
            "doctor",
            "--source",
            "private",
        ],
    );
    handle.join().unwrap();
    assert_eq!(output.status.code(), Some(4));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("private\thttp_error"), "{stdout}");
}

#[test]
fn argument_errors_and_offline_resolver() {
    let dir = tempfile::tempdir().unwrap();
    for args in [
        vec!["search", "x", "--json", "--magnet"],
        vec!["search", "x", "--limit", "0"],
        vec!["search", "x", "--concurrency", "0"],
        vec!["search", "x", "--deadline", "0"],
        vec!["search", "x", "--pages", "0"],
        vec!["get", "0"],
        vec!["resolve", "bad"],
    ] {
        assert_eq!(run(dir.path(), &args).status.code(), Some(3));
    }
    let output = run(
        dir.path(),
        &[
            "resolve",
            "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
            "--name",
            "Ubuntu & Linux",
            "--json",
        ],
    );
    assert_eq!(output.status.code(), Some(0));
    let row: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(row["info_hash"], "0".repeat(40));
}

#[test]
fn transport_failure_uses_exit_four_and_jsonl_stays_empty() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config.toml");
    std::fs::write(
        &config,
        format!("[[providers]]\nname='offline'\nkind='rss'\nurl='{url}'"),
    )
    .unwrap();
    let output = run(
        dir.path(),
        &[
            "--config",
            config.to_str().unwrap(),
            "search",
            "Ubuntu",
            "--jsonl",
            "--timeout",
            "1",
        ],
    );
    assert_eq!(output.status.code(), Some(4));
    assert!(output.stdout.is_empty());
}

#[test]
fn sukebei_is_selectable_and_uses_nyaa_rss_protocol() {
    let hash = "b".repeat(40);
    let (url, handle) = server(
        format!(
            r#"<rss xmlns:nyaa="https://sukebei.nyaa.si/xmlns/nyaa"><channel><item><title>Fixture</title><nyaa:infoHash>{hash}</nyaa:infoHash><nyaa:seeders>3</nyaa:seeders></item></channel></rss>"#
        ),
        "q=fixture&page=rss",
    );
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config.toml");
    std::fs::write(
        &config,
        format!(
            "[[providers]]\nname='sukebei'\nkind='sukebei'\nurl='{url}'\ndefault_search=false\n"
        ),
    )
    .unwrap();
    let default = run(
        dir.path(),
        &[
            "--config",
            config.to_str().unwrap(),
            "search",
            "fixture",
            "--json",
        ],
    );
    assert_eq!(default.status.code(), Some(3));
    let output = run(
        dir.path(),
        &[
            "--config",
            config.to_str().unwrap(),
            "search",
            "fixture",
            "--source",
            "sukebei",
            "--json",
        ],
    );
    handle.join().unwrap();
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let rows: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(rows[0]["sources"], serde_json::json!(["sukebei"]));
    assert_eq!(rows[0]["info_hash"], hash);
    assert!(rows[0]["magnet"].as_str().unwrap().starts_with("magnet:?"));
}

#[test]
fn builtin_sukebei_participates_in_default_search() {
    let dir = tempfile::tempdir().unwrap();
    let output = run(dir.path(), &["providers", "--json"]);
    assert_eq!(output.status.code(), Some(0));
    let rows: Value = serde_json::from_slice(&output.stdout).unwrap();
    let rows = rows.as_array().unwrap();
    let sukebei = rows.iter().find(|row| row["name"] == "sukebei").unwrap();
    assert_eq!(sukebei["kind"], "sukebei");
    assert_eq!(sukebei["default_search"], true);
    assert_eq!(
        rows.iter()
            .filter(|row| row["default_search"] == true)
            .count(),
        5
    );
    for name in ["nyaa", "knaben", "sukebei", "apibay", "bitsearch"] {
        assert!(rows.iter().any(|row| row["name"] == name));
    }
    assert_eq!(
        rows.iter().find(|row| row["name"] == "apibay").unwrap()["default_search"],
        false
    );
    assert_eq!(
        rows.iter().find(|row| row["name"] == "btgoogle").unwrap()["default_search"],
        true
    );
}

#[test]
fn torznab_paginates_with_offsets() {
    let item =
        |title: &str| format!("<rss><channel><item><title>{title}</title></item></channel></rss>");
    let (url, requests, handle) = paged_server(vec![
        item("First Linux Release"),
        item("Second Linux Release"),
    ]);
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config.toml");
    std::fs::write(
        &config,
        format!("[[providers]]\nname='local'\nkind='torznab'\nurl='{url}'"),
    )
    .unwrap();
    let output = run(
        dir.path(),
        &[
            "--config",
            config.to_str().unwrap(),
            "search",
            "linux",
            "--pages",
            "2",
            "--json",
        ],
    );
    handle.join().unwrap();
    assert_eq!(output.status.code(), Some(0));
    let rows: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(rows.as_array().unwrap().len(), 2);
    let requests = requests.lock().unwrap();
    assert!(
        requests[0].contains("offset=0&limit=100") || requests[0].contains("limit=100&offset=0")
    );
    assert!(requests[1].contains("offset=100"));
}

#[test]
fn jsonl_sort_limit_and_snapshot_are_consistent() {
    let (url, handle) = server(
        "<rss><channel><item><title>Zulu Linux</title></item><item><title>Alpha Linux</title></item></channel></rss>".into(),
        "GET /",
    );
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config.toml");
    std::fs::write(
        &config,
        format!("[[providers]]\nname='feed'\nkind='rss'\nurl='{url}'"),
    )
    .unwrap();
    let output = run(
        dir.path(),
        &[
            "--config",
            config.to_str().unwrap(),
            "search",
            "linux",
            "--sort",
            "title",
            "--limit",
            "1",
            "--jsonl",
        ],
    );
    handle.join().unwrap();
    assert_eq!(output.status.code(), Some(0));
    let row: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(row["title"], "Alpha Linux");
    let cached = run(dir.path(), &["get", "1", "--json"]);
    assert_eq!(cached.status.code(), Some(0));
    let cached_row: Value = serde_json::from_slice(&cached.stdout).unwrap();
    assert_eq!(cached_row["title"], "Alpha Linux");
}

#[test]
fn apibay_and_authenticated_bitsearch_are_searchable() {
    let (apibay_url, apibay_handle) = server(
        r#"[{"id":"1","name":"Ubuntu APIBay","info_hash":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","size":"42","seeders":"12","leechers":"3","added":"1700000000"}]"#.into(),
        "q=ubuntu&cat=0",
    );
    let bitsearch_body = r#"{"success":true,"results":[{"title":"Ubuntu Bitsearch","infohash":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","size":84,"seeders":24,"leechers":6,"updatedAt":"2026-09-12T04:31:03Z"}],"pagination":{"hasNext":false}}"#;
    let (bitsearch_url, requests, bitsearch_handle) = paged_server(vec![bitsearch_body.into()]);
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config.toml");
    std::fs::write(
        &config,
        format!(
            "[[providers]]\nname='apibay'\nkind='apibay'\nurl='{apibay_url}'\n[[providers]]\nname='bitsearch'\nkind='bitsearch'\nurl='{bitsearch_url}'\napi_key_env='BITSEARCH_TEST_KEY'"
        ),
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_magnet"))
        .arg("--cache")
        .arg(dir.path().join("cache.json"))
        .args([
            "--config",
            config.to_str().unwrap(),
            "search",
            "ubuntu",
            "--json",
        ])
        .env("BITSEARCH_TEST_KEY", "secret-value")
        .output()
        .unwrap();
    apibay_handle.join().unwrap();
    bitsearch_handle.join().unwrap();
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let rows: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(rows.as_array().unwrap().len(), 2);
    assert!(
        rows.as_array()
            .unwrap()
            .iter()
            .all(|row| row["magnet"].is_string())
    );
    let requests = requests.lock().unwrap();
    let request = &requests[0];
    assert!(request.contains("q=ubuntu&page=1&limit=100&sort=seeders&order=desc"));
    assert!(
        request
            .to_ascii_lowercase()
            .contains("x-api-key: secret-value")
    );
}
