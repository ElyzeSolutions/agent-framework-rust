//! The agent, and one run of it.

use std::fmt;
use std::sync::Arc;

use agent_framework_agent::with_middleware;
use agent_framework_core::telemetry::{features, mark_feature_used};
use agent_framework_core::types::{
    AgentResponse, AgentResponseJoiner, AgentResponseUpdate, Error, ErrorKind, FinishReason,
    Message, Result,
};
use agent_framework_core::{Agent, AgentInfo, AgentStream, Delivery, Emitter, RunRequest, Session};
use serde_json::Value;

use crate::{Activities, Activity, CopilotClient, CopilotStudioAgentBuilder};

/// An agent of Copilot Studio.
///
/// Each run sends the texts of its messages as one question. Copilot Studio keeps the conversation, and the session keeps its id as
/// the [`service_id`](Session::service_id). Without a session, each run starts a new conversation.
///
/// The options, the tools, the limits and the compaction of a run do not count: the agent in Copilot Studio has its own.
#[derive(Clone)]
pub struct CopilotStudioAgent(pub(crate) Arc<Parts>);

pub(crate) struct Parts {
    pub(crate) info: AgentInfo,
    pub(crate) client: CopilotClient,
}

impl CopilotStudioAgent {
    /// Starts the settings of an agent.
    pub fn builder() -> CopilotStudioAgentBuilder {
        CopilotStudioAgentBuilder::default()
    }

    /// The client.
    #[must_use]
    pub fn client(&self) -> &CopilotClient {
        &self.0.client
    }
}

impl Agent for CopilotStudioAgent {
    fn info(&self) -> &AgentInfo {
        &self.0.info
    }

    fn respond(&self, request: RunRequest) -> AgentStream {
        let agent = self.clone();
        with_middleware(self, request, move |request| {
            let parts = Arc::clone(&agent.0);
            AgentStream::generate(|out| async move { run(&parts, request, out).await })
        })
    }
}

impl fmt::Debug for CopilotStudioAgent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CopilotStudioAgent")
            .field("info", &self.0.info)
            .field("client", &self.0.client)
            .finish()
    }
}

async fn run(
    agent: &Parts,
    request: RunRequest,
    out: Emitter<AgentResponseUpdate>,
) -> Result<AgentResponse> {
    mark_feature_used(features::COPILOTSTUDIO);
    let session = request.session.unwrap_or_default();
    // Two runs of a new session would start two conversations.
    let _lease = session.begin_run()?;
    let conversation = conversation(&agent.client, &session).await?;
    let texts: Vec<_> = request.input.iter().map(Message::text).collect();
    let question = texts.join("\n");
    let answer = agent.client.ask_question(&question, &conversation).await?;
    match request.delivery {
        Delivery::Streamed => stream(answer, &agent.info.id, out).await,
        Delivery::Whole => whole(answer, &agent.info.id).await,
    }
}

/// The conversation of the session. A new one stays in the session, also when the question then fails.
async fn conversation(client: &CopilotClient, session: &Session) -> Result<String> {
    match session.service_id() {
        Some(Value::String(id)) => return Ok(id),
        None | Some(Value::Null) => {}
        Some(_) => {
            let text = "CopilotStudioAgent requires service_session_id to be a string";
            return Err(Error::new(ErrorKind::AgentInvalidRequest, text));
        }
    }
    let mut activities = client.start_conversation(true).await?;
    let mut found = None;
    while let Some(activity) = activities.next().await? {
        found = activity.conversation_id().map(str::to_owned).or(found);
    }
    let id = found.ok_or_else(|| {
        let text = "Failed to start a new conversation.";
        Error::new(ErrorKind::AgentInvalidResponse, text)
    })?;
    session.set_service_id(Some(id.clone().into()));
    Ok(id)
}

/// Reads the messages. The parts of a text (`typing`) are for a stream only: the message has the same text again.
async fn whole(mut activities: Activities, agent_id: &str) -> Result<AgentResponse> {
    let mut answer = AgentResponse {
        agent_id: Some(agent_id.to_owned()),
        finish_reason: Some(FinishReason::STOP),
        ..AgentResponse::default()
    };
    while let Some(activity) = next_text(&mut activities, "message").await? {
        let (message, created_at) = activity.into_message();
        answer.created_at = created_at;
        answer.raw = message.raw.clone();
        answer
            .additional_properties
            .clone_from(&message.additional_properties);
        answer.messages.push(message);
    }
    let first = answer.messages.first();
    answer.response_id = first.and_then(|message| message.message_id.clone());
    Ok(answer)
}

/// Sends the parts of the text. The last one says that the answer is complete, so each part waits for the next one.
async fn stream(
    mut activities: Activities,
    agent_id: &str,
    out: Emitter<AgentResponseUpdate>,
) -> Result<AgentResponse> {
    let mut joiner = AgentResponseJoiner::new();
    let mut held: Option<AgentResponseUpdate> = None;
    let mut has_text = false;
    loop {
        let next = next_text(&mut activities, "typing").await;
        if let Ok(Some(activity)) = &next {
            // Spaces can stand between two words. Before the first word they say nothing.
            has_text |= !activity.text().trim().is_empty();
            if !has_text {
                continue;
            }
        }
        if let Some(mut update) = held.take() {
            if matches!(next, Ok(None)) {
                update.finish_reason = Some(FinishReason::STOP);
            }
            joiner.push(update.clone())?;
            out.send(update).await;
        }
        match next? {
            Some(activity) => held = Some(activity.into_update(agent_id)),
            None => return joiner.finish(),
        }
    }
}

/// The next activity of this kind that has a text.
async fn next_text(activities: &mut Activities, kind: &str) -> Result<Option<Activity>> {
    while let Some(activity) = activities.next().await? {
        // A whole message of spaces says nothing. A part can be the space between two words.
        let is_part = activity.kind() == "typing";
        let text = activity.text();
        if text.is_empty() || (!is_part && text.trim().is_empty()) {
            continue;
        }
        if activity.kind() == kind {
            return Ok(Some(activity));
        }
        // `message` and `typing` are two forms of the same answer.
        if !matches!(activity.kind(), "message" | "typing") {
            tracing::warn!("Unknown activity type '{}' received.", activity.kind());
        }
    }
    Ok(None)
}
