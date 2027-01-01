//! One run of the agent.

use std::collections::HashSet;

use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, Content, ContentKind, Result, Role,
};
use agent_framework_core::{AgentStream, Delivery, RunRequest, Session, keys};
use tracing::{info, warn};

use super::operations::{self, Operations};
use super::{AgentExecutorContext, AgentExecutorResponse, AgentHost};
use crate::DataValue;

impl AgentHost {
    /// The usual turn: runs the agent, and sends its answer to the next executors.
    pub(super) async fn usual_turn(&self, ctx: &AgentExecutorContext) -> Result<()> {
        let Some(answer) = self.run(ctx).await? else {
            let mut guard = self.0.memory();
            let memory = &mut *guard;
            memory.conversation.clone_from(&memory.cache);
            return Ok(());
        };
        let conversation = {
            let mut memory = self.0.memory();
            let mut conversation = std::mem::take(&mut memory.cache);
            conversation.extend(answer.messages.iter().cloned());
            memory.conversation.clone_from(&conversation);
            conversation
        };
        ctx.send(AgentExecutorResponse {
            executor_id: self.id().to_owned(),
            agent_response: answer,
            full_conversation: conversation,
        });
        Ok(())
    }

    /// Runs the agent with the messages that wait, and yields its answer. The messages still wait after it.
    ///
    /// There is no answer when the agent asks the outside. Then its turn comes again after the last answer to its questions, and the
    /// answers are the messages that wait.
    ///
    /// # Errors
    ///
    /// The agent failed, or its questions have no good ids.
    pub async fn run(&self, ctx: &AgentExecutorContext) -> Result<Option<AgentResponse>> {
        let shared = &self.0;
        let input = shared.input();
        if input.is_empty() {
            warn!(
                "AgentExecutor {}: Running agent with empty message cache. This could lead to service error for some LLM providers.",
                shared.id
            );
        }
        let session = shared.memory().session.clone();
        let mut request = RunRequest::new(input);
        request.options = ctx.agent_options(&*shared.agent);
        request.options.tools.extend(ctx.tools().iter().cloned());
        request.values = ctx.values()?;
        request.delivery = if ctx.is_streaming() {
            Delivery::Streamed
        } else {
            Delivery::Whole
        };
        request.session = Some(session.clone());
        let mut answer = {
            let _mark = Mark::set(&session);
            let stream = shared.agent.respond(request);
            if ctx.is_streaming() {
                show(stream, ctx).await?
            } else {
                stream.finish().await?
            }
        };
        for message in &mut answer.messages {
            speak_for_itself(&mut message.role);
        }
        let questions: Vec<Content> = answer.user_input_requests().cloned().collect();
        if questions.is_empty() {
            if !ctx.is_streaming() {
                ctx.output(answer.clone());
            }
            return Ok(Some(answer));
        }
        let all = answer.messages.iter().map(|one| one.contents.len()).sum();
        warn_if_mixed(answer.response_id.as_deref(), questions.len(), all);
        self.register(&questions, &answer, ctx)?;
        info!(
            "AgentExecutor {}: Agent did not complete, awaiting user input",
            shared.id
        );
        Ok(None)
    }
}

/// Tells the history of the agent that this executor keeps the results of tools that wait next to a call for a computer. It gives them
/// back together with the answer of the computer. The mark also goes away when the run is dropped.
struct Mark(Session);

impl Mark {
    fn set(session: &Session) -> Self {
        session.set(keys::DEFERRED_RESULTS, true);
        Self(session.clone())
    }
}

impl Drop for Mark {
    fn drop(&mut self) {
        self.0.remove(keys::DEFERRED_RESULTS);
    }
}

/// An answer is always the word of the agent. An agent on another machine can write any role, and its message must not become an
/// instruction of the system or the word of the user for the other agents. Each kind of workflow calls this for each message.
pub fn speak_for_itself(role: &mut Role) {
    if *role != Role::ASSISTANT && *role != Role::TOOL {
        *role = Role::ASSISTANT;
    }
}

/// Shows each update to the reader, and gives the whole answer.
///
/// A question to the outside is not an output: the workflow asks it. A service can say later in the same stream that it made a call for
/// a computer itself. So from the first such call on, the updates wait for the whole answer. An agent can also give its answer without
/// any update. Then the reader gets it at the end.
async fn show(mut stream: AgentStream, ctx: &AgentExecutorContext) -> Result<AgentResponse> {
    let mut known = Operations::default();
    let mut held = Vec::new();
    let mut has_updates = false;
    while let Some(update) = stream.next().await {
        let mut update = update?;
        if let Some(role) = &mut update.role {
            speak_for_itself(role);
        }
        has_updates = true;
        let place = known.add(&update);
        if !held.is_empty() || update.contents.iter().any(waits_for_computer) {
            held.push((update, place));
            continue;
        }
        let questions = update.user_input_requests().count();
        if questions == 0 {
            known.show(place, &update);
            ctx.output(update);
            ctx.flush().await;
        } else {
            let all = update.contents.len();
            warn_if_mixed(update.response_id.as_deref(), questions, all);
        }
    }
    let answer = stream.finish().await?;
    if !has_updates {
        for mut update in answer.to_updates() {
            if let Some(role) = &mut update.role {
                speak_for_itself(role);
            }
            let place = known.add(&update);
            held.push((update, place));
        }
    }
    show_held(held, &answer, &mut known, ctx);
    if let Some(end) = known.hidden_end(&answer) {
        ctx.show_progress(DataValue::new(end));
    }
    Ok(answer)
}

fn show_held(
    held: Vec<(AgentResponseUpdate, operations::Place)>,
    answer: &AgentResponse,
    known: &mut Operations,
    ctx: &AgentExecutorContext,
) {
    let contents = answer.messages.iter().flat_map(|one| &one.contents);
    let done: HashSet<(&str, &str)> = contents
        .filter(|content| !content.user_input_request)
        .filter_map(Content::as_computer_call)
        .map(|call| (call.id.as_str(), call.call_id.as_str()))
        .collect();
    for (mut update, place) in held {
        for content in &mut update.contents {
            if let ContentKind::ComputerCall(call) = &mut content.kind
                && done.contains(&(call.id.as_str(), call.call_id.as_str()))
            {
                call.informational_only = true;
                content.user_input_request = false;
            }
        }
        update
            .contents
            .retain(|content| !content.user_input_request);
        if !update.contents.is_empty() {
            known.show(place, &update);
            ctx.output(update);
        }
    }
}

/// True for a call that the host must make on a computer.
pub(super) fn waits_for_computer(content: &Content) -> bool {
    content.user_input_request && content.as_computer_call().is_some()
}

fn warn_if_mixed(response_id: Option<&str>, questions: usize, all: usize) {
    if questions != all {
        // Safe in a log: `all` is a number, and `unwrap_or` gives the id of the answer.
        warn!(
            "Response {} contains {questions} user input requests but total message contents are {all}. The contents that are no user \
             input requests will not be emitted.",
            response_id.unwrap_or("without an id")
        );
    }
}
