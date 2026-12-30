//! The chain of middleware.

use std::sync::Arc;

use agent_framework_core::types::{ChatResponse, Error, ErrorKind, Message};
use agent_framework_core::{
    ChatContext, ChatOptions, ChatRequest, ChatStream, Endpoint, Halt, Middleware,
    MiddlewareFuture, Next, from_fn,
};

/// Answers with the texts of all messages that reach it.
struct Echo;

impl Endpoint<ChatContext> for Echo {
    fn call<'a>(&'a self, context: &'a mut ChatContext) -> MiddlewareFuture<'a, ChatContext> {
        Box::pin(async move {
            let texts: Vec<_> = context
                .request
                .messages
                .visible()
                .map(Message::text)
                .collect();
            let answer = ChatResponse::new(vec![Message::assistant(texts.join("|"))]);
            context.reply = Some(ChatStream::from_response(answer));
            Ok(())
        })
    }
}

fn add(text: &'static str) -> Arc<dyn Middleware<ChatContext>> {
    Arc::new(from_fn(move |context: &mut ChatContext, next| {
        Box::pin(async move {
            context.request.messages.push(Message::user(text));
            next.run(context).await
        })
    }))
}

async fn run(chain: Vec<Arc<dyn Middleware<ChatContext>>>) -> (Result<(), Halt>, ChatContext) {
    let mut context = ChatContext::new(ChatRequest::new(
        vec![Message::user("start")],
        ChatOptions::default(),
    ));
    let end = Next::new(&chain, &Echo).run(&mut context).await;
    (end, context)
}

async fn text_of(mut context: ChatContext) -> String {
    context.response().await.unwrap().unwrap().text()
}

#[tokio::test]
async fn the_first_middleware_is_the_outermost_one() {
    let (end, context) = run(vec![add("one"), add("two")]).await;
    assert!(end.is_ok());
    assert_eq!(text_of(context).await, "start|one|two");
}

#[tokio::test]
async fn a_middleware_can_answer_without_the_model() {
    let short = from_fn(|context: &mut ChatContext, _next| {
        Box::pin(async move {
            context.reply = Some(ChatStream::from_response(ChatResponse::new(vec![
                Message::assistant("cached"),
            ])));
            Err(Halt::Stop)
        })
    });
    let after = from_fn(|context: &mut ChatContext, next| {
        Box::pin(async move {
            next.run(context).await?;
            context.reply = None;
            Ok(())
        })
    });
    let (end, context) = run(vec![Arc::new(after), Arc::new(short), add("never")]).await;
    assert!(matches!(end, Err(Halt::Stop)));
    assert_eq!(text_of(context).await, "cached");
}

#[tokio::test]
async fn a_middleware_can_try_again() {
    let twice = from_fn(|context: &mut ChatContext, next| {
        Box::pin(async move {
            next.run(context).await?;
            next.run(context).await
        })
    });
    let (_, context) = run(vec![Arc::new(twice), add("again")]).await;
    assert_eq!(text_of(context).await, "start|again|again");
}

#[tokio::test]
async fn an_error_of_a_middleware_reaches_the_caller_with_its_kind() {
    let refuse = from_fn(|_: &mut ChatContext, _next| {
        Box::pin(async { Err(Error::new(ErrorKind::MiddlewareFailure, "too expensive").into()) })
    });
    let (end, _) = run(vec![add("one"), Arc::new(refuse)]).await;
    let Err(Halt::Fail(error)) = end else {
        panic!("the call went on")
    };
    assert_eq!(error.kind(), ErrorKind::MiddlewareFailure);
}
