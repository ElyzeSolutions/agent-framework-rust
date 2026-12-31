//! Calls that nobody answered. A service refuses each later request that has a call without a result.

use std::sync::{Arc, Mutex};

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{Content, FunctionCall, FunctionResult, Message, Role};
use agent_framework_core::{AgentExt, Session, Tool};
use agent_framework_testkit::{
    FakeClient, answer, broken_pair, contents, in_time, reloaded, say, tool,
};
use serde_json::json;

fn call(call_id: &str, name: &str) -> Content {
    FunctionCall::new(call_id, name, "{}").into()
}

fn agent(client: &FakeClient, saves_each_call: bool, ran: &Arc<Mutex<u32>>) -> ChatAgent {
    let ran = Arc::clone(ran);
    let delete = tool("delete", &[], move |_| {
        *ran.lock().unwrap() += 1;
        "deleted".to_owned()
    });
    let look = tool("look", &[], |_| "seen".to_owned());
    let show = Tool::declaration("show", "Shows.", json!({"type": "object"}));
    let agent = ChatAgent::builder(client.clone()).tools([delete.needs_approval(), look, show]);
    agent.save_each_call(saves_each_call).build().unwrap()
}

/// The `call_id` of each call that the model saw in each request.
fn calls_seen(client: &FakeClient) -> Vec<Vec<String>> {
    let requests = client.requests().into_iter().map(|request| {
        assert_eq!(broken_pair(request.messages.visible()), None);
        let contents = contents(request.messages.visible());
        let calls = contents.into_iter().filter_map(Content::as_function_call);
        calls.map(|call| call.call_id.clone()).collect()
    });
    requests.collect()
}

/// The next run asks the model more than one time, and each time the history comes again.
#[tokio::test]
async fn an_open_question_stays_away_from_all_model_calls_of_a_later_run() {
    for each_call in [false, true] {
        let client = FakeClient::new([
            answer(vec![call("d1", "delete"), call("l0", "look")]),
            answer(vec![call("l1", "look")]),
            answer(vec![call("l2", "look")]),
            say("seen two times"),
            answer(vec![call("l3", "look")]),
            say("deleted"),
        ]);
        let ran = Arc::default();
        let session = Session::new();
        let first = agent(&client, each_call, &ran);
        let asked = in_time(first.run("delete it").session(&session))
            .await
            .unwrap();
        let session = reloaded(&session);
        let next = agent(&client, each_call, &ran);
        let done = in_time(next.run("look first").session(&session)).await;
        assert_eq!(done.unwrap().text(), "seen two times");

        // The late yes still finds its call, and the results stand directly behind their calls in both requests.
        let session = reloaded(&session);
        let requests = asked.user_input_requests();
        let yes = requests.map(|request| request.to_approval_response(true).unwrap());
        let yes = Message::new(Role::USER, yes.collect::<Vec<_>>());
        let last = agent(&client, each_call, &ran);
        let done = in_time(last.run(yes).session(&session)).await;
        assert_eq!(done.unwrap().text(), "deleted");
        assert_eq!(*ran.lock().unwrap(), 1);
        let seen: [&[&str]; 6] = [
            &[],
            &[],
            &["l1"],
            &["l1", "l2"],
            &["d1", "l0", "l1", "l2"],
            &["d1", "l0", "l1", "l2", "l3"],
        ];
        assert_eq!(calls_seen(&client), seen, "{each_call}");
    }
}

/// The record of the session has only the newest question. The history still has the older call.
#[tokio::test]
async fn a_question_that_a_newer_one_replaced_stays_away_for_good() {
    for each_call in [false, true] {
        let client = FakeClient::new([
            answer(vec![call("d1", "delete")]),
            answer(vec![call("d2", "delete")]),
            say("fine"),
        ]);
        let ran = Arc::default();
        let agent = agent(&client, each_call, &ran);
        let session = Session::new();
        for text in ["delete it", "the other one", "forget it"] {
            in_time(agent.run(text).session(&session)).await.unwrap();
        }
        assert_eq!(calls_seen(&client), [[""; 0]; 3], "{each_call}");
        assert_eq!(*ran.lock().unwrap(), 0);
    }
}

/// The host has the only copy of its tool, and answers later.
#[tokio::test]
async fn a_call_of_the_host_comes_back_with_its_late_result() {
    for each_call in [false, true] {
        let client = FakeClient::new([
            answer(vec![call("s1", "show")]),
            say("not yet"),
            say("it is shown"),
        ]);
        let agent = agent(&client, each_call, &Arc::default());
        let session = Session::new();
        in_time(agent.run("show it").session(&session))
            .await
            .unwrap();
        in_time(agent.run("is it there?").session(&session))
            .await
            .unwrap();
        let shown = Message::tool(vec![FunctionResult::new("s1", vec!["shown".into()]).into()]);
        in_time(agent.run(shown).session(&session)).await.unwrap();
        assert_eq!(calls_seen(&client), [vec![], vec![], vec!["s1"]]);
    }
}
