//! An agent around another one that hides something of it.

use crate::compare::complete;

const TRAIT: &str = "pub trait Agent {
    fn info(&self) -> u8;
    fn respond(&self) -> u8;
    fn keeps_state(&self) -> bool {
        false
    }
}
";

/// The exit code and the problems of a crate with this source.
fn check(source: &str) -> (i32, String) {
    let ours = complete();
    ours.write("crates/core/src/agent/mod.rs", TRAIT);
    ours.write("crates/a/src/deep/part.rs", source);
    let (code, output, errors) = ours.parity(&["check"]);
    (code, format!("{output}{errors}"))
}

/// An agent with these fields and functions.
fn agent(kind: &str, functions: &str) -> String {
    format!("{kind}\nimpl Agent for Outer {{\n{functions}\n}}\n")
}

const OWN: &str = "fn info(&self) -> u8 { 1 }\nfn respond(&self) -> u8 { 2 }";

#[track_caller]
fn assert_wrong(source: &str) {
    let (code, problems) = check(source);
    let expected =
        "crates/a/src/deep/part.rs: `Outer` wraps an agent and does not pass on `keeps_state`";
    assert!(problems.contains(expected), "{source}\n{problems}");
    assert_eq!(code, 1);
}

#[track_caller]
fn assert_right(source: &str) {
    let (code, problems) = check(source);
    assert_eq!(code, 0, "{source}\n{problems}");
}

#[test]
fn a_wrapper_that_forgets_a_function_is_found() {
    for kind in [
        "struct Outer { next: Arc<dyn Agent> }",
        "struct Outer(Box<dyn core::Agent>);",
        "struct Outer<A: Agent>(A);",
        "struct Outer(Arc<Parts>);\nstruct Parts { agents: Vec<Arc<dyn Agent>> }",
    ] {
        assert_wrong(&agent(kind, OWN));
    }
    let bound = format!("struct Outer<A>(A);\nimpl<A: Agent> Agent for Outer<A> {{ {OWN} }}");
    assert_wrong(&bound);
    assert_wrong(&format!("mod inner {{ {bound} }}"));
}

/// The type of the inner agent says nothing here.
#[test]
fn a_function_that_calls_its_twin_makes_a_wrapper() {
    let functions = "fn info(&self) -> u8 { self.next.info() }\nfn respond(&self) -> u8 { 2 }";
    assert_wrong(&agent("struct Outer { next: Other }", functions));
}

#[test]
fn a_wrapper_with_all_functions_is_right() {
    let all = format!("{OWN}\nfn keeps_state(&self) -> bool {{ self.0.keeps_state() }}");
    assert_right(&agent("struct Outer(Arc<dyn Agent>);", &all));
}

/// Its tools and providers have this function too.
#[test]
fn an_agent_that_asks_its_parts_for_their_memories_is_no_wrapper() {
    let functions = format!("{OWN}\nfn state_ids(&self) -> u8 {{ self.tools.state_ids() }}");
    assert_right(&agent("struct Outer { tools: Tools }", &functions));
}

#[test]
fn an_agent_of_its_own_keeps_the_defaults() {
    assert_right(&agent("struct Outer { client: Client }", OWN));
}

/// Each agent asks its tools and its providers for their memories. That is no agent inside.
#[test]
fn an_agent_that_asks_its_providers_is_no_wrapper() {
    let functions = format!("{OWN}\nfn state_ids(&self) -> u8 {{ self.providers.state_ids() }}");
    assert_right(&agent("struct Outer { providers: Providers }", &functions));
}
