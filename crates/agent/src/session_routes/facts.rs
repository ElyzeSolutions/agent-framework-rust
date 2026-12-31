//! What a run must know about the clients of all routes.

use agent_framework_core::ClientInfo;
use agent_framework_core::types::{Error, ErrorKind, Result};

type Names = &'static [&'static str];

/// True when both clients can continue the same conversation of a service.
pub(super) fn is_same_service(one: &ClientInfo, two: &ClientInfo) -> bool {
    one.provider == two.provider && one.server_address == two.server_address
}

/// The facts that hold for all clients. A fact that is not the same for all is left out.
pub(super) fn shared(infos: &[&ClientInfo]) -> Result<ClientInfo> {
    let Some((first, others)) = infos.split_first() else {
        return Ok(ClientInfo::default());
    };
    let is_same =
        |has: fn(&ClientInfo, &ClientInfo) -> bool| others.iter().all(|it| has(first, it));
    let mut info = (*first).clone();
    if !is_same(|one, two| one.provider == two.provider) {
        info.provider = "".into();
    }
    if !is_same(|one, two| one.model == two.model) {
        info.model = None;
    }
    if !is_same(|one, two| one.server_address == two.server_address) {
        info.server_address = None;
    }
    info.stores_by_default = infos.iter().any(|info| info.stores_by_default);
    info.has_no_streams = infos.iter().any(|info| info.has_no_streams);
    info.session_keys = widest(infos, |info| info.session_keys)?;
    info.continuation_options = widest(infos, |info| info.continuation_options)?;
    Ok(info)
}

/// The list that has the names of all others.
fn widest(infos: &[&ClientInfo], names: fn(&ClientInfo) -> Names) -> Result<Names> {
    let lists = infos.iter().map(|info| names(info));
    let widest = lists.clone().max_by_key(|names| names.len());
    let widest = widest.unwrap_or_default();
    if lists.flatten().all(|name| widest.contains(name)) {
        return Ok(widest);
    }
    let text = "These clients keep different names in the session, so they cannot be behind one agent. Make an agent for each of them.";
    Err(Error::new(ErrorKind::InvalidValue, text))
}

/// True when some services keep a conversation by default and others do not.
pub(super) fn is_mixed(infos: &[&ClientInfo]) -> bool {
    let has = |wanted| infos.iter().any(|info| info.stores_by_default == wanted);
    has(true) && has(false)
}
