//! What a middleware can count on: it sees the complete request, its error stops the run, and the sets have a fixed order.

use std::sync::{Arc, Mutex};

use agent_framework_core::types::{
    ChatResponse, ChatResponseUpdate, Content, Error, ErrorKind, JsonMap, Message, Result,
};
use agent_framework_core::{
    BoxFuture, ChatContext, ChatOptions, ChatRequest, Middleware, MiddlewareFuture, MiddlewareSet,
    Next, Session, Stage, StreamWatch, Tool, ToolCall, ToolContext, ToolError, Values, from_fn,
};
use agent_framework_engine::RunEnd;
use agent_framework_testkit::{
    FakeClient, Inbox, Play, answer, contents, options, partial, results, say, tool,
};
use serde_json::json;

use super::{call, gives};

type Log = Arc<Mutex<Vec<String>>>;

/// Keeps each request as this middleware got it.
fn remembers(seen: &Arc<Mutex<Vec<ChatRequest>>>) -> MiddlewareSet {
    let seen = Arc::clone(seen);
    let look = from_fn(move |context: &mut ChatContext, next| {
        seen.lock().unwrap().push(context.request.clone());
        Box::pin(async move { next.run(context).await })
    });
    MiddlewareSet::new().with_chat(look)
}

/// The place for a policy that must see all that goes out.
#[tokio::test]
async fn the_last_middleware_sees_the_complete_request() {
    for is_streamed in [false, true] {
        let (seen, inbox) = (Arc::default(), Inbox::new());
        inbox.put("m1", Message::user("also this"));
        let changes = from_fn(|context: &mut ChatContext, next| {
            context.request.messages.push(Message::user("added"));
            context.request.options.temperature = Some(0.5);
            Box::pin(async move { next.run(context).await })
        });
        let client = FakeClient::new([answer(vec![call("1", "work")]), say("done")]);
        let given = ChatOptions {
            instructions: Some("Be short.".into()),
            ..options(&[gives("work", "ok")])
        };
        let play = Play::new(&client, given)
            .messages(vec![Message::user("before"), Message::user("hello")])
            .config(|config| config.middleware = MiddlewareSet::new().with_chat(changes))
            .middleware(remembers(&seen))
            .request(|request| {
                request.values = Values::new().with_json("user", "u1");
                request.late_messages = Some(Arc::new(inbox));
            });
        assert!(play.run(is_streamed).await.end.is_ok());
        let sent = client.requests();
        let seen = seen.lock().unwrap();
        assert_eq!((sent.len(), seen.len()), (2, 2));
        for (index, (seen, sent)) in seen.iter().zip(&sent).enumerate() {
            let visible = |request: &ChatRequest| -> Vec<Message> {
                request.messages.visible().cloned().collect()
            };
            assert_eq!(visible(seen), visible(sent));
            assert_eq!(seen.call.index, u32::try_from(index).unwrap() + 1);
            assert_eq!(seen.call.values.all_json()["user"], "u1");
            assert_eq!(seen.options.tools.len(), 1);
            assert_eq!(seen.options.tool_choice, sent.options.tool_choice);
            assert_eq!(seen.options.temperature, Some(0.5));
            assert_eq!(seen.options.instructions, sent.options.instructions);
            assert_eq!(seen.delivery, sent.delivery);
        }
        let texts: Vec<String> = sent[0].messages.visible().map(Message::text).collect();
        assert_eq!(texts, ["before", "hello", "also this", "added"]);
        let kinds = contents(sent[1].messages.visible());
        let kinds: Vec<&str> = kinds.into_iter().map(Content::type_name).collect();
        let work = ["function_call", "function_result"];
        assert_eq!(kinds, [&["text"; 3][..], &work, &["text"]].concat());
    }
}

fn refused() -> Error {
    Error::new(ErrorKind::MiddlewareFailure, "the answer breaks a rule")
}

/// Refuses each answer at its end.
struct RefusesAtEnd;

impl StreamWatch<ChatResponseUpdate, ChatResponse> for RefusesAtEnd {
    fn end(&mut self, _: Result<ChatResponse>) -> BoxFuture<'_, Result<ChatResponse>> {
        Box::pin(std::future::ready(Err(refused())))
    }
}

/// The three ways of a middleware to look at an answer and refuse it.
fn refuses(way: u8) -> impl Middleware<ChatContext> {
    from_fn(move |context: &mut ChatContext, next| {
        Box::pin(async move {
            next.run(context).await?;
            match way {
                0 => {
                    assert!(context.response().await?.is_some());
                    return Err(refused().into());
                }
                1 => context.change_reply(|reply| reply.watch(RefusesAtEnd)),
                _ => context.change_reply(|reply| reply.map_response(|_| Err(refused()))),
            }
            Ok(())
        })
    })
}

