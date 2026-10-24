//! Event streams across dropped connections.

use std::time::Duration;

use biaspay::{Client, Error, EventListParams};
use futures::StreamExt;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use wiremock::matchers::{method, path, query_param, query_param_is_missing};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn client(base_url: String) -> Client {
    Client::builder()
        .api_key("sk_test_123")
        .base_url(base_url)
        .build()
        .unwrap()
}

fn event_json(id: &str, created_at: i64) -> serde_json::Value {
    serde_json::json!({
        "object": "event",
        "live": false,
        "id": id,
        "created_at": created_at,
        "type": "customer.created"
    })
}

fn ndjson(events: &[serde_json::Value]) -> String {
    events.iter().map(|e| format!("{e}\n")).collect()
}

async fn mount_stream(server: &MockServer, response: ResponseTemplate) {
    Mock::given(method("GET"))
        .and(path("/v1/events"))
        .and(query_param("stream", "true"))
        .respond_with(response)
        .up_to_n_times(1)
        .mount(server)
        .await;
}

#[tokio::test]
async fn reconnects_and_lists_what_it_missed() {
    let server = MockServer::start().await;
    mount_stream(
        &server,
        ResponseTemplate::new(200)
            .set_body_raw(ndjson(&[event_json("evt_1", 10_000)]), "text/plain"),
    )
    .await;
    mount_stream(
        &server,
        ResponseTemplate::new(200).set_body_raw(
            ndjson(&[event_json("evt_3", 30_000), event_json("evt_4", 40_000)]),
            "text/plain",
        ),
    )
    .await;
    Mock::given(method("GET"))
        .and(path("/v1/events"))
        .and(query_param_is_missing("stream"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "object": "list",
            "has_more": false,
            "items": [
                event_json("evt_3", 30_000),
                event_json("evt_2", 20_000),
                event_json("evt_1", 10_000),
            ]
        })))
        .mount(&server)
        .await;

    let params = EventListParams::builder()
        .limit(4)
        .filters(serde_json::from_value(serde_json::json!({ "type": "customer.created" })).unwrap())
        .build();
    let stream = client(server.uri()).events().list_stream(params).unwrap();
    let ids: Vec<String> = stream.map(|r| r.unwrap().id).collect().await;

    assert_eq!(ids, ["evt_1", "evt_2", "evt_3", "evt_4"]);
    let requests = server.received_requests().await.unwrap();
    let list = requests
        .iter()
        .find(|r| !r.url.query_pairs().any(|(k, _)| k == "stream"))
        .unwrap();
    let query: Vec<(String, String)> = list.url.query_pairs().into_owned().collect();
    assert!(query.contains(&("limit".into(), "100".into())));
    assert!(query.contains(&("filters".into(), r#"{"type":"customer.created"}"#.into())));
}

#[tokio::test]
async fn retries_transient_failures_and_surfaces_the_rest() {
    let server = MockServer::start().await;
    mount_stream(
        &server,
        ResponseTemplate::new(200)
            .set_body_raw(ndjson(&[event_json("evt_1", 10_000)]), "text/plain"),
    )
    .await;
    mount_stream(&server, ResponseTemplate::new(503)).await;
    mount_stream(
        &server,
        ResponseTemplate::new(401).set_body_json(serde_json::json!({
            "object": "error",
            "error": { "type": "authentication_error", "live": false, "message": "bad key" }
        })),
    )
    .await;

    let stream = client(server.uri())
        .events()
        .list_stream(EventListParams::builder().build())
        .unwrap();
    let results: Vec<_> = stream.collect().await;

    assert_eq!(results.len(), 2);
    assert_eq!(results[0].as_ref().unwrap().id, "evt_1");
    match &results[1] {
        Err(Error::Api(api)) => assert_eq!(api.status, 401),
        other => panic!("expected Api error, got {other:?}"),
    }
}

/// A stream outlives the client's request timeout.
#[tokio::test]
async fn outlives_the_request_timeout() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = [0u8; 4096];
        let _ = socket.read(&mut request).await.unwrap();
        socket
            .write_all(b"HTTP/1.1 200 OK\r\ncontent-type: text/plain\r\nconnection: close\r\n\r\n")
            .await
            .unwrap();
        for id in ["evt_1", "evt_2"] {
            socket
                .write_all(ndjson(&[event_json(id, 10_000)]).as_bytes())
                .await
                .unwrap();
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
    });

    let client = Client::builder()
        .api_key("sk_test_123")
        .base_url(base_url)
        .timeout(Duration::from_millis(100))
        .build()
        .unwrap();
    let stream = client
        .events()
        .list_stream(EventListParams::builder().limit(2).build())
        .unwrap();
    // The server accepts once, so a reconnect would hang rather than deliver evt_2.
    let ids: Vec<String> = tokio::time::timeout(
        Duration::from_secs(3),
        stream.map(|r| r.unwrap().id).collect(),
    )
    .await
    .expect("the stream reconnected instead of reading on");

    assert_eq!(ids, ["evt_1", "evt_2"]);
}
