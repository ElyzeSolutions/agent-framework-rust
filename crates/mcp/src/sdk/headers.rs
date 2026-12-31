//! Calls of tools whose arguments also go into headers of HTTP (`x-mcp-header`, protocol 2026-07-28).

use rmcp::model::{
    CallToolRequestParams, CallToolResponse, ErrorCode, ListToolsRequest, PaginatedRequestParams,
    ServerResult,
};
use rmcp::{Peer, RoleClient, ServiceError};

use super::call::Caller;
use super::direct;

/// The most pages of the new list, as in Python. A list without an end cannot hold the call.
const MAX_PAGES: usize = 100;

/// Calls a tool.
///
/// The SDK knows the headers of a tool only from the lists of this connection. When the server refuses the headers, it did not run the tool.
/// So the list is loaded again, and the call goes out one more time.
pub(super) async fn call_tool(
    caller: &Caller<'_>,
    params: CallToolRequestParams,
    is_legacy: bool,
) -> Result<CallToolResponse, ServiceError> {
    if is_legacy {
        return caller.once(params).await;
    }
    let refused = match caller.once(params.clone()).await {
        Err(ServiceError::McpError(error)) if error.code == ErrorCode::HEADER_MISMATCH => {
            ServiceError::McpError(error)
        }
        other => return other,
    };
    if !list_again(caller.peer, &params.name).await {
        return Err(refused);
    }
    caller.once(params).await
}

/// Loads the list up to the page with this tool. The SDK reads the headers out of each page. False: the server did not give the list.
async fn list_again(peer: &Peer<RoleClient>, name: &str) -> bool {
    // What the SDK keeps is from before the change.
    peer.clear_response_cache().await;
    let mut cursor = None;
    for _ in 0..MAX_PAGES {
        let mut params = PaginatedRequestParams::default();
        params.cursor = cursor;
        let request = ListToolsRequest::with_param(params);
        let Ok(ServerResult::ListToolsResult(page)) = direct::send(peer, request.into()).await
        else {
            return false;
        };
        cursor = page.next_cursor;
        if cursor.is_none() || page.tools.iter().any(|tool| tool.name == name) {
            return true;
        }
    }
    true
}
