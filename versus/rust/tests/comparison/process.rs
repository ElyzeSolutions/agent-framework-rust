//! The runner in a process of its own, as `versus compare` uses it.

use std::process::Command;

use versus::{Mode, Program, Runner, Store};
use versus_rust::RustRunner;
use versus_rust::judge::outcome;
use versus_rust::speed::{long_conversation, measure};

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
fn a_long_conversation_ends_in_both_modes() {
    let scenario = long_conversation(3);
    for mode in [Mode::Whole, Mode::Stream] {
        let mut program = Command::new(env!("CARGO_BIN_EXE_versus-rust"));
        let used = measure(program.arg("talk"), &scenario, mode).unwrap();
        assert!(used.seconds > 0.0);
    }
    let mut broken = Command::new(env!("CARGO_BIN_EXE_versus-rust"));
    assert!(measure(broken.arg("nothing"), &scenario, Mode::Whole).is_err());
}
