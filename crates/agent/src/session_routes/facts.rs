//! What a run must know about the clients of all routes.

use agent_framework_core::ClientInfo;

/// True when both clients can continue the same conversation of a service.
pub(super) fn is_same_service(one: &ClientInfo, two: &ClientInfo) -> bool {
    one.provider == two.provider && one.server_address == two.server_address
}

/// True when some services keep a conversation by default and others do not.
pub(super) fn is_mixed(infos: &[&ClientInfo]) -> bool {
    let has = |wanted| infos.iter().any(|info| info.stores_by_default == wanted);
    has(true) && has(false)
}