#[tokio::test]
async fn a_failure_after_the_answer_stops_the_run_before_any_tool() {
    for (is_streamed, way) in [
        (false, 0),
        (false, 1),
        (false, 2),
        (true, 0),
        (true, 1),
        (true, 2),
    ] {
        let work = gives("work", "ok");
        let client = FakeClient::new([answer(vec![call("1", "work")])]);
        let play = Play::new(&client, options(std::slice::from_ref(&work)));
        let play = play.middleware(MiddlewareSet::new().with_chat(refuses(way)));
        let error = play.run(is_streamed).await.end.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::MiddlewareFailure);
        assert_eq!((client.calls(), work.call_count()), (1, 0));
        assert_eq!(partial(&error).messages, []);
    }
}

fn layer<C: Stage>(log: &Log, name: &'static str) -> impl Middleware<C> + use<C> {
    struct Layer(Log, &'static str);
    impl<C: Stage> Middleware<C> for Layer {
        fn handle<'a>(&'a self, context: &'a mut C, next: Next<'a, C>) -> MiddlewareFuture<'a, C> {
            self.0.lock().unwrap().push(self.1.to_owned());
            Box::pin(async move { next.run(context).await })
        }
    }
    Layer(Arc::clone(log), name)
}

/// The order of Python: the client, the agent, and the run. An agent joins its set and the set of the run into the request.
#[tokio::test]
async fn the_sets_of_a_client_an_agent_and_a_run_join_from_the_outside() {
    for is_streamed in [false, true] {
        let (chat, function) = (Log::default(), Log::default());
        let set = |name| {
            MiddlewareSet::new()
                .with_chat(layer(&chat, name))
                .with_tool(layer(&function, name))
        };
        let client = FakeClient::new([answer(vec![call("1", "work")]), say("done")]);
        let play = Play::new(&client, options(&[gives("work", "ok")]))
            .config(|config| config.middleware = set("client"))
            .middleware(set("agent"))
            .middleware(set("run"));
        assert!(play.run(is_streamed).await.end.is_ok());
        let expected = ["client", "agent", "run"];
        assert_eq!(*function.lock().unwrap(), expected);
        assert_eq!(*chat.lock().unwrap(), [expected, expected].concat());
    }
}

/// Does another thing for each tool.
struct Mixed;

impl Middleware<ToolCall> for Mixed {
    fn handle<'a>(
        &'a self,
        call: &'a mut ToolCall,
        next: Next<'a, ToolCall>,
    ) -> MiddlewareFuture<'a, ToolCall> {
        Box::pin(async move {
            match call.tool().name() {
                "repaired" => {
                    call.arguments.insert("count".to_owned(), json!(3));
                    next.run(call).await
                }
                "ended" => {
                    let end = vec![Content::text("the run ends")];
                    Err(ToolError::EndRun(Some(end)))
                }
                "failed" => Err(ToolError::message("no")),
                "replaced" => {
                    next.run(call).await?;
                    call.output = Some(vec![Content::text("new")]);
                    Ok(())
                }
                _ => next.run(call).await,
            }
        })
    }
}

