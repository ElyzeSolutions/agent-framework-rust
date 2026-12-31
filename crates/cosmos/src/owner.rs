//! Whose documents they are.

use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};

use crate::{PartitionKey, Query};

/// Whose conversation or checkpoint it is.
///
/// With an owner the partition key has three levels: tenant, user, and then the session or the workflow. So an id of another person
/// finds nothing, also when somebody guesses it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct DataOwner {
    /// The tenant.
    pub tenant_id: String,
    /// The person in the tenant.
    pub user_id: String,
}

impl DataOwner {
    /// The person of a tenant.
    #[must_use]
    pub fn new(tenant_id: impl Into<String>, user_id: impl Into<String>) -> Self {
        Self {
            tenant_id: tenant_id.into(),
            user_id: user_id.into(),
        }
    }

    /// The end of a condition that only the documents of this owner fulfil.
    pub(crate) const FILTER: &str = " AND c.tenant_id = @tenant_id AND c.user_id = @user_id";

    /// Fails when a part is missing.
    pub(crate) fn check(&self) -> Result<()> {
        if self.tenant_id.trim().is_empty() || self.user_id.trim().is_empty() {
            let text = "An owner needs a tenant_id and a user_id.";
            return Err(Error::new(ErrorKind::InvalidValue, text));
        }
        Ok(())
    }

    /// The parameters of [`FILTER`](Self::FILTER).
    pub(crate) fn add_to(&self, query: Query) -> Query {
        query
            .with("@tenant_id", self.tenant_id.as_str())
            .with("@user_id", self.user_id.as_str())
    }

    /// The partition of something that this owner has.
    pub(crate) fn partition(&self, last: &str) -> PartitionKey {
        PartitionKey::levels([self.tenant_id.as_str(), self.user_id.as_str(), last])
    }

    /// Writes the owner into a document.
    pub(crate) fn write_to(&self, document: &mut JsonMap) {
        document.insert("tenant_id".into(), self.tenant_id.as_str().into());
        document.insert("user_id".into(), self.user_id.as_str().into());
    }
}
