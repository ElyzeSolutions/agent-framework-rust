//! New ids.

/// An id that nobody has used.
pub(crate) fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}
