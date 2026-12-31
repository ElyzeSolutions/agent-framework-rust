//! Plays the turns of a scenario and writes down what a caller can see.

use std::io::{Read as _, Write as _};
use std::net::TcpStream;
use std::sync::Arc;

use agent_framework_core::types::{AgentResponse, Content, Result as Outcome};
use agent_framework_core::{Agent, AgentExt as _, Session};
use futures_util::StreamExt as _;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::sync::Notify;
use versus::{History, Mode, Scenario, Stop, Turn, TurnOutcome};

use crate::errors::describe;
use crate::options::chat_options;
use crate::telemetry::Observed;
use crate::tools::ToolLog;
use crate::{Failure, agent, input, workflow};

pub(crate) struct Conversation<'a> {
    scenario: &'a Scenario,
    mode: Mode,
    url: &'a str,
    log: ToolLog,
    agent: Arc<dyn Agent>,
    session: Option<Session>,
    /// All approval requests so far. The scenario names them by their number.
    requests: Vec<Content>,
    turns: Vec<TurnOutcome>,
    /// The stores for `OpenTelemetry`, when the scenario asks for them.
    observed: Option<Observed>,
}

/// A run that is ready to start, and who tells that its caller leaves.
type Run<'a> = agent_framework_core::Run<'a, dyn Agent>;

impl<'a> Conversation<'a> {
    pub(crate) fn start(scenario: &'a Scenario, mode: Mode, url: &'a str) -> Result<Self, Failure> {
        let log = ToolLog::default();
        let observed = scenario.telemetry.map(Observed::start).transpose()?;
        Ok(Self {
            scenario,
            mode,
            url,
            agent: build(scenario, url, &log, observed.as_ref())?,
            log,
            session: (scenario.agent.history != History::None).then(Session::new),
            requests: Vec::new(),
            turns: Vec::new(),
            observed,
        })
    }

    /// The results. A tool that goes on after its turn has the state of now.
    pub(crate) fn finish(mut self) -> Vec<TurnOutcome> {
        for (turn, tools) in self.turns.iter_mut().zip(self.log.turns()) {
            turn.tools = tools;
        }
        self.turns
    }

    pub(crate) async fn play(&mut self, number: usize, turn: &Turn) -> Result<(), Failure> {
        tell_server(self.url, number).map_err(|error| error.to_string())?;
        if turn.restart {
            self.restart()?;
        }
        let messages = input::messages(turn, &self.requests)?;
        let mut result = TurnOutcome::default();
        let leave_at = match &turn.stop {
            Some(Stop::WhenToolStarts(name)) => Some(name.as_str()),
            _ => None,
        };
        let leaves = self.log.begin_turn(leave_at);
        let agent = Arc::clone(&self.agent);
        let mut run = (*agent).run(messages).options(chat_options(&turn.options)?);
        if let Some(session) = self.session.as_ref().filter(|_| !turn.without_session) {
            run = run.session(session);
        }
        if let Some(observed) = &self.observed {
            run = run.value(observed.telemetry.clone());
        }
        let ended = match turn.mode.unwrap_or(self.mode) {
            Mode::Whole => whole(run, &leaves, &mut result).await,
            Mode::Stream => stream(run, turn.stop.as_ref(), &leaves, &mut result).await?,
        };
        let kept = match ended {
            Ok(Some(answer)) => self.keep(turn, &answer, &mut result)?,
            Ok(None) => Ok(()),
            Err(error) => Err(error),
        };
        result.error = kept.err().as_ref().map(describe);
        result.session = self.session.as_ref().map(to_json).transpose()?;
        result.telemetry = self.observed.as_ref().map(Observed::take).transpose()?;
        self.turns.push(result);
        Ok(())
    }

    /// Nothing stays but the texts that a program saved: the session, and the requests that a person has open.
    fn restart(&mut self) -> Result<(), Failure> {
        let session = self.session.take().as_ref().map(to_text).transpose()?;
        let requests = to_text(&std::mem::take(&mut self.requests))?;
        self.agent = build(self.scenario, self.url, &self.log, self.observed.as_ref())?;
        self.session = session.as_deref().map(from_text).transpose()?;
        self.requests = from_text(&requests)?;
        Ok(())
    }

    fn keep(
        &mut self,
        turn: &Turn,
        answer: &AgentResponse,
        result: &mut TurnOutcome,
    ) -> Result<Outcome<()>, Failure> {
        result.response = Some(to_json(answer)?);
        let contents = answer.messages.iter().flat_map(|message| &message.contents);
        let requests = contents.filter(|content| content.as_approval_request().is_some());
        self.requests.extend(requests.cloned());
        let has_form =
            |options: &serde_json::Map<String, Value>| options.contains_key("response_format");
        if !has_form(&self.scenario.agent.options) && !has_form(&turn.options) {
            return Ok(Ok(()));
        }
        Ok(answer.parse().map(|value| result.structured = value))
    }
}

fn build(
    scenario: &Scenario,
    url: &str,
    log: &ToolLog,
    observed: Option<&Observed>,
) -> Result<Arc<dyn Agent>, Failure> {
    let telemetry = observed.map(|observed| &observed.telemetry);
    match &scenario.workflow {
        Some(spec) => workflow::build(spec, url, log, telemetry),
        None => Ok(Arc::new(agent::build(&scenario.agent, url, log)?)),
    }
}

async fn whole(
    run: Run<'_>,
    leaves: &Notify,
    result: &mut TurnOutcome,
) -> Outcome<Option<AgentResponse>> {
    tokio::select! {
        answer = run.into_future() => answer.map(Some),
        // The run is dropped here: its caller does not wait for it any more.
        () = leaves.notified() => {
            result.stopped = true;
            Ok(None)
        }
    }
}

async fn stream(
    run: Run<'_>,
    stop: Option<&Stop>,
    leaves: &Arc<Notify>,
    result: &mut TurnOutcome,
) -> Result<Outcome<Option<AgentResponse>>, Failure> {
    let mut stream = run.stream();
    let updates = result.updates.insert(Vec::new());
    loop {
        let update = tokio::select! {
            update = stream.next() => update,
            () = leaves.notified() => break,
        };
        match update {
            None => return Ok(stream.finish().await.map(Some)),
            Some(Err(error)) => return Ok(Err(error)),
            Some(Ok(update)) => updates.push(to_json(&update)?),
        }
        if matches!(stop, Some(Stop::AfterUpdates(count)) if *count == updates.len()) {
            break;
        }
    }
    result.stopped = true;
    Ok(stream.close().await.map(|()| None))
}

/// Tells the model server which answers come next. The server closes the connection after its answer.
pub(crate) fn tell_server(url: &str, turn: usize) -> std::io::Result<()> {
    let mut connection = TcpStream::connect(url.trim_start_matches("http://"))?;
    write!(
        connection,
        "POST /versus/turn/{turn} HTTP/1.1\r\ncontent-length: 0\r\n\r\n"
    )?;
    connection.read_to_end(&mut Vec::new()).map(drop)
}

fn to_json(value: &impl Serialize) -> Result<Value, Failure> {
    serde_json::to_value(value).map_err(|error| error.to_string())
}

fn to_text(value: &impl Serialize) -> Result<String, Failure> {
    serde_json::to_string(value).map_err(|error| error.to_string())
}

fn from_text<T: DeserializeOwned>(text: &str) -> Result<T, Failure> {
    serde_json::from_str(text).map_err(|error: serde_json::Error| error.to_string())
}
