//! Runs of the memory provider.

use agent_framework_core::{ContextProvider, Session, Turn};
use agent_framework_redis::{RedisContext, RedisContextBuilder};
use agent_framework_types::{AgentResponse, Message, Result};

use crate::support::Fake;

pub fn memory(fake: &Fake) -> RedisContextBuilder {
    RedisContext::builder(fake.connection())
        .id("ctx")
        .user_id("user-1")
}

fn turn(session: &str, input: Vec<Message>) -> Turn {
    let mut turn = Turn::default();
    turn.session = Session::with_id(session);
    turn.input = input;
    turn
}

/// The start of a run with this question. The result is what the provider added.
pub async fn ask(provider: &RedisContext, question: &str) -> Result<Vec<Message>> {
    let mut turn = turn("s1", vec![Message::user(question)]);
    provider.before_run(&mut turn).await?;
    let context = turn.take_context();
    assert!(context.iter().all(|(id, _)| **id == *provider.id()));
    let messages = context.into_iter().flat_map(|(_, messages)| messages);
    Ok(messages.collect())
}

/// The end of a run in this session.
pub async fn finish_in(
    provider: &RedisContext,
    session: &str,
    input: Vec<Message>,
    answer: Vec<Message>,
) -> Result<()> {
    let turn = turn(session, input).finish(AgentResponse::new(answer));
    provider.after_run(&turn).await
}

pub async fn finish(
    provider: &RedisContext,
    input: Vec<Message>,
    answer: Vec<Message>,
) -> Result<()> {
    finish_in(provider, "session-1", input, answer).await
}

/// Remembers these texts of the user.
pub async fn remember(provider: &RedisContext, texts: &[&str]) {
    let input = texts.iter().map(|text| Message::user(*text)).collect();
    finish(provider, input, Vec::new()).await.unwrap();
}
