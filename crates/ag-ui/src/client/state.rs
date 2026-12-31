//! The state in the messages goes into its own field of the request.

use agent_framework_core::types::{Content, ContentKind, DataUri, JsonMap, Message};
use serde_json::Value;

use crate::state::STATE_CARRIER;

const JSON: &str = "application/json";

/// Takes the state out of the messages. The newest one counts, and no message with a state goes to the server as a message.
///
/// With `allow_unmarked`, a last message that is only a JSON file is a state too. Old programs send it so.
pub(super) fn take_state(messages: &mut Vec<Message>, allow_unmarked: bool) -> Option<JsonMap> {
    let last = messages.last().filter(|_| allow_unmarked);
    let last = last.filter(|message| !is_carrier(message));
    let unmarked = last.and_then(|message| match message.contents.as_slice() {
        [content] => read(content),
        _ => None,
    });
    if unmarked.is_some() {
        messages.pop();
        tracing::warn!("A state without a mark is an old form. Use state_carrier() instead.");
    }
    let mut state = None;
    messages.retain(|message| {
        if !is_carrier(message) {
            return true;
        }
        if let Some(newer) = message.contents.first().and_then(read) {
            state = Some(newer);
        }
        false
    });
    unmarked.or(state)
}

fn is_carrier(message: &Message) -> bool {
    let [content] = message.contents.as_slice() else {
        return false;
    };
    let mark = content.additional_properties.get(STATE_CARRIER);
    mark.is_some_and(|mark| *mark == true)
}

fn read(content: &Content) -> Option<JsonMap> {
    let ContentKind::Data(media) = &content.kind else {
        return None;
    };
    let is_json = |uri: &DataUri<'_>| uri.media_type == JSON && uri.is_base64;
    if media.media_type.as_deref() != Some(JSON)
        || !DataUri::parse(&media.uri).is_ok_and(|uri| is_json(&uri))
    {
        return None;
    }
    // The texts of these errors can repeat a part of the state.
    let state = content.bytes().ok().flatten();
    let state = state.and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
    match state {
        Some(Value::Object(state)) => Some(state),
        Some(_) => {
            tracing::warn!("AG-UI state carrier JSON must decode to an object");
            None
        }
        None => {
            tracing::warn!("Failed to extract state from message: it is not base64 of JSON");
            None
        }
    }
}
