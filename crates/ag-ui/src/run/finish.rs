//! The end of a run.

use agent_framework_core::types::{AgentResponse, JsonMap, Result};

use super::follow::Live;
use super::record;
use crate::a2ui::has_surfaces;
use crate::emit::messages_event;
use crate::ids::new_id;
use crate::protocol::{Event, EventKind};

pub(super) async fn run(mut live: Live, answer: &AgentResponse) -> Result<()> {
    let session = live.session.session.clone();
    live.permits
        .end(|occurrence| record::is_collected(&session, occurrence));
    let mut events = Vec::new();
    if live.work.agent.0.options.has_structured_answer {
        read_structured(&mut live, answer, &mut events);
    }
    events.extend(live.writer.close_calls_and_ask());
    events.extend(live.writer.finish());
    live.clean_before(answer);

    let before = std::mem::take(&mut live.before);
    let has_messages = live.writer.has_messages();
    let messages = if has_messages {
        live.writer.messages(before)
    } else {
        before
    };
    let options = &live.work.agent.0.options;
    // Without a confirmation the screen shows the change of the state already. All messages again would only disturb it.
    let is_quiet = !options.confirms && live.writer.ends_with_prediction();
    // The screen shows surfaces in the order in which they came. All messages again would put the calls behind them.
    let has_surfaces = has_surfaces(&live.server_tools);
    if has_messages && options.sends_messages && !is_quiet && !has_surfaces {
        events.push(messages_event(messages.clone())?);
    }
    // The reader can go away at each event, so the conversation is saved first.
    live.save(messages).await;
    live.work.send_all(events).await;
    let interrupts = live.writer.interrupts().to_vec();
    live.work.finish(&interrupts).await;
    Ok(())
}

/// Reads the answer as JSON: `message` is the text for the person, and the others are the state.
fn read_structured(live: &mut Live, answer: &AgentResponse, events: &mut Vec<Event>) {
    let Ok(mut fields) = serde_json::from_str::<JsonMap>(&answer.text()) else {
        tracing::warn!("the answer of the agent is not a JSON object; the state does not change");
        return;
    };
    fields.retain(|_, value| !value.is_null());
    let message = fields
        .get("message")
        .and_then(|text| text.as_str())
        .map(str::to_owned);
    let schema = &live.work.agent.0.options.state_schema;
    if schema.is_empty() {
        fields.remove("message");
    } else {
        fields.retain(|name, _| schema.contains_key(name));
    }
    if !fields.is_empty() {
        live.writer.change_state(fields);
        events.push(live.writer.state_event());
    }
    if let Some(delta) = message.filter(|text| !text.is_empty()) {
        let message_id = new_id();
        let start = EventKind::TextMessageStart {
            message_id: message_id.clone(),
            role: "assistant".to_owned(),
            name: None,
        };
        let text = EventKind::TextMessageContent {
            message_id: message_id.clone(),
            delta,
        };
        events.extend([start.into(), text.into()]);
        events.push(EventKind::TextMessageEnd { message_id }.into());
    }
}
