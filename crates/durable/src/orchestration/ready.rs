//! A run with decisions as an orchestration that is ready to use. Its client is
//! [`RemoteAgent::start_decided`](crate::RemoteAgent::start_decided).

use agent_framework_core::ChatOptions;
use agent_framework_core::types::Result;
use durabletask::rollover::ContinueAsNew;
use durabletask::task_registry::Orchestration;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::agent::{OrchestratedAgent, now};
use super::decided::{DecidedEnd, DecidedRun, Decisions, Round, follow};
use crate::invalid;
use crate::names::AgentSessionId;
use crate::request::DurableRunRequest;
use crate::session::DurableSession;
use crate::worker::Tasks;

/// The name in the scheduler.
pub(crate) const NAME: &str = "dafx-decided-run";
/// The version of the code below. A change in the order of its steps needs a new version, and the old code stays beside it.
pub(crate) const VERSION: &str = "1";

/// After this many turns the run goes on with an empty history.
const ROUNDS: u64 = 50;

/// The input of the orchestration.
#[derive(Serialize, Deserialize)]
pub(crate) struct Start {
    /// The address of the conversation.
    pub(crate) session: String,
    /// The next request for the agent.
    pub(crate) request: Value,
    #[serde(default)]
    pub(crate) decisions: Decisions,
    /// How many turns came before.
    #[serde(default)]
    pub(crate) rounds: u64,
}

/// Teaches a worker the runs of [`RemoteAgent::start_decided`](crate::RemoteAgent::start_decided). One time is enough for all agents.
///
/// # Errors
///
/// The worker knows them already.
pub fn register_decided_runs(tasks: &mut Tasks) -> Result<()> {
    tasks.orchestration(NAME, VERSION, [], run)
}

fn run(context: &mut Orchestration<'_, '_>, input: Value) -> anyhow::Result<Value> {
    let start = Start::deserialize(input)
        .map_err(|_| invalid("The input of the run with decisions cannot be read."))?;
    let address = AgentSessionId::parse(&start.session, None, None)
        .map_err(|_| invalid("The address of the conversation cannot be read."))?;
    let request = DurableRunRequest::from_json(start.request)
        .map_err(|_| invalid("The request for the durable agent cannot be read."))?;
    let agent = OrchestratedAgent::new(address.name.as_str())?;
    let session = DurableSession::at(&address);
    let instance = context.context.instance_id.to_owned();
    let mut request = DurableRunRequest {
        orchestration_id: Some(instance.clone()),
        ..request
    };
    let mut rounds = start.rounds;
    loop {
        let decided = match agent.round(context, &mut request, &session, start.decisions)? {
            Round::End(run) => return Ok(write(&run)?),
            Round::Next(decided) => decided,
        };
        rounds = rounds.saturating_add(1);
        // The ids of the SDK can come again after the history is empty, and an id that comes again gets an old answer.
        let id = format!("{instance}-{rounds}");
        let next = DurableRunRequest::compose(&[decided], ChatOptions::default(), id)?;
        let next = DurableRunRequest {
            created_at: Some(now(context)?),
            orchestration_id: Some(instance.clone()),
            ..next
        };
        request = follow(request, next);
        if rounds.is_multiple_of(ROUNDS) {
            let input = json!(Start {
                session: start.session,
                request: request.to_json()?,
                decisions: start.decisions,
                rounds,
            });
            context.context.continue_as_new(ContinueAsNew {
                input: Some(input),
                keep_events: true,
                new_version: None,
            })?;
            return Ok(Value::Null);
        }
    }
}

/// The end of a run, as the scheduler keeps it.
#[derive(Serialize, Deserialize)]
struct Ended {
    end: DecidedEnd,
    answer: Value,
}

fn write(run: &DecidedRun) -> Result<Value> {
    Ok(json!(Ended {
        end: run.end,
        answer: run.answer.to_json()?,
    }))
}

/// Reads the result of the orchestration.
pub(crate) fn read(output: Option<Value>) -> Result<DecidedRun> {
    let ended = Ended::deserialize(output.unwrap_or_default())
        .map_err(|_| invalid("The end of the run with decisions cannot be read."))?;
    Ok(DecidedRun {
        end: ended.end,
        answer: super::agent::read(ended.answer)?,
    })
}
