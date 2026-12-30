//! A framework that goes on after the caller left does not pass.

use std::thread::{JoinHandle, sleep, spawn};
use std::time::Duration;

use serde_json::{Value, from_value, json, to_value};
use versus::{
    LoadedScenario, Mode, Outcome, Result, Runner, Scenario, TurnOutcome, differences, normalize,
    play,
};

use crate::{client, store};

/// Plays the saved result, but its tool ends its work and the loop sends the next request.
struct DoesNotStop {
    saved: Value,
    background: Option<JoinHandle<()>>,
}

impl Runner for DoesNotStop {
    fn run(&mut self, scenario: &LoadedScenario, _: Mode, url: &str) -> Result<Vec<TurnOutcome>> {
        let mut outcome: Outcome = from_value(self.saved.clone()).unwrap();
        for (number, turn) in outcome.turns.iter_mut().enumerate() {
            client::begin_turn(url, number);
            let request = turn.requests.remove(0);
            let send = move |url: &str| {
                client::read(client::send(
                    url,
                    &request.path,
                    &request.headers,
                    &request.body,
                ))
            };
            send(url);
            if number == 0 {
                let tool = scenario.scenario.agent.tools[0].result.as_ref().unwrap();
                let (work, url) = (Duration::from_millis(tool.delay_ms), url.to_owned());
                self.background = Some(spawn(move || {
                    sleep(work);
                    send(&url);
                }));
            }
        }
        assert!(self.background.as_ref().unwrap().is_finished());
        outcome.turns[0].tools[0]["outcome"] = json!("returned");
        Ok(outcome.turns)
    }
}

#[test]
fn a_tool_and_a_run_that_go_on_are_visible() {
    let store = store();
    let name = "stop/while_a_tool_runs";
    let scenario = store.scenarios(name).unwrap().remove(0);
    for (mode, saved) in store.expected(name).unwrap() {
        let mut runner = DoesNotStop {
            saved: saved.clone(),
            background: None,
        };
        let outcome = play(&mut runner, &scenario, Mode::Whole).unwrap();
        let found = differences(&saved, &normalize(&to_value(outcome).unwrap()));
        let paths: Vec<&str> = found.iter().map(|found| found.path.as_str()).collect();
        let places = [
            ".problems",
            ".turns[0].tools[0].outcome",
            ".turns[1].requests[1]",
        ];
        assert_eq!(paths, places, "{mode}");
    }
}

#[test]
fn a_stop_scenario_leaves_time_to_see_a_tool_that_goes_on() {
    let check = |tool: u64, next: u64| {
        let scenario = json!({
            "why": "a test",
            "agent": {"tools": [{"name": "work", "result": {"value": 1, "delay_ms": tool}}]},
            "turns": [
                {
                    "input": "Work.",
                    "stop": {"when_tool_starts": "work"},
                    "model": [{"items": [{"call": {"name": "work"}}]}],
                },
                {"input": "Stop.", "model": [{"items": [{"text": "Yes."}], "delay_ms": next}]},
            ],
        });
        from_value::<Scenario>(scenario).unwrap().check()
    };
    assert_eq!(check(100, 600), Ok(()));
    let reason = "turn 0: a tool that goes on after \"when_tool_starts\" stays hidden. The tool needs a \"delay_ms\", and \
                  the model needs more than twice this time in the next turn";
    assert_eq!(check(5000, 0), Err(reason.to_owned()));
    assert_eq!(check(0, 600), Err(reason.to_owned()));
}
