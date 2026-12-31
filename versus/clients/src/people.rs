//! Who asks. The key of a client is the name of its person.

use agent_framework_a2a::protocol::A2AError;
use agent_framework_a2a::server::ServiceParams;
use agent_framework_hosting::Owner;
use agent_framework_hosting::web::OwnerRule;

/// A request with this key has no owner.
const NOBODY: &str = "nobody";

fn person(header: &str) -> Option<&str> {
    let name = header.strip_prefix("Bearer ")?;
    (name != NOBODY).then_some(name)
}

pub(crate) fn rule() -> OwnerRule {
    OwnerRule::new(|request| {
        let header = request.headers.get("authorization")?.to_str().ok()?;
        Owner::new(person(header)?).ok()
    })
}

pub(crate) fn caller(params: &ServiceParams) -> Result<String, A2AError> {
    let header = params.get("authorization").and_then(|all| all.first());
    let name = header.and_then(|header| person(header));
    let name = name.ok_or_else(|| A2AError::invalid_request("The request needs a sign-in."))?;
    Ok(name.to_owned())
}
