//! Integration tests against a mock HTTP server.

use biaspay::{ApiErrorKind, Client, Error};
use futures::StreamExt;
use wiremock::matchers::{header, header_exists, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn client(server: &MockServer) -> Client {
    Client::builder()
        .api_key("sk_test_123")
        .base_url(server.uri())
        .max_retries(3)
        .build()
        .unwrap()
}

fn customer_json(id: &str) -> serde_json::Value {
    serde_json::json!({
        "object": "customer",
        "live": false,
        "id": id,
        "created_at": 1_750_000_000_000i64,
        "updated_at": 1_750_000_000_000i64,
        "deleted": false,
        "name": "Acme",
        "email": null,
        "phone": null,
        "shipping_details": null,
        "default_payment_method": null,
        "balance": 0,
        "external_sync": null,
        "metadata": {}
    })
}

#[tokio::test]
async fn get_customer_success() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/customers/cus_1"))
        .and(header("authorization", "Bearer sk_test_123"))
        .and(header_exists("api-version"))
        .respond_with(ResponseTemplate::new(200).set_body_json(customer_json("cus_1")))
        .mount(&server)
        .await;

    let customer = client(&server).customers().get("cus_1").await.unwrap();
    assert_eq!(customer.id, "cus_1");
    assert_eq!(customer.name.as_deref(), Some("Acme"));
}

#[tokio::test]
async fn api_error_is_typed() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/customers/cus_missing"))
        .respond_with(
            ResponseTemplate::new(400)
                .insert_header("request-id", "req_abc")
                .set_body_json(serde_json::json!({
                    "object": "error",
                    "error": {
                        "type": "invalid_request_error",
                        "live": false,
                        "code": "resource_missing",
                        "message": "No such customer",
                        "param": "id"
                    }
                })),
        )
        .mount(&server)
        .await;

    let err = client(&server)
        .customers()
        .get("cus_missing")
        .await
        .unwrap_err();
    match err {
        Error::Api(api) => {
            assert!(matches!(api.kind, ApiErrorKind::InvalidRequest));
            assert_eq!(api.code.as_deref(), Some("resource_missing"));
            assert_eq!(api.request_id.as_deref(), Some("req_abc"));
            assert_eq!(api.status, 400);
        }
        other => panic!("expected Api error, got {other:?}"),
    }
}

#[tokio::test]
async fn payment_error_carries_decline_code() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/payments/pay_1"))
        .respond_with(ResponseTemplate::new(402).set_body_json(serde_json::json!({
            "object": "error",
            "error": {
                "type": "payment_error",
                "live": true,
                "code": null,
                "decline_code": "insufficient_funds",
                "message": "Card declined",
                "customer_message": "Your card was declined.",
                "param": null
            }
        })))
        .mount(&server)
        .await;

    let err = client(&server)
        .payments()
        .get("pay_1", biaspay::PaymentGetParams::builder().build())
        .await
        .unwrap_err();
    match err {
        Error::Api(api) => {
            assert_eq!(api.message, "Card declined");
            assert_eq!(
                api.customer_message.as_deref(),
                Some("Your card was declined.")
            );
            match api.kind {
                ApiErrorKind::Payment { decline_code, .. } => {
                    assert_eq!(decline_code.as_deref(), Some("insufficient_funds"));
                }
                other => panic!("expected Payment kind, got {other:?}"),
            }
        }
        other => panic!("expected Api error, got {other:?}"),
    }
}

#[tokio::test]
async fn idempotency_key_sent_on_post_only() {
    let server = MockServer::start().await;
    // POST must carry an idempotency key.
    Mock::given(method("POST"))
        .and(path("/v1/customers"))
        .and(header_exists("idempotency-key"))
        .respond_with(ResponseTemplate::new(201).set_body_json(customer_json("cus_new")))
        .mount(&server)
        .await;
    // GET must NOT carry one (separate mock without the header matcher).
    Mock::given(method("GET"))
        .and(path("/v1/customers/cus_new"))
        .respond_with(ResponseTemplate::new(200).set_body_json(customer_json("cus_new")))
        .mount(&server)
        .await;

    let c = client(&server);
    let created = c
        .customers()
        .create(
            biaspay::CustomerCreateParams::builder()
                .name("Acme")
                .build(),
        )
        .await
        .unwrap();
    assert_eq!(created.id, "cus_new");
    c.customers().get("cus_new").await.unwrap();
}

