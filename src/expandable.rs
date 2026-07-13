//! Expandable fields.

/// A field that the API returns either as a bare id string, or as the full
/// object when expansion is requested via the request's `expand` parameter.
///
/// ```no_run
/// # use biaspay::Expandable;
/// # fn demo(customer: Expandable<String>) {
/// match customer.as_object() {
///     Some(obj) => { /* expanded */ }
///     None => { let _id = customer.id(); /* just the id */ }
/// }
/// # }
/// ```
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
pub enum Expandable<T> {
    /// The unexpanded id of the referenced object.
    Id(String),
    /// The fully expanded object.
    Object(Box<T>),
}

impl<T> Expandable<T> {
    /// The id of the referenced object, if this field is unexpanded.
    ///
    /// Returns `Some` only for the bare-id form. When the field was expanded,
    /// this returns `None` — use [`Expandable::as_object`] and read the
    /// object's own id instead.
    pub fn id(&self) -> Option<&str> {
        match self {
            Expandable::Id(id) => Some(id),
            Expandable::Object(_) => None,
        }
    }

    /// The expanded object, if expansion was requested and returned.
    pub fn as_object(&self) -> Option<&T> {
        match self {
            Expandable::Id(_) => None,
            Expandable::Object(obj) => Some(obj),
        }
    }

    /// Consume into the expanded object, if present.
    pub fn into_object(self) -> Option<T> {
        match self {
            Expandable::Id(_) => None,
            Expandable::Object(obj) => Some(*obj),
        }
    }

    /// Whether this field was expanded.
    pub fn is_expanded(&self) -> bool {
        matches!(self, Expandable::Object(_))
    }
}
