//! Tri-state values for optional, nullable request fields.

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// An optional, nullable JSON property in a request.
///
/// Unlike `Option<T>`, this distinguishes a property omitted from the request from one
/// explicitly set to JSON `null`. Generated request builders default these properties to
/// [`OptionalNullable::Omitted`]. Pass a normal value to emit it, or pass
/// [`OptionalNullable::Null`] to explicitly clear the property.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum OptionalNullable<T> {
    /// Do not include the property in the serialized request object.
    #[default]
    Omitted,
    /// Include the property with a JSON `null` value.
    Null,
    /// Include the property with the contained value.
    Value(T),
}

impl<T> OptionalNullable<T> {
    /// Returns `true` when the property should be omitted from a request object.
    pub const fn is_omitted(&self) -> bool {
        matches!(self, Self::Omitted)
    }

    /// Borrow the contained value while preserving the three states.
    pub fn as_ref(&self) -> OptionalNullable<&T> {
        match self {
            Self::Omitted => OptionalNullable::Omitted,
            Self::Null => OptionalNullable::Null,
            Self::Value(value) => OptionalNullable::Value(value),
        }
    }
}

impl<T> From<T> for OptionalNullable<T> {
    fn from(value: T) -> Self {
        Self::Value(value)
    }
}

impl From<&str> for OptionalNullable<String> {
    fn from(value: &str) -> Self {
        Self::Value(value.to_owned())
    }
}

impl<T: Serialize> Serialize for OptionalNullable<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Value(value) => value.serialize(serializer),
            Self::Omitted | Self::Null => serializer.serialize_none(),
        }
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for OptionalNullable<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Option::<T>::deserialize(deserializer).map(|value| match value {
            Some(value) => Self::Value(value),
            None => Self::Null,
        })
    }
}
