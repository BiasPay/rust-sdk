#![cfg_attr(docsrs, feature(doc_cfg))]
#![doc = include_str!("../README.md")]

mod client;
mod error;
mod expandable;
mod generated;
mod optional_nullable;
mod pagination;
mod stream;
#[cfg(feature = "time")]
mod time_ext;
// Referenced by generated resource methods via `crate::transport`.
pub(crate) mod transport;

pub use client::{Client, ClientBuilder};
pub use error::{ApiError, ApiErrorKind, Error, Metadata, MetadataValue, Result};
pub use expandable::Expandable;
pub use optional_nullable::OptionalNullable;
pub use pagination::{Page, Paginator};
#[cfg(feature = "time")]
#[cfg_attr(docsrs, doc(cfg(feature = "time")))]
pub use time_ext::{datetime_from_millis, millis_from_datetime};

// All generated models, enums, params structs, and resource types.
pub use generated::*;
