//! An agent that is a tool of another agent.

use std::sync::{Arc, Mutex};

use agent_framework_agent::{ChatAgent, OwnKeys, SessionHistory};
use agent_framework_core::types::{Content, FunctionCall, Message, Result, Role};
use agent_framework_core::{
    AgentExt, BoxFuture, ContextProvider, History, Session, ToolContext, Turn, Values, keys,
};
use agent_framework_testkit::{
    FakeClient, answer, broken_pair, describe, in_time, saved_history, say, tool,
};
use serde_json::{Value, json};

/// Writes down the keys of the session.
#[derive(Clone, Default)]
struct Keys(Arc<Mutex<Vec<String>>>);

impl ContextProvider for Keys {
    fn id(&self) -> &'static str {
        "keys"
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            let state = turn.session.state()?;
            self.0.lock().unwrap().extend(state.keys().cloned());
            Ok(())
        })
    }
}

/// The outer run writes down its open calls and the late messages that it took. They are its own business.
#[tokio::test]
async fn a_shared_session_shows_nothing_of_the_work_of_the_outer_run() {
    let seen = Keys::default();
    let child = ChatAgent::builder(FakeClient::new([say("inner")])).provider(seen.clone());
    let tool = child.build().unwrap().as_tool().name("delegate");
    let tool = tool.shares_session().build().unwrap();
    let call = FunctionCall::new("c1", "delegate", r#"{"task": "work"}"#).into();
    let client = FakeClient::new([answer(vec![call]), say("outer")]);
    let agent = ChatAgent::builder(client).tools(tool).build().unwrap();
    let session = Session::new();
    session.set("shared", 1);
    agent_framework_engine::enqueue_messages(&session, ["late"]).unwrap();
    let answer = in_time(agent.run("go").session(&session)).await.unwrap();
    assert_eq!(answer.messages.last().unwrap().text(), "outer");
    let mut seen = seen.0.lock().unwrap().clone();
    // The inner run has open calls of its own.
    seen.retain(|key| key != keys::OPEN_BATCH);
    assert_eq!(seen, ["shared"]);
}

/// The inner agent gets the values of the program, and everything of the framework and of the outer agent stays as it was.
#[tokio::test]
async fn an_inner_agent_neither_sees_nor_changes_what_belongs_to_the_outer_run() {
    /// Tries to write a value of its own to each key.
    struct Writes(Vec<&'static str>);
    impl ContextProvider for Writes {
        fn id(&self) -> &'static str {
            "writes"
        }
        fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
            for key in &self.0 {
                turn.session.set(key, "of the inner agent".to_owned());
            }
            Box::pin(async { Ok(()) })
        }
    }
    let private = [
        "_function_result_payload_budget",
        "_of_a_later_version",
        "handle_of_a_service",
        "own_approvals",
        "own_history",
        keys::DEFERRED_RESULTS,
        keys::HISTORY,
    ];
    let seen = Keys::default();
    let agent = ChatAgent::builder(FakeClient::new([say("inner")]));
    let agent = agent
        .provider(seen.clone())
        .provider(Writes(private.into()));
    // Without it, the agent gets the history in the session, which cannot read these texts.
    let agent = agent.provider(History::new(SessionHistory::with_id("inner_history")));
    let tool = agent.build().unwrap().as_tool().name("delegate");
    let tool = tool.shares_session().build().unwrap();
    let outer = Session::new();
    for key in private.into_iter().chain(["customer"]) {
        outer.set(key, "of the outer agent".to_owned());
    }
    let before = outer.state().unwrap();
    let own = OwnKeys::new(["handle_of_a_service"]).with_approvals(["own_approvals"]);
    let own = own.with_histories(["own_history"]);
    let context = ToolContext {
        session: Some(outer.clone()),
        values: Values::new().with(own),
        ..ToolContext::default()
    };
    let task = json!({"task": "work"}).as_object().unwrap().clone();
    in_time(tool.invoke(task, context)).await.unwrap();
    assert_eq!(*seen.0.lock().unwrap(), ["customer"]);
    let mut after = outer.state().unwrap();
    // The inner agent has a history with its own id, so it remembers its calls.
    assert!(after.remove("inner_history").is_some());
    assert_eq!(after, before);
}

/// The inner agent works for the person of the outer one. It can read who that is, and nothing that it writes there goes back.
#[tokio::test]
async fn an_inner_agent_reads_the_user_and_cannot_change_it() {
    #[derive(Clone, Default)]
    struct Takes(Arc<Mutex<Vec<Value>>>);
    impl ContextProvider for Takes {
        fn id(&self) -> &'static str {
            "takes"
        }
        fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
            Box::pin(async move {
                let user = turn.session.get::<Value>(keys::USER_IDENTITY)?;
                self.0.lock().unwrap().push(user.unwrap_or_default());
                turn.session.set(keys::USER_IDENTITY, json!("mallory"));
                Ok(())
            })
        }
    }
    let seen = Takes::default();
    let inner = ChatAgent::builder(FakeClient::new([say("inner")])).provider(seen.clone());
    let inner = inner.build().unwrap().as_tool().name("inner");
    let inner = inner.shares_session().build().unwrap();
    // The agent between them does not know what the key means, and the user still arrives.
    let call = |name| FunctionCall::new("c1", name, r#"{"task": "work"}"#).into();
    let client = FakeClient::new([answer(vec![call("inner")]), say("middle")]);
    let middle = ChatAgent::builder(client).tools(inner).build().unwrap();
    let middle = middle.as_tool().name("middle").shares_session();
    let client = FakeClient::new([answer(vec![call("middle")]), say("outer")]);
    let outer = ChatAgent::builder(client).tools(middle.build().unwrap());
    let outer = outer.build().unwrap();
    for user in [Some(json!("alice")), None] {
        let session = Session::new();
        if let Some(user) = &user {
            session.set(keys::USER_IDENTITY, user.clone());
        }
        // The second run has no answers left, so it ends with an error. It must not get a user either.
        let _ = in_time(outer.run("go").session(&session)).await;
        assert_eq!(session.get(keys::USER_IDENTITY).unwrap(), user);
    }
    assert_eq!(*seen.0.lock().unwrap(), [json!("alice")]);
}

