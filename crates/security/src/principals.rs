//! The persons that may read a content.

use std::collections::BTreeSet;
use std::fmt;

use agent_framework_core::types::{Error, ErrorKind, Result};
use serde_json::{Value, json};

/// The key of the persons in the metadata of a [`Label`](crate::Label) and in the policy of a tool.
pub const PRINCIPALS: &str = "agent_framework.security.principals";

/// One person of one tenant.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct Principal {
    tenant_id: String,
    user_id: String,
}

/// Persons that may read a content. There is always at least one.
///
/// ```
/// use agent_framework_security::Principals;
///
/// let one = Principals::one("tenant", "user").unwrap();
/// assert!(one.is_part_of(&one));
/// assert!(Principals::one("tenant", " ").is_err());
/// ```
#[derive(Clone, PartialEq, Eq)]
pub struct Principals(BTreeSet<Principal>);

/// The ids are private, so only the number is shown.
impl fmt::Debug for Principals {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Principals")
            .field("count", &self.0.len())
            .finish()
    }
}

impl Principals {
    /// One person.
    ///
    /// # Errors
    ///
    /// An id is blank.
    pub fn one(tenant_id: impl Into<String>, user_id: impl Into<String>) -> Result<Self> {
        Self::read(&json!([{"tenant_id": tenant_id.into(), "user_id": user_id.into()}]))
    }

    /// Reads a list of persons. One wrong entry makes the whole list wrong.
    ///
    /// # Errors
    ///
    /// The value is not a list, it is empty, or an entry does not have exactly the two ids.
    pub fn read(value: &Value) -> Result<Self> {
        let list = value.as_array().filter(|list| !list.is_empty());
        let list = list.ok_or_else(|| wrong("Principals must be a list that is not empty."))?;
        let persons = list.iter().map(|entry| {
            let entry = entry.as_object().filter(|entry| entry.len() == 2);
            let id = |name| {
                let id = entry?.get(name)?.as_str()?;
                (!id.trim().is_empty()).then(|| id.to_owned())
            };
            let person = id("tenant_id").zip(id("user_id"));
            let (tenant_id, user_id) = person.ok_or_else(|| {
                wrong("A principal must have exactly a tenant_id and a user_id that are not blank.")
            })?;
            Ok(Principal { tenant_id, user_id })
        });
        persons.collect::<Result<_>>().map(Self)
    }

    /// The list in its fixed order.
    #[must_use]
    pub fn to_value(&self) -> Value {
        let persons = self.0.iter();
        let persons = persons.map(|person| {
            json!({
                "tenant_id": person.tenant_id,
                "user_id": person.user_id,
            })
        });
        persons.collect()
    }

    /// True when `other` has all these persons.
    #[must_use]
    pub fn is_part_of(&self, other: &Self) -> bool {
        self.0.is_subset(&other.0)
    }

    /// Adds the persons of `other`.
    pub(crate) fn join(&mut self, other: Self) {
        self.0.extend(other.0);
    }
}

fn wrong(text: &str) -> Error {
    Error::new(ErrorKind::InvalidValue, text)
}
