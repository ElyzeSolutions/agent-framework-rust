//! `InvokeAzureAgent`: an agent answers, and can ask the outside until a condition is false.

mod input;
mod output;
mod question;

use std::collections::BTreeMap;
use std::sync::Arc;

use agent_framework_core::types::{AgentResponse, ContentKind, Error, ErrorKind, Message, Result};
use agent_framework_core::{Agent, Delivery, RunRequest, Session};
use agent_framework_workflows::speak_for_itself;
use uuid::Uuid;

use self::input::Input;
use self::output::Output;
pub(super) use self::output::auto_send;
use self::question::Rounds;
pub use self::question::{AgentExternalInputRequest, AgentExternalInputResponse};
use super::fields::Fields;
use super::term::Term;
use crate::message;
use crate::value::Record;
use crate::workflow::{Action, Asking, Call, Services, Step};

/// The rounds with the outside when the definition says nothing.
const ROUNDS: u64 = 100;

/// The answer of an agent, and the session of this run.
type Answered = (AgentResponse, Session);

/// Calls one agent.
pub(super) struct CallAgent {
    agents: Arc<BTreeMap<String, Arc<dyn Agent>>>,
    name: Option<Term>,
    conversation: Term,
    input: Input,
    output: Output,
    /// After each answer: true asks the outside for more.
    when: Option<Term>,
    max_rounds: u64,
}

impl CallAgent {
    /// Reads `agent` or `agentName`, `conversationId`, `input` and `output`.
    pub(super) fn read(fields: Fields<'_>, services: &Services) -> Result<Self> {
        let agent = fields.inner("agent");
        let name = match agent.and_then(|agent| agent.term("name")) {
            Some(name) => Some(name),
            None if agent.is_some() => fields.term("agentName"),
            None => fields.term("agent").or(fields.term("agentName")),
        };
        if agent.is_some_and(|agent| agent.get("version").is_some()) {
            tracing::warn!(
                action = fields.id,
                "The field 'agent.version' has no effect: the program registers one agent for each name"
            );
        }
        let repeat = fields
            .inner("input")
            .and_then(|input| input.inner("externalLoop"));
        let rounds = repeat.and_then(|repeat| repeat.get("maxIterations"));
        let max_rounds = match rounds {
            None => ROUNDS,
            Some(rounds) => rounds.to_text().parse().map_err(|_| {
                fields.error("the field 'input.externalLoop.maxIterations' must be a whole number")
            })?,
        };
        Ok(Self {
            agents: Arc::clone(&services.agents),
            name,
            conversation: fields.term_or_blank("conversationId"),
            input: Input::read(fields)?,
            output: Output::read(fields)?,
            when: repeat.and_then(|repeat| repeat.term("when")),
            max_rounds,
        })
    }

    /// Runs the agent with the whole conversation in a new session and keeps its answer.
    async fn ask(
        &self,
        call: &mut Call,
        name: &str,
        conversation: Option<&str>,
        input: String,
    ) -> Result<Answered> {
        if !input.is_empty() {
            add(call, conversation, &Message::user(input.as_str()))?;
        }
        let history = call.state.messages(conversation).iter();
        let mut history = history
            .map(message::from_value)
            .collect::<Result<Vec<_>>>()?;
        if history.is_empty() {
            history.push(Message::user(input));
        }
        warn_about_open_calls(name, &history);
        self.run_agent(call, name, conversation, history, Session::new())
            .await
    }

    /// Runs the agent in a session. A new session gets the whole conversation, and another one knows all but the last messages.
    async fn run_agent(
        &self,
        call: &mut Call,
        name: &str,
        conversation: Option<&str>,
        input: Vec<Message>,
        session: Session,
    ) -> Result<Answered> {
        let agent = self.agents.get(name).ok_or_else(|| {
            let text = format!("Agent '{name}' invocation failed: not found in registry");
            Error::new(ErrorKind::AgentInvalidRequest, text)
        })?;
        // A mistake in the formula must show before the agent does anything.
        let is_shown = self.output.is_shown(call)?;
        let mut request = RunRequest::new(input);
        request.session = Some(session.clone());
        request.options.tools = call.ctx.tools().to_vec();
        request.values = call.ctx.values()?;
        request.delivery = Delivery::Whole;
        let answer = agent.respond(request).finish().await;
        let mut answer = answer.map_err(|error| about(name, error))?;
        for message in &mut answer.messages {
            speak_for_itself(&mut message.role);
        }
        if let Some(error) = failure_of(name, &answer) {
            return Err(error);
        }
        let text = answer.text();
        if is_shown && !text.is_empty() {
            call.ctx.output(text.clone());
        }
        if answer.messages.is_empty() && !text.is_empty() {
            add(call, conversation, &Message::assistant(text))?;
        }
        for message in &answer.messages {
            add(call, conversation, message)?;
        }
        self.output.keep(call, name, &answer)?;
        Ok((answer, session))
    }

    fn wants_more(&self, call: &Call) -> Result<bool> {
        match &self.when {
            Some(when) => Ok(when.value(&call.state)?.is_truthy()),
            None => Ok(false),
        }
    }

    /// Asks the outside, and remembers under the id of the question what this action needs then.
    fn wait(call: &Call, rounds: Rounds, answer: &AgentResponse) -> Result<()> {
        let question = AgentExternalInputRequest {
            request_id: Uuid::new_v4().to_string(),
            agent_name: rounds.agent_name.clone(),
            agent_response: answer.text(),
            iteration: rounds.iteration.saturating_sub(1),
            messages: answer.messages.clone(),
            function_calls: output::open_calls(answer),
        };
        let id = question.request_id.clone();
        call.ctx.set_state(Rounds::key(&id), rounds)?;
        call.ctx
            .ask_with_id::<_, AgentExternalInputResponse>(&id, question);
        Ok(())
    }
}

