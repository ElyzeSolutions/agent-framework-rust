//! A loop around an agent.

mod answers;
mod approvals;
mod background;
mod budget;
mod deadline;
mod fresh;
mod judge;
mod metering;
mod progress;
mod ready;
mod reasons;
mod rounds;
mod settings;
mod streams;
mod turn_end;

use std::sync::{Arc, Mutex};

use agent_framework_core::types::Message;
use agent_framework_core::{IntoMessages, MiddlewareSet};
use agent_framework_harness::looping::{AgentLoop, LoopRound};
use agent_framework_testkit::{AgentPlayed, FakeClient};

use super::talk::Talk;

/// The word of an agent that is done.
const COMPLETE: &str = "<promise>COMPLETE</promise>";

/// What callbacks saw, in order. All copies are the same list.
struct Seen<T>(Arc<Mutex<Vec<T>>>);

impl<T> Default for Seen<T> {
    fn default() -> Self {
        Self(Arc::default())
    }
}

impl<T> Clone for Seen<T> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<T: Clone> Seen<T> {
    fn add(&self, value: T) {
        self.0.lock().unwrap().push(value);
    }

    fn all(&self) -> Vec<T> {
        self.0.lock().unwrap().clone()
    }
}

/// Another round after each round, until a limit ends the loop.
fn always(_: &LoopRound) -> bool {
    true
}

/// Goes on until the agent says its word.
fn is_open(round: &LoopRound) -> bool {
    !round.answer.text().contains(COMPLETE)
}

/// An agent with this loop, and a model with these answers.
fn looping(agent_loop: AgentLoop, texts: &[&str]) -> Talk {
    let talk = Talk::build(|agent| agent.middleware(MiddlewareSet::new().with_agent(agent_loop)));
    for text in texts {
        talk.says(text);
    }
    talk
}

/// One run without a session.
async fn alone(talk: &Talk, input: impl IntoMessages) -> AgentPlayed {
    talk.run_with(input, |request| request.session = None).await
}

/// The same when the answer does not matter.
async fn goes(talk: &Talk, input: impl IntoMessages) {
    let _ = alone(talk, input).await.response();
}

/// The texts of one request to a model.
fn asked(client: &FakeClient, request: usize) -> Vec<String> {
    let requests = client.requests();
    let entries = requests[request].messages.entries().iter();
    entries.map(|entry| entry.message.text()).collect()
}

/// True when one of the texts has this part.
fn has(texts: &[String], part: &str) -> bool {
    texts.iter().any(|text| text.contains(part))
}

fn texts(messages: &[Message]) -> Vec<String> {
    messages.iter().map(Message::text).collect()
}
