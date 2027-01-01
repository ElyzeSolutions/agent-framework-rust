//! Looks at the start of a body.
//!
//! Some models and many other services ignore that a request asks for events, and give a whole answer. The header of the answer is not
//! always right about that, but the first letters are.

use agent_framework_core::types::Result;
use agent_framework_transport::Body;
use bytes::{Bytes, BytesMut};
use futures_util::{StreamExt as _, stream};

use super::connection::Connection;

/// The names of the fields of an event, and the mark of a comment.
const STARTS: [&[u8]; 5] = [b"data:", b"event:", b"id:", b"retry:", b":"];

/// A text in UTF-8 can start with this mark. The reader of the events takes it away.
const MARK: &[u8] = b"\xef\xbb\xbf";

/// True when the body has events. The body that comes back is complete.
pub(super) async fn has_events(connection: &Connection, mut body: Body) -> Result<(bool, Body)> {
    let mut head = BytesMut::new();
    let is_events = loop {
        let start = head.strip_prefix(MARK).unwrap_or(&head).trim_ascii_start();
        let may_be = |name: &&[u8]| name.starts_with(start) || start.starts_with(name);
        // Enough letters came when no name fits, or when one fits completely.
        let is_mark = MARK.starts_with(&head);
        if !start.is_empty() && !is_mark && !STARTS.iter().any(may_be) {
            break false;
        }
        if STARTS.iter().any(|name| start.starts_with(name)) {
            break true;
        }
        match body.next().await {
            Some(part) => head.extend_from_slice(&part.map_err(|it| connection.broken(it))?),
            None => break false,
        }
    };
    let head: Bytes = head.freeze();
    let body = stream::iter([Ok(head)]).chain(body);
    Ok((is_events, Body::stream(body)))
}
