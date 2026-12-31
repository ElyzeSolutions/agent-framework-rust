//! What a person can give to an orchestration.

use agent_framework_core::types::Message;
use agent_framework_workflows::{Context, DataTypes, ExecutorBuilder, HandlerResult};

/// Adds handlers for a text, a message and a list of them. All become a list of messages.
pub(crate) fn on_input<S, Y, F, R>(build: ExecutorBuilder, take: F) -> ExecutorBuilder
where
    S: DataTypes,
    Y: DataTypes,
    F: Fn(Vec<Message>, Context<S, Y>) -> R + Clone + Send + Sync + 'static,
    R: Future<Output = HandlerResult> + Send + 'static,
{
    let (text, one, texts) = (take.clone(), take.clone(), take.clone());
    build
        .on(move |input: String, ctx| text(vec![Message::user(input)], ctx))
        .on(move |input: Message, ctx| one(vec![input], ctx))
        .on(take)
        .on(move |input: Vec<String>, ctx| {
            texts(input.into_iter().map(Message::user).collect(), ctx)
        })
}