/// All calls of the batch finish, each one gets its own result, and the results have the order of the calls.
#[tokio::test]
async fn one_batch_can_have_a_repair_an_end_a_failure_and_a_new_result() {
    let counts = |name: &str| {
        let schema = json!({
            "type": "object",
            "properties": {"count": {"type": "integer"}},
            "required": ["count"],
        });
        let run =
            |arguments: JsonMap, _| std::future::ready(format!("count {}", arguments["count"]));
        Tool::with_schema(name, "", schema, run)
    };
    for (is_parallel, is_streamed) in [(true, false), (true, true), (false, false), (false, true)] {
        let tools = [
            counts("repaired"),
            gives("ended", "never"),
            gives("failed", "never"),
            gives("replaced", "old"),
            tool("plain", &[], |_| "plain".to_owned()),
        ];
        let calls = ["repaired", "failed", "replaced", "plain", "ended"];
        let calls = calls.iter().map(|name| {
            if *name == "repaired" {
                Content::function_call(*name, *name, r#"{"count": "three"}"#)
            } else {
                call(name, name)
            }
        });
        let client = FakeClient::new([answer(calls.collect())]);
        let play = Play::new(&client, options(&tools))
            .config(|config| config.is_parallel = is_parallel)
            .middleware(MiddlewareSet::new().with_tool(Mixed));
        let played = play.run(is_streamed).await;
        let expected = [
            ("repaired", "count 3"),
            ("failed", "Error: Function failed."),
            ("replaced", "new"),
            ("plain", "plain"),
            ("ended", "the run ends"),
        ];
        assert_eq!(results(&played.response().messages), expected);
        assert_eq!(played.end.unwrap().end, RunEnd::EndedByTool);
        assert_eq!(client.calls(), 1);
        let counts = tools.each_ref().map(Tool::call_count);
        assert_eq!(counts, [1, 0, 0, 1, 1]);
    }
}

/// A tool that waits for the others can see that one of them ended the run. So it leaves out work that nobody will use.
#[tokio::test]
async fn a_later_tool_sees_that_the_run_ends() {
    for is_ending in [false, true] {
        let seen = Arc::new(Mutex::new(None));
        let log = Arc::clone(&seen);
        let look = move |_: JsonMap, context: ToolContext| {
            *log.lock().unwrap() = Some(context.control.is_ending());
            std::future::ready("seen")
        };
        let look = Tool::with_schema("look", "", json!({"type": "object"}), look).exclusive();
        let ends = from_fn(move |call: &mut ToolCall, next| {
            let ends = is_ending && call.tool().name() == "work";
            Box::pin(async move {
                next.run(call).await?;
                if ends {
                    Err(ToolError::EndRun(None))
                } else {
                    Ok(())
                }
            })
        });
        let client = FakeClient::new([
            answer(vec![call("1", "work"), call("2", "look")]),
            say("done"),
        ]);
        let play = Play::new(&client, options(&[gives("work", "ok"), look]));
        let play = play.middleware(MiddlewareSet::new().with_tool(ends));
        let ended = play.whole().await.unwrap();
        assert_eq!(*seen.lock().unwrap(), Some(is_ending));
        assert_eq!(client.calls(), if is_ending { 1 } else { 2 });
        assert_eq!(
            results(&ended.response.messages),
            [("1", "ok"), ("2", "seen")]
        );
    }
}

#[tokio::test]
async fn an_option_that_middleware_changes_in_place_holds_for_the_next_request() {
    let client = FakeClient::new([answer(vec![call("1", "work")]), say("done")]);
    let change = from_fn(|context: &mut ChatContext, next| {
        if context.request.call.index == 1 {
            context.request.options.temperature = Some(0.5);
        }
        Box::pin(async move { next.run(context).await })
    });
    Play::new(&client, options(&[gives("work", "ok")]))
        .middleware(MiddlewareSet::new().with_chat(change))
        .whole()
        .await
        .unwrap();
    let requests = client.requests();
    assert_eq!(requests[0].options.temperature, Some(0.5));
    assert_eq!(requests[1].options.temperature, Some(0.5));
}

/// A middleware can take a finished result from a store, and that one can have the ids of another call.
#[tokio::test]
async fn a_result_that_ends_the_run_belongs_to_its_own_call() {
    for is_streamed in [false, true] {
        let ends = from_fn(|call: &mut ToolCall, next| {
            Box::pin(async move {
                if call.tool().name() != "first" {
                    return next.run(call).await;
                }
                let mut stored = Content::function_result("B", "answer A");
                stored.as_function_result_mut().unwrap().id = Some("another".to_owned());
                Err(ToolError::EndRun(Some(vec![stored])))
            })
        });
        let client = FakeClient::new([
            answer(vec![call("A", "first"), call("B", "second")]),
            say("done"),
        ]);
        let session = Session::new();
        let play = Play::new(
            &client,
            options(&[gives("first", ""), gives("second", "ok")]),
        )
        .session(&session)
        .middleware(MiddlewareSet::new().with_tool(ends));
        let played = play.run(is_streamed).await;
        assert_eq!(client.calls(), 1);
        let messages = &played.response().messages;
        assert_eq!(results(messages), [("A", "answer A"), ("B", "ok")]);
        let contents = contents(messages);
        let calls = contents.iter().filter_map(|one| one.as_function_call());
        let calls: Vec<_> = calls.map(|call| call.id.clone().unwrap()).collect();
        let ids = contents.iter().filter_map(|one| one.as_function_result());
        let ids: Vec<_> = ids.map(|result| result.id.clone().unwrap()).collect();
        assert_eq!(ids, calls);
        // What the session keeps for the next run says the same.
        let kept = serde_json::to_string(&session).unwrap();
        assert!(!kept.contains("another"), "{kept}");
    }
}

/// A question without an id gets the one of its call, also when nothing else says that it is a question.
#[tokio::test]
async fn a_question_in_the_place_of_a_result_has_an_id() {
    let asks = from_fn(|call: &mut ToolCall, _next| {
        Box::pin(async move {
            let asked = Content::function_call(call.context.call_id.clone(), "work", "{}");
            call.output = Some(vec![Content::approval_request("", asked)]);
            Ok(())
        })
    });
    let client = FakeClient::new([answer(vec![call("A", "work")]), say("done")]);
    let play = Play::new(&client, options(&[gives("work", "ok")]));
    let play = play.middleware(MiddlewareSet::new().with_tool(asks));
    let answer = play.whole().await.unwrap();
    let contents = contents(&answer.response.messages);
    let mut requests = contents.iter().filter_map(|one| one.as_approval_request());
    assert_ne!(requests.next().unwrap().id, "");
}
