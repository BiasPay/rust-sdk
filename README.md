# Bias Rust SDK

The official Rust server SDK for the [Bias API](https://biaspay.com/docs/api-reference).

## Installation

```toml
[dependencies]
biaspay = "0.0.2"
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
```

## Usage

```rust,no_run
#[tokio::main]
async fn main() -> biaspay::Result<()> {
    let client = biaspay::Client::new(std::env::var("BIAS_API_KEY").unwrap());

    let customer = client
        .customers()
        .create(
            biaspay::CustomerCreateParams::builder()
                .name("Acme, Inc.")
                .email("billing@acme.example")
                .build(),
        )
        .await?;
    println!("created {customer:?}");

    Ok(())
}
```

API errors surface as `Err(biaspay::Error::Api(_))`.

## Documentation

Full reference at [biaspay.com/docs/sdks/rust](https://biaspay.com/docs/sdks/rust).