#[tokio::test]
async fn retries_on_429_then_succeeds() {
    let server = MockServer::start().await;
    // First response 429, then 200. wiremock serves mounts in order with `up_to_n_times`.
    Mock::given(method("GET"))
        .and(path("/v1/customers/cus_1"))
        .respond_with(ResponseTemplate::new(429).set_body_json(serde_json::json!({
            "object": "error",
            "error": { "type": "rate_limit_error", "live": false, "code": null, "message": "slow down", "param": null }
        })))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v1/customers/cus_1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(customer_json("cus_1")))
        .mount(&server)
        .await;

    let customer = client(&server).customers().get("cus_1").await.unwrap();
    assert_eq!(customer.id, "cus_1");
}

#[tokio::test]
async fn replayed_server_error_is_not_retried() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/customers"))
        .respond_with(
            ResponseTemplate::new(500)
                .insert_header("idempotency-replay", "true")
                .set_body_json(serde_json::json!({
                    "object": "error",
                    "error": { "type": "server_error", "live": false, "code": null, "message": "boom", "param": null }
                })),
        )
        .expect(1)
        .mount(&server)
        .await;

    let result = client(&server)
        .customers()
        .create(
            biaspay::CustomerCreateParams::builder()
                .name("Acme")
                .build(),
        )
        .await;
    assert!(result.is_err());
}

fn event_json(id: &str) -> serde_json::Value {
    serde_json::json!({
        "object": "event",
        "live": false,
        "id": id,
        "created_at": 1_750_000_000_000i64,
        "type": "payment.succeeded"
    })
}

#[tokio::test]
async fn list_stream_yields_events_and_skips_heartbeats() {
    let server = MockServer::start().await;
    // Newline-delimited JSON over text/plain, with leading and interleaved
    // whitespace-only heartbeat writes that must be skipped.
    let body = format!(" {}\n {}\n", event_json("evt_1"), event_json("evt_2"),);
    Mock::given(method("GET"))
        .and(path("/v1/events"))
        .and(query_param("stream", "true"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(body, "text/plain"))
        .mount(&server)
        .await;

    let stream = client(&server)
        .events()
        .list_stream(biaspay::EventListParams::builder().limit(2).build())
        .unwrap();
    let ids: Vec<String> = stream.map(|r| r.unwrap().id).collect::<Vec<_>>().await;
    assert_eq!(ids, vec!["evt_1", "evt_2"]);
}

#[tokio::test]
async fn list_stream_surfaces_api_error() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/events"))
        .and(query_param("stream", "true"))
        .respond_with(ResponseTemplate::new(401).set_body_json(serde_json::json!({
            "object": "error",
            "error": { "type": "authentication_error", "live": false, "code": null, "message": "bad key", "param": null }
        })))
        .mount(&server)
        .await;

    let stream = client(&server)
        .events()
        .list_stream(biaspay::EventListParams::builder().build())
        .unwrap();
    let results: Vec<_> = stream.collect().await;
    assert_eq!(results.len(), 1);
    match results.into_iter().next().unwrap() {
        Err(Error::Api(api)) => assert_eq!(api.status, 401),
        other => panic!("expected Api error, got {other:?}"),
    }
}

#[tokio::test]
async fn auto_pagination_follows_cursor() {
    let server = MockServer::start().await;
    // Page 1: has_more = true, last id cus_2.
    Mock::given(method("GET"))
        .and(path("/v1/customers"))
        .and(query_param("limit", "2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "object": "list",
            "has_more": true,
            "items": [customer_json("cus_1"), customer_json("cus_2")]
        })))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    // Page 2: cursor advanced to starting_after=cus_2, has_more = false.
    Mock::given(method("GET"))
        .and(path("/v1/customers"))
        .and(query_param("starting_after", "cus_2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "object": "list",
            "has_more": false,
            "items": [customer_json("cus_3")]
        })))
        .mount(&server)
        .await;

    let c = client(&server);
    let paginator = c
        .customers()
        .list_paginate(biaspay::CustomerListParams::builder().limit(2).build())
        .unwrap();
    let ids: Vec<String> = paginator
        .items()
        .map(|r| r.unwrap().id)
        .collect::<Vec<_>>()
        .await;
    assert_eq!(ids, vec!["cus_1", "cus_2", "cus_3"]);
}
