//! Who may get an answer from the cache.

use std::fmt;
use std::sync::Arc;

use agent_framework_core::ChatRequest;
use serde_json::Value;

type Name = dyn Fn(&ChatRequest) -> Option<Value> + Send + Sync;

/// Who may get a kept answer.
///
/// The cache sees the messages and the options. It does not see for whom the program works: the person, the tenant, and the rights
/// that a tool used are values of the program. Two persons can send the same question and must not get the same answer, for example
/// "What is my balance?". So the program must say what separates its callers, and there is no default.
///
/// Name everything that can change the answer and is not in the messages or in the options.
///
/// ```
/// use agent_framework_clients::CacheScope;
///
/// #[derive(Clone)]
/// struct Caller {
///     tenant: String,
///     person: String,
/// }
///
/// // The program puts the caller into the values of the run.
/// let scope = CacheScope::by(|request| {
///     let caller = request.call.values.get::<Caller>()?;
///     Some([caller.tenant.as_str(), caller.person.as_str()].into_iter().collect())
/// });
/// ```
#[derive(Clone)]
pub struct CacheScope(Scope);

#[derive(Clone)]
enum Scope {
    Everyone,
    By(Arc<Name>),
}

impl CacheScope {
    /// Everybody who sends the same request gets the same answer. Only for requests without anything of a person or of a tenant.
    #[must_use]
    pub const fn everyone() -> Self {
        Self(Scope::Everyone)
    }

    /// Only requests with the same value share an answer. A request without a value does not use the cache at all.
    pub fn by(name: impl Fn(&ChatRequest) -> Option<Value> + Send + Sync + 'static) -> Self {
        Self(Scope::By(Arc::new(name)))
    }

    /// The part of the key for this request. `None`: the request must not use the cache.
    pub(super) fn of(&self, request: &ChatRequest) -> Option<Value> {
        match &self.0 {
            Scope::Everyone => Some(Value::from("everyone")),
            // In a list, so that no value of a program can look like the scope of everyone. Null says as little as no value.
            Scope::By(name) => name(request)
                .filter(|value| !value.is_null())
                .map(|value| Value::Array(vec![value])),
        }
    }
}

impl fmt::Debug for CacheScope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self.0 {
            Scope::Everyone => "CacheScope::Everyone",
            Scope::By(_) => "CacheScope::By",
        })
    }
}