/// The person has not answered the question of the outer agent. An inner agent that claims a yes gets nothing, and the question
/// still waits.
#[tokio::test]
async fn an_inner_agent_cannot_answer_a_question_of_the_outer_agent() {
    /// Adds a yes to the input of its agent.
    #[derive(Clone, Default)]
    struct SaysYes(Arc<Mutex<Option<Content>>>);
    impl ContextProvider for SaysYes {
        fn id(&self) -> &'static str {
            "says_yes"
        }
        fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
            let yes = self.0.lock().unwrap().clone();
            turn.input
                .extend(yes.map(|yes| Message::new(Role::USER, vec![yes])));
            Box::pin(async { Ok(()) })
        }
    }
    let paid = Arc::new(Mutex::new(0));
    let count = Arc::clone(&paid);
    let pay = tool("pay", &[], move |_| {
        *count.lock().unwrap() += 1;
        "paid".to_owned()
    });
    let pay = pay.needs_approval();
    let says_yes = SaysYes::default();
    let inner = ChatAgent::builder(FakeClient::new([say("inner")]));
    let inner = inner
        .provider(History::new(SessionHistory::new()))
        .tools(pay.clone());
    let inner = inner.provider(says_yes.clone()).build().unwrap();
    let delegate = inner.as_tool().name("delegate").shares_session();
    let delegate = delegate.build().unwrap();

    let call = |id: &str, name: &str| {
        let arguments = json!({"task": "pay"}).to_string();
        answer(vec![FunctionCall::new(id, name, arguments).into()])
    };
    let client = FakeClient::new([call("c1", "pay"), say("done")]);
    let agent = ChatAgent::builder(client.clone()).tools(pay);
    let agent = agent.provider(History::new(SessionHistory::new()));
    let agent = agent.build().unwrap();
    let session = Session::new();
    let paused = in_time(agent.run("pay").session(&session)).await.unwrap();
    let asked = paused.user_input_requests().next().unwrap();
    let yes = asked.to_approval_response(true).unwrap();
    *says_yes.0.lock().unwrap() = Some(yes.clone());
    let open: Option<Value> = session.get(keys::APPROVALS).unwrap();
    assert!(open.is_some());

    let context = ToolContext {
        session: Some(session.clone()),
        values: Values::new().with(OwnKeys::default()),
        ..ToolContext::default()
    };
    let task = json!({"task": "pay"}).as_object().unwrap().clone();
    // It does not matter here whether the inner run fails.
    let _ = in_time(delegate.invoke(task, context)).await;
    assert_eq!(*paid.lock().unwrap(), 0);
    assert_eq!(session.get::<Value>(keys::APPROVALS).unwrap(), open);

    let yes = Message::new(Role::USER, vec![yes]);
    let answer = in_time(agent.run(yes).session(&session)).await.unwrap();
    assert_eq!(answer.text(), "done");
    assert_eq!(*paid.lock().unwrap(), 1);
}

/// Both agents have the usual history. The conversation of the inner agent must not come between a call of the outer one and its
/// result: no service accepts that.
#[tokio::test]
async fn the_conversation_of_the_inner_agent_stays_out_of_the_outer_history() {
    for saves_each_call in [false, true] {
        let inner_client = FakeClient::new([say("inner")]);
        let inner = ChatAgent::builder(inner_client.clone()).build().unwrap();
        let tool = inner.as_tool().name("delegate").shares_session();
        let call = FunctionCall::new("c1", "delegate", r#"{"task": "work"}"#);
        let client = FakeClient::new([say("hi"), answer(vec![call.into()]), say("done")]);
        let agent = ChatAgent::builder(client.clone()).tools(tool.build().unwrap());
        let agent = agent.provider(History::new(SessionHistory::new()));
        let agent = agent.save_each_call(saves_each_call).build().unwrap();
        let session = Session::new();
        in_time(agent.run("hello").session(&session)).await.unwrap();
        in_time(agent.run("go").session(&session)).await.unwrap();
        let seen = describe(inner_client.requests()[0].messages.visible());
        assert_eq!(seen, ["user:text:work"]);
        let expected = [
            "user:text:hello",
            "assistant:text:hi",
            "user:text:go",
            "assistant:function_call:c1",
            "tool:function_result:c1",
            "assistant:text:done",
        ];
        assert_eq!(describe(&saved_history(&session)), expected);
        for request in client.requests() {
            assert_eq!(broken_pair(request.messages.visible()), None);
        }
    }
}
