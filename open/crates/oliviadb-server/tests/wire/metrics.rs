// SPDX-License-Identifier: Apache-2.0

use super::*;

/// Requests and refusal counters are visible over HTTP even while native and HTTP
/// change streams stay open. Labels describe operations, not paths or callers.
#[tokio::test]
async fn issue_177_native_metrics_cover_requests_open_streams_and_refusals() {
    async fn scrape(addr: std::net::SocketAddr) -> String {
        let mut s = TcpStream::connect(addr).await.unwrap();
        s.write_all(b"GET /metrics HTTP/1.1\r\nhost: t\r\nauthorization: Token k-admin\r\nconnection: close\r\n\r\n").await.unwrap();
        let mut text = String::new();
        s.read_to_string(&mut text).await.unwrap();
        assert!(text.starts_with("HTTP/1.1 200"), "{text}");
        text
    }

    let app = app("native-metrics");
    let h = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let http = h.local_addr().unwrap();
    tokio::spawn(oliviadb_server::serve(app.clone(), h, None));
    let addr = start(app, Limits { max_streams: 1, max_connections: 1, ..Limits::default() }).await;
    let mut c = Client::ready(addr).await;
    c.request(2, route::WRITE, "Doc/D1", &[("method", "POST")], br#"{"fields":{"title":"doc"}}"#).await;
    assert_eq!(answer(&c.recv().await.unwrap()).0, 201);
    c.request(3, route::GET, "Doc/D1", &[], b"").await;
    let _ = c.result(3).await;
    c.request(4, route::CHANGES, "", &[("path", "Doc/*"), ("from", "start")], b"").await;
    loop {
        let f = c.recv().await.unwrap();
        if f.op == op::CHANGE {
            break;
        }
        assert_eq!(f.op, op::DESCRIBE, "{f:?}");
    }
    c.request(5, route::GET, "Doc/D1", &[], b"").await;
    assert_eq!(answer(&c.recv().await.unwrap()).0, 429);
    let mut refused = Client::connect(addr).await;
    assert_eq!(refused.hello().await.op, op::READY);
    assert_eq!(answer(&refused.recv().await.unwrap()).0, 503);

    let mut sse = TcpStream::connect(http).await.unwrap();
    sse.write_all(b"GET /v1/changes?path=Doc/*&from=start HTTP/1.1\r\nhost: t\r\naccept: text/event-stream\r\nauthorization: Token k-good\r\n\r\n")
        .await
        .unwrap();
    let mut seen = Vec::new();
    while !seen.windows(6).any(|s| s == b"data: ") {
        let mut buf = [0; 4096];
        let n = tokio::time::timeout(Duration::from_secs(3), sse.read(&mut buf)).await.unwrap().unwrap();
        assert_ne!(n, 0, "SSE ended: {}", String::from_utf8_lossy(&seen));
        seen.extend_from_slice(&buf[..n]);
    }

    let text = scrape(http).await;
    for expected in [
        "oliviadb_native_requests_total{op=\"POST\",status=\"201\"} 1",
        "oliviadb_native_requests_total{op=\"GET\",status=\"200\"} 1",
        "oliviadb_native_request_duration_seconds_bucket{op=\"GET\",le=\"+Inf\"} 1",
        "oliviadb_native_request_duration_seconds_count{op=\"GET\"} 1",
        "oliviadb_native_refusals_total{reason=\"streams\"} 1",
        "oliviadb_native_refusals_total{reason=\"connections\"} 1",
        "oliviadb_native_connections 1",
        "oliviadb_native_streams 1",
        "oliviadb_native_change_streams 1",
        "oliviadb_http_change_streams 1",
    ] {
        assert!(text.lines().any(|line| line == expected), "missing {expected}: {text}");
    }
    c.send(op::CANCEL, 6, &4u32.to_be_bytes()).await;
    assert_eq!(c.recv().await.unwrap().op, op::END);
    let text = scrape(http).await;
    assert!(text.lines().any(|line| line == "oliviadb_native_streams 0"), "{text}");
    assert!(text.lines().any(|line| line == "oliviadb_native_change_streams 0"), "{text}");
}
