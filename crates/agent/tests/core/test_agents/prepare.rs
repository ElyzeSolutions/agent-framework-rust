//! What the model and the tools get: options, values and the session.

use std::sync::{Arc, Mutex};

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{Content, FunctionCall, JsonMap, Message};
use agent_framework_core::{
    AgentExt, BoxFuture, ChatContext, ChatOptions, ClientInfo, ContextProvider, MiddlewareSet,
    Session, Tool, ToolChoice, ToolContext, Turn, Values, from_fn, types::Result,
};
use agent_framework_testkit::{FakeClient, answer, in_time, say, tool};
use serde_json::{Value, json};

use crate::support::map;

fn choice(choice: Option<ToolChoice>) -> ChatOptions {
    ChatOptions {
        tool_choice: choice,
        ..ChatOptions::default()
    }
}

/// The choice that the model gets.
async fn sent_choice(of_agent: Option<ToolChoice>, of_run: Option<ToolChoice>) -> ToolChoice {
    let client = FakeClient::new([say("ok")]);
    let agent = ChatAgent::builder(client.clone()).tools(tool("f", &[], |_| "ok".to_owned()));
    let agent = agent.options(&choice(of_agent)).build().unwrap();
    let run = agent.run("Hello").options(choice(of_run));
    in_time(run).await.unwrap();
    client.requests()[0].options.tool_choice.clone().unwrap()
}

#[tokio::test]
async fn test_chat_agent_tool_choice_run_level_overrides_agent_level() {
    let sent = sent_choice(Some(ToolChoice::AUTO), Some(ToolChoice::REQUIRED));
    assert_eq!(sent.await, ToolChoice::REQUIRED);
}

#[tokio::test]
async fn test_chat_agent_tool_choice_agent_level_used_when_run_level_not_specified() {
    let sent = sent_choice(Some(ToolChoice::REQUIRED), None);
    assert_eq!(sent.await, ToolChoice::REQUIRED);
}

#[tokio::test]
async fn test_chat_agent_tool_choice_none_at_run_preserves_agent_level() {
    assert_eq!(
        sent_choice(Some(ToolChoice::AUTO), None).await,
        ToolChoice::AUTO
    );
}

#[tokio::test]
async fn test_prepare_session_does_not_mutate_agent_chat_options() {
    let code = || Tool::service(map(json!({"type": "code_interpreter"})));
    let client = FakeClient::default();
    let agent = ChatAgent::builder(client.clone()).tools(code());
    let agent = agent.build().unwrap();
    let session = Session::new();
    in_time(agent.run("Test").session(&session).tool(code()))
        .await
        .unwrap();
    assert_eq!(client.requests()[0].options.tools.len(), 2);
    assert_eq!(agent.options().tools.len(), 1);
}

