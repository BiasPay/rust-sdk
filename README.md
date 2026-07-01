# Bias Rust SDK

The official Rust server SDK for the [Bias API](https://biaspay.com/docs/api-reference).

## Installation

```toml
[dependencies]
bias = "1"
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
```

## Usage

```rust,no_run
#[tokio::main]
async fn main() -> bias::Result<()> {
    let client = bias::Client::new(std::env::var("BIAS_API_KEY").unwrap());

    let customer = client
        .customers()
        .create(
            bias::CustomerCreateParams::builder()
                .name("Acme, Inc.")
                .email("billing@acme.example")
                .build(),
        )
        .await?;
    println!("created {customer:?}");

    Ok(())
}
```

API errors surface as `Err(bias::Error::Api(_))`.

## Documentation

Full reference at [biaspay.com/docs/sdks/rust](https://biaspay.com/docs/sdks/rust).

## License

MIT OR Apache-2.0
