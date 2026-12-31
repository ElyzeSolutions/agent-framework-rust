//! The clients behind a router.

use std::sync::Arc;

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{ChatClient, ClientInfo};

/// Different clients, each one once.
pub(super) fn different<'a>(
    clients: impl IntoIterator<Item = &'a Arc<dyn ChatClient>>,
) -> Vec<&'a Arc<dyn ChatClient>> {
    let mut all: Vec<&Arc<dyn ChatClient>> = Vec::new();
    for client in clients {
        if !all.iter().any(|known| Arc::ptr_eq(known, client)) {
            all.push(client);
        }
    }
    all
}

/// Closes each client one time, also after one of them failed. The first error counts.
pub(super) async fn close_all<'a>(
    clients: impl IntoIterator<Item = &'a Arc<dyn ChatClient>>,
) -> Result<()> {
    let mut result = Ok(());
    for client in different(clients) {
        let closed = client.close().await;
        result = result.and(closed);
    }
    result
}

/// The facts about several clients behind one.
///
/// The provider, the model and the host are there when all clients have the same one. When one client keeps conversations by
/// default, all are treated so. When one client has no streams, all count as clients without them.
///
/// # Errors
///
/// The clients keep different handles in the session, or continue a conversation with different options. One list must have the
/// names of all others. If not, make the [`ClientInfo`] yourself: a name that is missing there could reach a wrong agent.
pub fn shared_info<'a>(
    clients: impl IntoIterator<Item = &'a Arc<dyn ChatClient>>,
) -> Result<ClientInfo> {
    let infos: Vec<&ClientInfo> = clients.into_iter().map(ChatClient::info).collect();
    let Some((first, others)) = infos.split_first() else {
        return Ok(ClientInfo::default());
    };
    let same = |has: fn(&ClientInfo, &ClientInfo) -> bool| others.iter().all(|it| has(first, it));
    let mut info = (*first).clone();
    if !same(|one, two| one.provider == two.provider) {
        info.provider = "".into();
    }
    if !same(|one, two| one.model == two.model) {
        info.model = None;
    }
    if !same(|one, two| one.server_address == two.server_address) {
        info.server_address = None;
    }
    info.stores_by_default = infos.iter().any(|info| info.stores_by_default);
    info.has_no_streams = infos.iter().any(|info| info.has_no_streams);
    info.session_keys = widest(infos.iter().map(|info| info.session_keys))?;
    info.continuation_options = widest(infos.iter().map(|info| info.continuation_options))?;
    Ok(info)
}

type Names = &'static [&'static str];

fn widest(lists: impl Iterator<Item = Names> + Clone) -> Result<Names> {
    let widest = lists.clone().max_by_key(|names| names.len());
    let widest = widest.unwrap_or_default();
    if lists.flatten().all(|name| widest.contains(name)) {
        return Ok(widest);
    }
    let text = "The clients keep different names in the session. Give the router a ClientInfo with all of them.";
    Err(Error::new(ErrorKind::InvalidValue, text))
}
