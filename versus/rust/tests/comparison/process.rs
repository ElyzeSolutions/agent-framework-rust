//! The runner in a process of its own, as `versus compare` uses it.

use std::process::Command;

use versus::{Program, Runner, Store};
use versus_rust::RustRunner;
use versus_rust::judge::outcome;
use versus_rust::speed::{Framework, Plan, Work, measure, plans, stored_conversation};

use crate::versus;

#[test]
fn a_process_gives_the_same_as_the_runner_inside_of_the_test() {
    let store = Store::new(versus());
    let mut program = Program::start(&mut Command::new(env!("CARGO_BIN_EXE_versus-rust"))).unwrap();
    // A plain run, a restart with a decision, and a caller who leaves.
    for name in [
        "basics/one_tool",
        "approvals/text_and_two_calls_over_a_restart",
        "stop/while_a_tool_runs",
    ] {
        let scenarios = store.scenarios(name).unwrap();
        let scenario = scenarios.iter().find(|one| one.name == name).unwrap();
        for mode in &scenario.scenario.modes {
            let play = |runner: &mut dyn Runner| outcome(runner, scenario, *mode).unwrap();
            assert_eq!(play(&mut program), play(&mut RustRunner), "{name}");
        }
    }
}

#[test]
fn a_question_that_nobody_can_answer_gets_a_reason() {
    let store = Store::new(versus());
    let mut program = Program::start(&mut Command::new(env!("CARGO_BIN_EXE_versus-rust"))).unwrap();
    let mut scenario = store.scenarios("basics/one_tool").unwrap().remove(0);
    scenario.json = serde_json::json!({"why": 1});
    let mode = scenario.scenario.modes[0];
    let error = program.run(&scenario, mode, "http://127.0.0.1:1");
    assert!(error.unwrap_err().to_string().contains("invalid type"));
}

#[test]
fn each_plan_of_the_measurement_works() {
    let program = Framework::of(env!("CARGO_BIN_EXE_versus-rust").into());
    for plan in plans() {
        let short = Plan {
            work: match plan.work {
                Work::Same(_) => Work::Same(stored_conversation(40)),
                other => other,
            },
            at_once: plan.at_once.min(3),
            warm_up: 1,
            most_runs: 3,
            seconds: 20.0,
            ..plan
        };
        let end = measure(&program, &short).unwrap();
        assert_eq!(end.used.runs, 3, "{}", short.name);
        let planned = short.answers.len();
        assert!(
            end.requests + 0.01 > f64::from(u32::try_from(planned).unwrap()),
            "{}",
            short.name
        );
    }
}

#[test]
fn a_program_that_fails_is_no_measurement() {
    let program = Framework::of("/bin/cat".into());
    assert!(measure(&program, &plans()[0]).is_err());
}
