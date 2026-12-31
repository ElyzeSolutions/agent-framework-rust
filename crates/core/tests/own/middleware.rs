//! The chain of middleware.

use std::sync::Arc;

use agent_framework_core::types::{AgentResponse, ChatResponse, Error, ErrorKind, Message};
use agent_framework_core::{
    AgentContext, AgentInfo, AgentStream, ChatContext, ChatOptions, ChatRequest, ChatStream,
    Endpoint, Halt, Middleware, MiddlewareFuture, Next, RunRequest, from_async_fn, from_fn,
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
async fn an_async_function_is_a_middleware() {
    async fn polite(context: &mut ChatContext, next: Next<'_, ChatContext>) -> Result<(), Halt> {
        context.request.messages.push(Message::user("please"));
        next.run(context).await?;
        // The code after the rest of the chain runs too.
        let answer = context.response().await?;
        let text = answer.map_or_else(String::new, |answer| answer.text());
        let answer = ChatResponse::new(vec![Message::assistant(format!("{text}, thanks"))]);
        context.reply = Some(ChatStream::from_response(answer));
        Ok(())
    }
    let (end, context) = run(vec![Arc::new(from_async_fn(polite)), add("two")]).await;
    assert!(end.is_ok());
    assert_eq!(text_of(context).await, "start|please|two, thanks");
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

/// Else the reader would only see that there is no reply.
#[tokio::test]
async fn an_error_that_a_middleware_forgets_still_reaches_the_reader() {
    let error = Error::new(ErrorKind::ChatClient, "broken");
    let mut context = ChatContext::new(ChatRequest::default());
    context.reply = Some(ChatStream::from_error(error.clone()));
    for _ in 0..2 {
        assert!(context.response().await.unwrap_err().is_same(&error));
    }
    let reply = context.reply.take().unwrap();
    assert!(reply.finish().await.unwrap_err().is_same(&error));

    let mut context = AgentContext::new(AgentInfo::default(), RunRequest::new("hello"));
    context.reply = Some(AgentStream::from_error(error.clone()));
    context.response().await.unwrap_err();
    let reply = context.reply.take().unwrap();
    assert!(reply.finish().await.unwrap_err().is_same(&error));
}

/// Without its updates, a reader of the stream would see no text after a middleware looked at the whole answer.
#[tokio::test]
async fn a_reply_that_a_middleware_read_whole_still_has_updates() {
    let (_, mut context) = run(vec![add("one")]).await;
    let answer = context.response().await.unwrap().unwrap();
    let mut reply = context.reply.take().unwrap();
    let mut text = String::new();
    while let Some(update) = reply.next().await {
        text += &update.unwrap().text();
    }
    assert_eq!(text, "start|one");
    assert_eq!(reply.finish().await.unwrap(), answer);

    let request = RunRequest::new("hello");
    let mut context = AgentContext::new(AgentInfo::default(), request);
    assert!(context.response().await.unwrap().is_none());
    let answer = AgentResponse::new(vec![Message::assistant("a"), Message::assistant("b")]);
    context.reply = Some(AgentStream::from_response(answer.clone()));
    context.response().await.unwrap();
    let mut reply = context.reply.take().unwrap();
    assert_eq!(reply.next().await.unwrap().unwrap().text(), "a");
    assert_eq!(reply.next().await.unwrap().unwrap().text(), "b");
    assert!(reply.next().await.is_none());
    assert_eq!(reply.finish().await.unwrap(), answer);
}
