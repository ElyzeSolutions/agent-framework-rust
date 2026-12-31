//! Requests that go to the server in each case, also when the SDK keeps an answer that is still fresh.

use rmcp::RoleClient;
use rmcp::model::{CancelledNotificationParam, ClientRequest, RequestId, ServerResult};
use rmcp::service::{Peer, PeerRequestOptions, ServiceError};

use super::progress::Listeners;
use crate::progress::CallProgress;

/// Sends a request and waits for its result. When the future is dropped, the server gets a notice of it.
pub(super) async fn send(
    peer: &Peer<RoleClient>,
    request: ClientRequest,
) -> Result<ServerResult, ServiceError> {
    send_heard(peer, request, None).await
}

/// The same, and `listener` hears how far the server is.
pub(super) async fn send_heard(
    peer: &Peer<RoleClient>,
    request: ClientRequest,
    listener: Option<(&Listeners, CallProgress)>,
) -> Result<ServerResult, ServiceError> {
    let options = PeerRequestOptions::no_options();
    let handle = peer.send_request_with_option(request, options).await?;
    // The SDK makes the token while it sends. A notice that is faster than the next line is lost, and that does no harm.
    let token = &handle.progress_token;
    let _listening =
        listener.map(|(listeners, progress)| listeners.listen(token.clone(), progress));
    let mut waiting = Waiting {
        peer,
        id: Some(handle.id.clone()),
    };
    let result = handle.await_response().await;
    waiting.id = None;
    result
}

struct Waiting<'a> {
    peer: &'a Peer<RoleClient>,
    id: Option<RequestId>,
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        let (Some(id), Ok(runtime)) = (self.id.take(), tokio::runtime::Handle::try_current())
        else {
            return;
        };
        let peer = self.peer.clone();
        let reason = "request abandoned by the caller".to_owned();
        let notice = CancelledNotificationParam::new(Some(id), Some(reason));
        // It is only a wish. When the connection is gone, the request is gone too.
        drop(runtime.spawn(async move { peer.notify_cancelled(notice).await }));
    }
}
