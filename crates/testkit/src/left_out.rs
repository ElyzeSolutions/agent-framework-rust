//! A check for each agent whose model and tools run in another place.

use agent_framework_core::{
    Agent, AgentContext, AgentExt as _, ChatContext, GateAnswer, MiddlewareSet, Session, ToolCall,
    ToolGate, from_fn,
};

use crate::{Logs, in_time};

/// A part of the warning that no other line has.
const WARNING: &str = "this middleware of the run does not see the calls";
const QUESTION: &str = "a private question";

struct Passes;

impl ToolGate for Passes {
    fn check(&self, _: &ToolCall) -> GateAnswer {
        GateAnswer::Pass
    }
}

/// Middleware of each kind that changes nothing.
#[must_use]
pub fn middleware_of_all_kinds() -> MiddlewareSet {
    MiddlewareSet::new()
        .with_agent(from_fn(|context: &mut AgentContext, next| {
            Box::pin(async move { next.run(context).await })
        }))
        .with_chat(from_fn(|context: &mut ChatContext, next| {
            Box::pin(async move { next.run(context).await })
        }))
        .with_tool(from_fn(|call: &mut ToolCall, next| {
            Box::pin(async move { next.run(call).await })
        }))
        .with_gate(Passes)
}

/// The warnings of agents that left middleware out.
#[must_use]
pub fn left_out_warnings(logs: &Logs) -> Vec<String> {
    let mut warnings = logs.warnings();
    warnings.retain(|text| text.contains(WARNING));
    warnings
}

/// Checks that an agent goes on without the middleware that has no place in it, and writes one warning for each run: which agent, and which
/// kinds of middleware. The agent must be ready for two runs in this session.
///
/// # Panics
///
/// A run fails, or the warning is not right.
#[expect(clippy::expect_used, clippy::panic, reason = "only tests call this")]
pub async fn check_left_out(agent: &impl Agent, session: &Session) {
    assert!(!agent.runs_middleware());
    let all = middleware_of_all_kinds();
    let only_agent = MiddlewareSet {
        agent: all.agent.clone(),
        ..MiddlewareSet::default()
    };
    let logs = Logs::start();
    let run = agent.run(QUESTION).session(session).middleware(only_agent);
    in_time(run).await.expect("a run with agent middleware");
    assert_eq!(left_out_warnings(&logs), [""; 0]);
    let run = agent.run(QUESTION).session(session).middleware(all);
    in_time(run).await.expect("a run with all middleware");
    let warnings = left_out_warnings(&logs);
    let [warning] = &warnings[..] else {
        panic!("not one warning: {warnings:?}");
    };
    let kinds = "chat middleware, tool middleware, tool gate";
    for expected in [&*agent.info().id, kinds] {
        assert!(warning.contains(expected), "no `{expected}`: {warning}");
    }
    assert!(!warning.contains(QUESTION), "{warning}");
}
