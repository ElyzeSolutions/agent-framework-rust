//! Plays one scenario: starts the model server, runs the framework and joins both views.

use serde_json::Value;

use crate::answer::Answer;
use crate::model::{ModelServer, Script};
use crate::outcome::Outcome;
use crate::runner::Runner;
use crate::scenario::Mode;
use crate::store::LoadedScenario;
use crate::{Error, Result, wire};

/// Plays the scenario in one mode.
///
/// # Errors
///
/// Fails when the server or the runner does not work, or when `must_fail` does not fit the result.
pub fn play(runner: &mut dyn Runner, loaded: &LoadedScenario, mode: Mode) -> Result<Outcome> {
    let scenario = &loaded.scenario;
    let server = ModelServer::start(Script::of(scenario))?;
    let mut turns = runner.run(loaded, mode, &server.url())?;
    for telemetry in turns.iter_mut().filter_map(|turn| turn.telemetry.as_mut()) {
        server.hide_address(telemetry);
    }
    for (turn, calls) in turns.iter_mut().zip(server.mcp_calls()) {
        turn.mcp = calls;
    }
    let (requests, mut problems) = server.finish();
    for (index, (turn, planned)) in turns.iter().zip(&scenario.turns).enumerate() {
        let kind = turn.error.as_ref().map(|error| error.kind.as_str());
        if kind != planned.must_fail.as_deref() {
            let text = turn.error.as_ref().map_or("", |error| error.text.as_str());
            problems.push(format!(
                "turn {index}: must_fail is {:?}, the error is {kind:?} {text}",
                planned.must_fail
            ));
        }
    }
    if turns.len() != scenario.turns.len() {
        let reason = format!(
            "the runner played {} of {} turns",
            turns.len(),
            scenario.turns.len()
        );
        return Err(Error::Scenario {
            name: loaded.name.clone(),
            reason,
        });
    }
    for (turn, requests) in turns.iter_mut().zip(requests) {
        turn.requests = requests;
    }
    Ok(Outcome { turns, problems })
}

/// All events and bodies that the server generates for the answers of a scenario, for a check with the real client.
///
/// A recorded answer is not in the list. It is older than the types of the client, which now require more fields.
#[must_use]
pub fn sent_events(loaded: &LoadedScenario) -> Vec<Value> {
    let request = serde_json::json!({"model": "test-model"});
    let generated = |answer: &&Answer| answer.raw.is_none();
    let answers = loaded
        .scenario
        .turns
        .iter()
        .flat_map(|turn| &turn.model)
        .filter(generated);
    let mut sent = Vec::new();
    for (number, answer) in answers.enumerate() {
        let (status, body) = wire::whole(answer, number, &request);
        if status == 200 {
            sent.push(serde_json::json!({"response": body}));
        }
        let events = wire::stream(answer, number, &request).unwrap_or_default();
        sent.extend(
            events
                .into_iter()
                .map(|event| serde_json::json!({"event": event})),
        );
    }
    sent
}
