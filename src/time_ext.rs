//! Optional `time`-crate helpers for the millisecond timestamps used across the
//! API (`created_at`, `updated_at`, etc., are `i64` milliseconds since the Unix
//! epoch). Enabled by the `time` feature.

use time::OffsetDateTime;

/// Convert a millisecond Unix timestamp (as returned in `created_at` etc.) into
/// an [`OffsetDateTime`].
///
/// ```
/// # #[cfg(feature = "time")] {
/// let dt = biaspay::datetime_from_millis(1_750_000_000_000).unwrap();
/// assert_eq!(dt.year(), 2025);
/// # }
/// ```
pub fn datetime_from_millis(millis: i64) -> Result<OffsetDateTime, time::error::ComponentRange> {
    OffsetDateTime::from_unix_timestamp_nanos((millis as i128) * 1_000_000)
}

/// Convert an [`OffsetDateTime`] back into a millisecond Unix timestamp.
pub fn millis_from_datetime(dt: OffsetDateTime) -> i64 {
    (dt.unix_timestamp_nanos() / 1_000_000) as i64
}
