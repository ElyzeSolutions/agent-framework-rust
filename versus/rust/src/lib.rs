//! Plays the scenarios of `versus` with this framework: the real agent, the real client of the OpenAI Responses API, and a session
//! that goes through its text at each restart.
//!
//! [`RustRunner`] runs inside of a test. The program `versus-rust` is the same runner in a process of its own.

mod agent;
mod compaction;
mod conversation;
mod errors;
mod input;
pub mod judge;
mod middleware;
mod options;
pub mod speed;
mod telemetry;
mod tools;
mod workflow;

use std::time::Duration;

use tokio::runtime::Builder;
use tokio::time::timeout;
use versus::{LoadedScenario, Mode, Runner, Scenario, TurnOutcome};

use conversation::Conversation;

/// Why the runner cannot play a scenario. An error of the framework inside of a turn is a part of the turn and not this one.
pub(crate) type Failure = String;

/// The longest time of one scenario in one mode. A run that hangs is a failure and not a comparison without an end.
const TIME_LIMIT: Duration = Duration::from_secs(30);

/// This framework as a runner.
#[derive(Debug, Clone, Copy, Default)]
pub struct RustRunner;

impl Runner for RustRunner {
    fn run(
        &mut self,
        scenario: &LoadedScenario,
        mode: Mode,
        url: &str,
    ) -> versus::Result<Vec<TurnOutcome>> {
        play(&scenario.scenario, mode, url).map_err(|reason| versus::Error::Runner {
            program: "versus-rust".to_owned(),
            reason,
        })
    }
}

/// Plays all turns of a scenario against the model server at `url`.
///
/// # Errors
///
/// The scenario needs a feature that this framework does not have, or the runner itself does not work.
pub fn play(scenario: &Scenario, mode: Mode, url: &str) -> Result<Vec<TurnOutcome>, String> {
    // One runtime for all turns. So a tool that goes on after its caller left can end its work, and the comparison sees it.
    let runtime = Builder::new_current_thread().enable_all().build();
    let runtime = runtime.map_err(|error| error.to_string())?;
    let turns = async {
        let mut conversation = Conversation::start(scenario, mode, url)?;
        for (number, turn) in scenario.turns.iter().enumerate() {
            conversation.play(number, turn).await?;
        }
        Ok(conversation.finish())
    };
    let turns = runtime.block_on(async { timeout(TIME_LIMIT, turns).await });
    turns.map_err(|_| format!("no end after {TIME_LIMIT:?}"))?
}
