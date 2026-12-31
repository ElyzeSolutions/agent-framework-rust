//! A chat middleware can make the request smaller itself. The run keeps what it decided, however the model call ends.

use agent_framework_core::types::{Error, ErrorKind, Message, Role};
use agent_framework_core::{
    ChatContext, ChatStream, Compaction, CompactionStrategy as _, Halt, Middleware,
    MiddlewareFuture, MiddlewareSet, Next, from_fn,
};
use agent_framework_engine::LoopAnswer;
use agent_framework_testkit::{FakeClient, Play, say};

use super::strategies::{SummarizeResults, is_summary, summarize};
use super::{compacts, conversation, direct, two_finished_calls};
use crate::chains::Pass;

/// Makes the request smaller with [`SummarizeResults`], and can answer itself.
struct Compacts {
    is_end: bool,
}

impl Middleware<ChatContext> for Compacts {
    fn handle<'a>(
        &'a self,
        context: &'a mut ChatContext,
        next: Next<'a, ChatContext>,
    ) -> MiddlewareFuture<'a, ChatContext> {
        Box::pin(async move {
            SummarizeResults
                .compact(&mut context.request.messages)
                .await?;
            if self.is_end {
                context.reply = Some(ChatStream::from_response(say("terminated")));
                return Err(Halt::Stop);
            }
            next.run(context).await
        })
    }
}

/// Puts the messages of before back after the call: with a new list, or in the same one.
fn restores(is_in_place: bool) -> impl Middleware<ChatContext> {
    from_fn(move |context: &mut ChatContext, next| {
        Box::pin(async move {
            let original = context.request.messages.clone();
            let end = next.run(context).await;
            if is_in_place {
                *context.request.messages.entries_mut() = original.into_entries();
            } else {
                context.request.messages = original;
            }
            end
        })
    })
}

/// How often the conversation has a summary of tool results.
fn summaries(answer: &LoopAnswer) -> usize {
    let all = conversation(answer).into_iter();
    all.filter(|(text, is_hidden)| is_summary(text) && !is_hidden)
        .count()
}

fn play(client: &FakeClient, middleware: MiddlewareSet) -> Play {
    direct(client)
        .messages(two_finished_calls())
        .config(|config| config.middleware = middleware)
}

/// The message that a middleware puts in the place of the result is hidden. So the result itself is hidden too.
#[tokio::test]
async fn test_chat_middleware_reconciles_recorded_replacement_before_termination_and_restore() {
    for is_in_place in [false, true] {
        let replace = from_fn(|context: &mut ChatContext, next| {
            let messages = &mut context.request.messages;
            for index in 0..messages.len() {
                if messages.entries()[index].message.role == Role::TOOL {
                    messages.replace(index, Message::new(Role::TOOL, vec!["replacement".into()]));
                }
            }
            Box::pin(async move { next.run(context).await })
        });
        let end = from_fn(|context: &mut ChatContext, _| {
            let messages = &mut context.request.messages;
            let summary = Message::user("<summary of earlier conversation>");
            summarize(messages, 0..messages.len() - 1, summary);
            context.reply = Some(ChatStream::from_response(say("terminated")));
            Box::pin(std::future::ready(Ok(())))
        });
        let middleware = MiddlewareSet::new()
            .with_chat(restores(is_in_place))
            .with_chat(replace)
            .with_chat(end);
        let client = FakeClient::default();
        let play = play(&client, middleware).messages(vec![
            Message::user("q1"),
            Message::new(Role::TOOL, vec!["tool output".into()]),
            Message::user("q2"),
        ]);
        let answer = play.whole().await.unwrap();
        assert_eq!(answer.response.text(), "terminated");
        assert_eq!(client.calls(), 0);
        let expected = [
            ("<summary of earlier conversation>".to_owned(), false),
            ("q1".to_owned(), true),
            ("tool output".to_owned(), true),
            ("q2".to_owned(), false),
        ];
        assert_eq!(conversation(&answer), expected);
    }
}

#[tokio::test]
async fn test_chat_middleware_reconciles_compaction_before_downstream() {
    for is_end in [false, true] {
        let client = FakeClient::default();
        let middleware = MiddlewareSet::new().with_chat(Compacts { is_end });
        let answer = play(&client, middleware).whole().await.unwrap();
        assert_eq!(client.calls(), usize::from(!is_end));
        assert_eq!(summaries(&answer), 1);
    }
}

#[tokio::test]
async fn test_chat_middleware_reconciles_compaction_before_termination_and_restore() {
    let client = FakeClient::default();
    let middleware = MiddlewareSet::new()
        .with_chat(restores(false))
        .with_chat(Compacts { is_end: true });
    let answer = play(&client, middleware).whole().await.unwrap();
    assert_eq!((client.calls(), summaries(&answer)), (0, 1));
}

/// A failed run has no conversation to look at. So the first request fails, and a middleware puts the messages back and tries again. The
/// summary of the first request is there, one time.
#[tokio::test]
async fn test_chat_middleware_persists_compaction_summary_when_model_call_fails() {
    let failure = Error::new(ErrorKind::ChatClient, "model call failed");
    let again = from_fn(|context: &mut ChatContext, next| {
        Box::pin(async move {
            let original = context.request.messages.clone();
            assert!(next.run(context).await.is_err());
            context.request.messages = original;
            context.compaction = Compaction::default();
            next.run(context).await
        })
    });
    let client = FakeClient::new([failure]).then(say("done"));
    let middleware = MiddlewareSet::new().with_chat(again).with_chat(Pass);
    let play = play(&client, middleware).config(compacts(SummarizeResults));
    let answer = play.whole().await.unwrap();
    assert_eq!((client.calls(), summaries(&answer)), (2, 1));
}