#[tokio::test]
async fn test_prepare_run_context_handles_function_kwargs() {
    #[derive(Clone)]
    struct ForTheTransport(&'static str);

    let seen: Arc<Mutex<Option<Values>>> = Arc::default();
    let of_tool = Arc::clone(&seen);
    let schema = json!({"type": "object", "properties": {}});
    let look = Tool::with_schema("look", "", schema, move |_: Value, context: ToolContext| {
        *of_tool.lock().unwrap() = Some(context.values);
        std::future::ready("ok")
    });
    let call: Content = FunctionCall::new("c1", "look", "{}").into();
    let client = FakeClient::new([answer(vec![call]), say("ok")]);
    let agent = ChatAgent::builder(client.clone())
        .tools(look)
        .build()
        .unwrap();
    let session = Session::new();
    let options = ChatOptions {
        temperature: Some(0.4),
        ..ChatOptions::default()
    };
    let values = map(json!({"runtime_key": "runtime-value"}));
    let run = agent.run("Hello").session(&session).options(options);
    in_time(
        run.value(ForTheTransport("client-value"))
            .value(values.clone()),
    )
    .await
    .unwrap();

    let request = &client.requests()[0];
    assert_eq!(request.options.temperature, Some(0.4));
    assert!(request.options.extra.is_empty());
    let of_client = &request.call.values;
    assert_eq!(
        of_client.get::<ForTheTransport>().unwrap().0,
        "client-value"
    );
    let of_tool = seen.lock().unwrap().take().unwrap();
    assert_eq!(of_tool.get::<JsonMap>(), Some(&values));
    assert!(of_tool.get::<Session>().is_none());
}

#[tokio::test]
async fn test_agent_tool_without_context_does_not_receive_session() {
    let arguments = Arc::new(Mutex::new(JsonMap::new()));
    let seen = Arc::clone(&arguments);
    let echo = tool("echo_session_info", &["text"], move |values| {
        seen.lock().unwrap().clone_from(values);
        "echo".to_owned()
    });
    let call: Content = FunctionCall::new("1", "echo_session_info", r#"{"text": "hello"}"#).into();
    let client = FakeClient::new([answer(vec![call]), say("done")]);
    let agent = ChatAgent::builder(client).tools(echo).build().unwrap();
    let result = in_time(agent.run("hello").session(&Session::new())).await;
    assert_eq!(result.unwrap().text(), "done");
    assert_eq!(*arguments.lock().unwrap(), map(json!({"text": "hello"})));
}

#[tokio::test]
async fn test_agent_tool_receives_explicit_session_via_function_invocation_context_kwargs() {
    let schema = json!({"type": "object", "properties": {"text": {"type": "string"}}});
    let capture = Tool::with_schema(
        "capture_session_context",
        "",
        schema,
        |_: Value, context: ToolContext| {
            // The tool gets the session itself, and no copy of it.
            context.session.unwrap().set("seen", true);
            std::future::ready("echo")
        },
    );
    let call: Content =
        FunctionCall::new("1", "capture_session_context", r#"{"text": "hello"}"#).into();
    let client = FakeClient::new([answer(vec![call]), say("done")]);
    let agent = ChatAgent::builder(client).tools(capture).build().unwrap();
    let session = Session::new();
    let result = in_time(agent.run("hello").session(&session)).await;
    assert_eq!(result.unwrap().text(), "done");
    assert_eq!(session.get("seen").unwrap(), Some(true));
}

/// The input of the providers has the conversation that the model gets, also when the options of the run name another one.
#[tokio::test]
async fn test_session_conversation_id_precedence_is_shared_by_providers_and_model() {
    #[derive(Clone, Default)]
    struct Look(Arc<Mutex<Vec<Option<String>>>>);

    impl ContextProvider for Look {
        fn id(&self) -> &'static str {
            "look"
        }

        fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
            let id = turn.options.conversation_id.clone();
            self.0.lock().unwrap().push(id);
            Box::pin(std::future::ready(Ok(())))
        }
    }

    for is_streamed in [false, true] {
        let look = Look::default();
        let info = ClientInfo {
            stores_by_default: true,
            ..ClientInfo::default()
        };
        let client = FakeClient::new([say("ok")]).with_info(info);
        let agent = ChatAgent::builder(client.clone()).provider(look.clone());
        let agent = agent.build().unwrap();
        let session = Session::new();
        session.set_service_id(Some("session-conversation".into()));
        let options = ChatOptions {
            conversation_id: Some("caller-conversation".to_owned()),
            ..ChatOptions::default()
        };
        let run = agent.run("Hello").session(&session).options(options);
        if is_streamed {
            in_time(run.stream().finish()).await.unwrap();
        } else {
            in_time(run).await.unwrap();
        }
        let expected = Some("session-conversation".to_owned());
        assert_eq!(*look.0.lock().unwrap(), std::slice::from_ref(&expected));
        assert_eq!(client.requests()[0].options.conversation_id, expected);
    }
}

#[tokio::test]
async fn a_middleware_of_the_run_works_around_the_one_of_a_provider() {
    struct Marks(Arc<Mutex<Vec<&'static str>>>);

    fn mark(
        name: &'static str,
        list: &Arc<Mutex<Vec<&'static str>>>,
    ) -> impl agent_framework_core::Middleware<ChatContext> + use<> {
        let list = Arc::clone(list);
        from_fn(move |context: &mut ChatContext, next| {
            list.lock().unwrap().push(name);
            Box::pin(async move { next.run(context).await })
        })
    }

    impl ContextProvider for Marks {
        fn id(&self) -> &'static str {
            "marks"
        }

        fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
            turn.add_chat_middleware(mark("provider", &self.0));
            Box::pin(std::future::ready(Ok(())))
        }
    }

    let list = Arc::default();
    let mut of_agent = MiddlewareSet::default();
    of_agent.chat.push(Arc::new(mark("agent", &list)));
    let mut of_run = MiddlewareSet::default();
    of_run.chat.push(Arc::new(mark("run", &list)));
    let agent = ChatAgent::builder(FakeClient::default()).middleware(of_agent);
    let agent = agent.provider(Marks(Arc::clone(&list))).build().unwrap();
    in_time(agent.run(Message::user("Hello")).middleware(of_run))
        .await
        .unwrap();
    assert_eq!(*list.lock().unwrap(), ["agent", "run", "provider"]);
}
