//! `LoopAgentTests.cs`

mod conditions;
mod messages;
mod usage;

use agent_framework_core::MiddlewareSet;
use agent_framework_core::types::Message;
use agent_framework_harness::looping::{AgentLoop, Decision, LoopRound};
use agent_framework_testkit::AgentPlayed;

use super::talk::Talk;

/// Goes on one time with this text.
fn once(text: &'static str) -> impl Fn(&LoopRound) -> Decision + Send + Sync {
    move |round| {
        if round.number > 1 {
            return Decision::stop();
        }
        Decision::go_on().with_input(text)
    }
}

/// The agent of the .NET tests sees no notes about the rounds, so they are off here.
fn talk(agent_loop: AgentLoop) -> Talk {
    let middleware = MiddlewareSet::new().with_agent(agent_loop.hide_progress());
    Talk::build(|agent| agent.middleware(middleware))
}

/// The new messages of the last request.
fn last_message(talk: &Talk) -> Message {
    talk.last_request().pop().unwrap()
}

fn texts(played: &AgentPlayed) -> Vec<String> {
    let messages = played.response().messages.iter();
    messages.map(Message::text).collect()
}
