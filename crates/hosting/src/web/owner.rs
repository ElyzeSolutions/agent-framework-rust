//! Finds the owner of a request.

use std::fmt;
use std::sync::Arc;

use http::request::Parts;

use crate::{HostError, HostResult, Owner};

/// How a server finds the owner of a request. Each server needs one: there is no default that lets people share their conversations.
///
/// The rule reads what the sign-in of the program left in the request, and does not wait. A sign-in that has to ask somebody belongs
/// into a layer before the router, which puts the person into the extensions of the request:
///
/// ```
/// use agent_framework_hosting::Owner;
/// use agent_framework_hosting::web::OwnerRule;
///
/// #[derive(Clone)]
/// struct SignedIn {
///     subject: String,
/// }
///
/// let rule = OwnerRule::new(|request| {
///     let person = request.extensions.get::<SignedIn>()?;
///     Owner::new(person.subject.as_str()).ok()
/// });
/// ```
///
/// A program for one person says so: `OwnerRule::new(|_| Owner::new("me").ok())`.
///
/// A browser sends a cookie also when a page of somebody else makes the request. The routers do not look at the origin of a request, so a
/// sign-in with a cookie needs a layer that does.
#[derive(Clone)]
pub struct OwnerRule(Arc<Rule>);

type Rule = dyn Fn(&Parts) -> Option<Owner> + Send + Sync;

impl fmt::Debug for OwnerRule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("OwnerRule")
    }
}

impl OwnerRule {
    /// A rule. A request without an owner gets the status 401.
    pub fn new(rule: impl Fn(&Parts) -> Option<Owner> + Send + Sync + 'static) -> Self {
        Self(Arc::new(rule))
    }

    /// The owner of a request.
    ///
    /// # Errors
    ///
    /// The request has none.
    pub fn owner(&self, request: &Parts) -> HostResult<Owner> {
        (self.0)(request).ok_or_else(HostError::unauthorized)
    }
}
