//! Expandable fields.

/// A field that the API returns either as a bare id string, or as the full
/// object when expansion is requested via the request's `expand` parameter.
///
/// ```no_run
/// # use bias::Expandable;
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
    /// The id of the referenced object (available whether or not it was expanded,
    /// provided the expanded object exposes an `id`).
    ///
    /// For the unexpanded case this is the id string directly. For the expanded
    /// case, prefer [`Expandable::as_object`] and read the object's own id.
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
