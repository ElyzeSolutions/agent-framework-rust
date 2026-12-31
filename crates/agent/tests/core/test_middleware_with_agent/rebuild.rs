//! Middleware that changes between two runs: with a new agent, or for one run.

use std::sync::{Arc, Mutex};

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{Message, Role};
use agent_framework_core::{
    AgentContext, AgentExt, Delivery, HistoryStore, Middleware, MiddlewareSet, Session, ToolCall,
    from_fn,
};
use agent_framework_testkit::{FakeClient, answer, in_time, results, say, tool, update};
use futures_util::StreamExt;

use super::{Log, nested, trace};

async fn run(agent: &ChatAgent, middleware: MiddlewareSet, is_streamed: bool) {
    let run = agent.run("Test message").middleware(middleware);
    if is_streamed {
        in_time(run.stream().finish()).await.unwrap();
    } else {
        in_time(run).await.unwrap();
    }
}

fn set(names: &[&'static str], log: &Log) -> MiddlewareSet {
    let names = names.iter();
    names.fold(MiddlewareSet::new(), |set, name| {
        set.with_agent(trace(name, log))
    })
}

mod test_middleware_dynamic_rebuild {
    use super::*;

    async fn rebuild(steps: &[&[&'static str]], is_streamed: bool) {
        let log = Log::default();
        let mut agent = ChatAgent::builder(FakeClient::default()).build().unwrap();
        for names in steps {
            let next = agent.to_builder().replace_middleware(set(names, &log));
            agent = next.build().unwrap();
            run(&agent, MiddlewareSet::new(), is_streamed).await;
            assert_eq!(log.take(), nested(names));
        }
    }

    #[tokio::test]
    async fn test_middleware_dynamic_rebuild_non_streaming() {
        let steps: [&[&str]; 4] = [
            &["middleware1"],
            &["middleware1", "middleware2"],
            &["middleware2"],
            &[],
        ];
        rebuild(&steps, false).await;
    }

    #[tokio::test]
    async fn test_middleware_dynamic_rebuild_streaming() {
        rebuild(&[&["stream_middleware1"], &["stream_middleware2"]], true).await;
    }

    #[tokio::test]
    async fn test_middleware_order_change_detection() {
        rebuild(&[&["first", "second"], &["second", "first"]], false).await;
    }
}

mod test_run_level_middleware {
    use super::*;

    #[tokio::test]
    async fn test_run_level_middleware_isolation() {
        let log = Log::default();
        let agent = ChatAgent::builder(FakeClient::default()).build().unwrap();
        let steps: [&[&str]; 4] = [&["run1"], &["run2"], &[], &["run1", "run2"]];
        for names in steps {
            run(&agent, set(names, &log), false).await;
            assert_eq!(log.take(), nested(names));
        }
    }

    #[derive(Clone, PartialEq, Debug)]
    struct Mark(&'static str);

    #[tokio::test]
    async fn test_agent_plus_run_middleware_execution_order() {
        let log = Log::default();
        let write = from_fn(|context: &mut AgentContext, next| {
            context.metadata.typed_mut().insert(Mark("agent_value"));
            Box::pin(async move { next.run(context).await })
        });
        let read = from_fn(|context: &mut AgentContext, next| {
            assert_eq!(context.metadata.get(), Some(&Mark("agent_value")));
            Box::pin(async move { next.run(context).await })
        });
        let agent = ChatAgent::builder(FakeClient::default());
        let agent = agent.middleware(set(&["agent"], &log).with_agent(write));
        let of_run = set(&["run"], &log).with_agent(read);
        run(&agent.build().unwrap(), of_run, false).await;
        assert_eq!(log.take(), nested(&["agent", "run"]));
    }

    #[tokio::test]
    async fn test_run_level_middleware_non_streaming() {
        let log = Log::default();
        let agent = ChatAgent::builder(FakeClient::new([say("test response")]));
        let agent = agent.build().unwrap();
        let run = agent.run("Test").middleware(set(&["run_nonstream"], &log));
        let answer = in_time(run).await.unwrap();
        assert_eq!(answer.messages[0].role, Role::ASSISTANT);
        assert_eq!(answer.text(), "test response");
        assert_eq!(log.take(), nested(&["run_nonstream"]));
    }

    #[tokio::test]
    async fn test_run_level_middleware_streaming() {
        let log = Log::default();
        let part = |text: &str| update(vec![text.into()]);
        let client = FakeClient::new([vec![part("Stream"), part(" response")]]);
        let agent = ChatAgent::builder(client).build().unwrap();
        let look = from_fn(|context: &mut AgentContext, next| {
            assert_eq!(context.request.delivery, Delivery::Streamed);
            Box::pin(async move { next.run(context).await })
        });
        let middleware = set(&["run_stream"], &log).with_agent(look);
        let mut stream = agent.run("Test").middleware(middleware).stream();
        let mut texts = Vec::new();
        while let Some(update) = in_time(stream.next()).await {
            texts.push(update.unwrap().text());
        }
        texts.retain(|text| !text.is_empty());
        assert_eq!(texts, ["Stream", " response"]);
        assert_eq!(log.take(), nested(&["run_stream"]));
    }

    /// Writes a mark for the tool middleware inside, or reads it.
    fn mark(writes: bool) -> impl Middleware<ToolCall> {
        from_fn(move |call: &mut ToolCall, next| {
            if writes {
                call.metadata.typed_mut().insert(Mark("processed"));
            } else {
                assert_eq!(call.metadata.get(), Some(&Mark("processed")));
            }
            Box::pin(async move { next.run(call).await })
        })
    }

    #[tokio::test]
    async fn test_agent_and_run_level_both_agent_and_function_middleware() {
        let log = Log::default();
        let copy = log.clone();
        let custom = tool("custom_tool", &["message"], move |values| {
            copy.add("tool_executed");
            format!("Tool response: {}", values["message"].as_str().unwrap())
        });
        let call = agent_framework_core::types::FunctionCall::new(
            "test_call",
            "custom_tool",
            r#"{"message": "test"}"#,
        );
        let client = FakeClient::new([answer(vec![call.into()]), say("Final response")]);
        let of_agent = set(&["agent_agent"], &log)
            .with_tool(trace("agent_tool", &log))
            .with_tool(mark(true));
        let of_run = set(&["run_agent"], &log)
            .with_tool(trace("run_tool", &log))
            .with_tool(mark(false));
        let agent = ChatAgent::builder(client.clone()).tools(custom);
        let agent = agent.middleware(of_agent).build().unwrap();
        let answer = in_time(agent.run("Test message").middleware(of_run)).await;
        let answer = answer.unwrap();
        assert_eq!(client.calls(), 2);
        let mut expected = nested(&["agent_agent", "run_agent", "agent_tool", "run_tool"]);
        expected.insert(4, "tool_executed".to_owned());
        assert_eq!(log.take(), expected);
        let expected = [("test_call", "Tool response: test")];
        assert_eq!(results(&answer.messages), expected);
    }
}

mod test_chat_agent_session_behavior {
    use agent_framework_agent::SessionHistory;

    use super::*;

    async fn saved(session: &Session) -> Vec<String> {
        let messages = SessionHistory::new().load(session).await.unwrap();
        messages.iter().map(Message::text).collect()
    }

    /// With each run, a middleware sees only the new input, and behind it the history of all runs before.
    #[tokio::test]
    async fn test_agent_context_session_behavior_across_multiple_runs() {
        type Seen = (Vec<String>, Vec<String>);
        let states: Arc<Mutex<Vec<Seen>>> = Arc::default();
        let copy = Arc::clone(&states);
        let track = from_fn(move |context: &mut AgentContext, next| {
            let states = Arc::clone(&copy);
            Box::pin(async move {
                let session = context.request.session.clone().unwrap();
                let input = |context: &AgentContext| {
                    let input = context.request.input.iter();
                    input.map(Message::text).collect()
                };
                let state = (input(context), saved(&session).await);
                states.lock().unwrap().push(state);
                next.run(context).await?;
                let state = (input(context), saved(&session).await);
                states.lock().unwrap().push(state);
                Ok(())
            })
        });
        let client = FakeClient::new([say("one"), say("two")]);
        let agent = ChatAgent::builder(client);
        let agent = agent.middleware(MiddlewareSet::new().with_agent(track));
        let agent = agent.build().unwrap();
        let session = Session::new();
        for text in ["first message", "second message"] {
            in_time(agent.run(text).session(&session)).await.unwrap();
        }
        let all = ["first message", "one", "second message", "two"];
        let states = states.lock().unwrap();
        let counts: Vec<_> = states.iter().map(|(_, saved)| saved.len()).collect();
        assert_eq!(counts, [0, 2, 2, 4]);
        for (number, (input, saved)) in states.iter().enumerate() {
            assert_eq!(*input, [all[number / 2 * 2]]);
            assert_eq!(*saved, all[..saved.len()]);
        }
    }
}
