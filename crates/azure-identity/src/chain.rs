//! Several ways to sign in, one after the other.

use std::sync::OnceLock;

use agent_framework_transport::{CredentialError, TokenCredential};
use tokio::sync::Mutex;

use crate::AzureCredential;
use crate::failure::Failure;

/// Tries its members in their order. The first one that gives a token does all later work.
pub(crate) struct Chain {
    pub(crate) members: Vec<AzureCredential>,
    chosen: OnceLock<usize>,
    /// Held by the one call that looks for the member. Two calls could find two: not each member has a token for a chosen tenant.
    choosing: Mutex<()>,
}

impl Chain {
    pub(crate) fn new(members: Vec<AzureCredential>) -> Self {
        Self {
            members,
            chosen: OnceLock::new(),
            choosing: Mutex::new(()),
        }
    }

    fn chosen(&self) -> Option<&AzureCredential> {
        self.members.get(*self.chosen.get()?)
    }

    /// # Errors
    ///
    /// The error of the chosen member, or of a member that is set up and gives no token: another member could be somebody else. Without
    /// both, the reasons of all members.
    pub(crate) async fn token(
        &self,
        scope: &str,
        tenant: Option<&str>,
    ) -> Result<String, CredentialError> {
        if let Some(member) = self.chosen() {
            return ask(member, scope, tenant).await;
        }
        // When this future is dropped or finds nobody, the next call looks.
        let choice = self.choosing.lock().await;
        if let Some(member) = self.chosen() {
            drop(choice);
            return ask(member, scope, tenant).await;
        }
        let mut reasons = Vec::new();
        for (index, member) in self.members.iter().enumerate() {
            match ask(member, scope, tenant).await {
                Ok(token) => {
                    self.chosen.get_or_init(|| index);
                    return Ok(token);
                }
                Err(error) => match error.downcast_ref::<Failure>() {
                    Some(failure) if failure.is_missing => reasons.push(failure.to_string()),
                    _ => return Err(error),
                },
            }
        }
        let text = if reasons.is_empty() {
            "no way to sign in was given".to_owned()
        } else {
            format!("nobody is signed in:\n- {}", reasons.join("\n- "))
        };
        Err(Failure::missing("the chain", text).into())
    }
}

async fn ask(
    member: &AzureCredential,
    scope: &str,
    tenant: Option<&str>,
) -> Result<String, CredentialError> {
    match tenant {
        Some(tenant) => member.token_of_tenant(scope, tenant).await,
        None => member.token(scope).await,
    }
}
