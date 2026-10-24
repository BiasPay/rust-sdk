//! Serialization round-trips over generated models. These catch field-rename,
//! optional/nullable, and enum codegen regressions without any network access.

use biaspay::{Customer, OptionalNullable};
use serde::{Deserialize, Serialize};

#[test]
fn customer_deserializes_and_reserializes() {
    let json = serde_json::json!({
        "object": "customer",
        "live": false,
        "id": "cus_1",
        "created_at": 1_750_000_000_000i64,
        "updated_at": 1_750_000_000_000i64,
        "deleted": false,
        "name": "Acme",
        "email": "ops@acme.example",
        "phone": null,
        "balance": 0,
        "external_sync": null,
        "metadata": { "plan": "pro", "seats": 5, "trial": true, "note": null }
    });

    let customer: Customer = serde_json::from_value(json.clone()).unwrap();
    assert_eq!(customer.id, "cus_1");
    assert_eq!(customer.email.as_deref(), Some("ops@acme.example"));
    assert!(customer.phone.is_none());

    // Re-serialize and confirm the key fields survive the round-trip.
    // (Metadata numbers are carried as f64, so 5 round-trips as 5.0.)
    let back = serde_json::to_value(&customer).unwrap();
    assert_eq!(back["id"], "cus_1");
    assert_eq!(back["metadata"]["seats"].as_f64(), Some(5.0));
    assert_eq!(back["metadata"]["plan"], "pro");
}

#[test]
fn unknown_metadata_and_extra_fields_are_tolerated() {
    // Forward-compat: an unexpected top-level field must not break deserialization.
    let json = serde_json::json!({
        "object": "customer",
        "live": false,
        "id": "cus_2",
        "created_at": 1i64,
        "updated_at": 1i64,
        "deleted": false,
        "name": null,
        "email": null,
        "phone": null,
        "balance": 0,
        "external_sync": null,
        "metadata": {},
        "some_future_field": "ignored"
    });
    let customer: Customer = serde_json::from_value(json).unwrap();
    assert_eq!(customer.id, "cus_2");
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct DateRange {
    from: String,
    to: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, bon::Builder)]
struct ReportUpdateRequest {
    #[builder(default, into)]
    #[serde(default, skip_serializing_if = "OptionalNullable::is_omitted")]
    date_range: OptionalNullable<DateRange>,
}

#[test]
fn optional_nullable_request_field_serializes_all_three_states() {
    let omitted = ReportUpdateRequest::builder().build();
    assert_eq!(
        serde_json::to_value(&omitted).unwrap(),
        serde_json::json!({})
    );

    let explicit_null = ReportUpdateRequest::builder()
        .date_range(OptionalNullable::Null)
        .build();
    assert_eq!(
        serde_json::to_value(&explicit_null).unwrap(),
        serde_json::json!({ "date_range": null })
    );

    let value = ReportUpdateRequest::builder()
        .date_range(DateRange {
            from: "2026-01-01".to_owned(),
            to: "2026-01-31".to_owned(),
        })
        .build();
    assert_eq!(
        serde_json::to_value(&value).unwrap(),
        serde_json::json!({
            "date_range": { "from": "2026-01-01", "to": "2026-01-31" }
        })
    );
}

#[test]
fn optional_nullable_request_field_deserializes_missing_null_and_value() {
    let omitted: ReportUpdateRequest = serde_json::from_value(serde_json::json!({})).unwrap();
    assert_eq!(omitted.date_range, OptionalNullable::Omitted);

    let explicit_null: ReportUpdateRequest =
        serde_json::from_value(serde_json::json!({ "date_range": null })).unwrap();
    assert_eq!(explicit_null.date_range, OptionalNullable::Null);

    let value: ReportUpdateRequest = serde_json::from_value(serde_json::json!({
        "date_range": { "from": "2026-01-01", "to": "2026-01-31" }
    }))
    .unwrap();
    assert_eq!(
        value.date_range,
        OptionalNullable::Value(DateRange {
            from: "2026-01-01".to_owned(),
            to: "2026-01-31".to_owned(),
        })
    );
}

#[cfg(feature = "time")]
#[test]
fn millis_roundtrip_through_time() {
    let millis = 1_750_000_000_123i64;
    let dt = biaspay::datetime_from_millis(millis).unwrap();
    assert_eq!(biaspay::millis_from_datetime(dt), millis);
}