/// The error of an answer that says that the agent failed. The last one counts: a general error can come before the real one.
fn failure_of(name: &str, answer: &AgentResponse) -> Option<Error> {
    let mut contents = answer
        .messages
        .iter()
        .rev()
        .flat_map(|message| message.contents.iter().rev());
    let error = contents.find_map(|content| match &content.kind {
        ContentKind::Error(error) => Some(error),
        _ => None,
    })?;
    let or = |text: &Option<String>, other: &str| {
        let text = text
            .as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty());
        text.unwrap_or(other).to_owned()
    };
    let code = or(&error.error_code, "unknown");
    let message = or(&error.message, "No error message was provided.");
    let text = format!("Agent '{name}' failed [{code}]: {message}");
    Some(Error::new(ErrorKind::AgentInvalidResponse, text))
}

/// The session, when a person must decide about a tool of the agent before it can go on.
fn waiting((answer, session): &Answered) -> Option<Session> {
    let mut requests = answer.user_input_requests();
    requests.next().map(|_| session.clone())
}

/// Adds a message to a conversation. Without an id it is the one of the workflow.
pub(super) fn add(call: &mut Call, conversation: Option<&str>, message: &Message) -> Result<()> {
    let value = message::to_value(message)?;
    match conversation {
        Some(id) => call.state.add_message_to(id, value),
        None => call.state.add_message(value),
    }
}

/// An error that says already what is wrong with the request or the answer stays.
fn about(name: &str, error: Error) -> Error {
    if matches!(
        error.kind(),
        ErrorKind::AgentInvalidRequest | ErrorKind::AgentInvalidResponse
    ) {
        return error;
    }
    let text = format!("Agent '{name}' invocation failed: {error}");
    Error::new(ErrorKind::AgentInvalidResponse, text).with_source(error)
}

fn warn_about_open_calls(agent: &str, history: &[Message]) {
    let open = output::calls_without_results(history).len();
    if open > 0 {
        // Safe in a log: `open` is a number.
        tracing::warn!(
            agent,
            open,
            "The conversation has orphaned tool calls without results. A model service can refuse it"
        );
    }
}

impl Action for CallAgent {
    fn agents(&self) -> Vec<Arc<dyn Agent>> {
        let name = self.name.as_ref();
        let agents = name.map_or_default(|name| name.choices(&self.agents));
        agents.into_iter().cloned().collect()
    }

    async fn run(&self, call: &mut Call) -> Result<Option<Step>> {
        let name = self.name.as_ref().map(|name| name.text(&call.state));
        let name = name.transpose()?.filter(|name| !name.is_empty());
        let Some(name) = name else {
            tracing::warn!("InvokeAzureAgent action missing 'agent' or 'agent.name' property");
            return Ok(Some(Step::Done));
        };
        let conversation = self.conversation.text(&call.state)?;
        let conversation = Some(conversation).filter(|id| !id.is_empty());
        let input = self.input.text(&call.state)?;
        let answer = self
            .ask(call, &name, conversation.as_deref(), input)
            .await?;
        let waiting = waiting(&answer);
        if waiting.is_none() && !self.wants_more(call)? {
            return Ok(Some(Step::Done));
        }
        let rounds = Rounds {
            agent_name: name,
            iteration: 1,
            conversation,
            waiting,
        };
        Self::wait(call, rounds, &answer.0)?;
        Ok(None)
    }
}

impl Asking<AgentExternalInputRequest, AgentExternalInputResponse> for CallAgent {
    async fn resume(
        &self,
        call: &mut Call,
        question: AgentExternalInputRequest,
        answer: AgentExternalInputResponse,
    ) -> Result<Option<Step>> {
        let key = Rounds::key(&question.request_id);
        let Some(rounds) = call.ctx.get_state::<Rounds>(&key)? else {
            tracing::error!(
                "The state of the loop with the outside is not there. The workflow goes on without it"
            );
            return Ok(Some(Step::Done));
        };
        call.ctx.delete_state(&key)?;
        let conversation = rounds.conversation.as_deref();
        let mut messages = answer.all_messages();
        for message in &messages {
            add(call, conversation, message)?;
        }
        let input = answer.user_input;
        call.state.set("Local.userInput", input.as_str())?;
        let last = Record::new().with("Text", input.as_str());
        call.state.set("System.LastMessage", last)?;
        if rounds.waiting.is_none() && !self.wants_more(call)? {
            return Ok(Some(Step::Done));
        }
        let name = rounds.agent_name.as_str();
        let answer = if let Some(session) = rounds.waiting.clone() {
            // The session has the conversation already, so the agent gets only what is new.
            if !input.is_empty() {
                let said = Message::user(input);
                add(call, conversation, &said)?;
                messages.push(said);
            }
            self.run_agent(call, name, conversation, messages, session)
                .await?
        } else {
            self.ask(call, name, conversation, input).await?
        };
        let waiting = waiting(&answer);
        if waiting.is_none() && !self.wants_more(call)? {
            return Ok(Some(Step::Done));
        }
        if rounds.iteration >= self.max_rounds {
            let max = self.max_rounds;
            // Safe in a log: `max` is a number.
            tracing::warn!(
                max,
                "The loop with the outside is over after its most rounds"
            );
            return Ok(Some(Step::Done));
        }
        let rounds = Rounds {
            iteration: rounds.iteration.saturating_add(1),
            waiting,
            ..rounds
        };
        Self::wait(call, rounds, &answer.0)?;
        Ok(None)
    }
}
