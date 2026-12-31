//! One person never reaches something of another.

use std::sync::{Arc, Mutex};

use agent_framework_core::types::{AgentResponse, Content, Error, ErrorKind};
use agent_framework_core::{Agent, AgentInfo, AgentStream, RunRequest};
use agent_framework_foundry::toolbox::HostedRequest;
use agent_framework_foundry_hosting::{MemoryStateStores, RequestContext};
use agent_framework_testkit::{ActingAgent, FakeClient, Logs, Reply, answer};
use serde_json::json;

use super::container;
use crate::support::tools::{Executed, agent, call, careful, script};
use crate::support::{beside, decide, on, request_ids, state, text};

const NOT_FOUND: i64 = -32001;

#[tokio::test]
async fn nobody_reaches_the_task_of_another_person() {
    let (executed, state) = (Executed::default(), MemoryStateStores::new());
    let first = vec![call("delete_file", "call-1", "/tmp/a")];
    let client = script([first, vec![Content::text("Deleted.")]]);
    let agent = agent(&client, vec![careful("delete_file", &executed)]);
    let owner = container(agent, &state);
    let task = owner.send(text("delete")).await;
    let ids = request_ids(&task);
    let id = json!({"id": task["id"]});
    let other = owner.as_user("user-2", "call-2");
    for method in ["GetTask", "CancelTask", "SubscribeToTask"] {
        assert_eq!(
            other.error(method, id.clone()).await.0,
            NOT_FOUND,
            "{method}"
        );
    }
    let answer = on(&task, decide(&ids, true));
    assert_eq!(other.refused(answer.clone()).await.0, NOT_FOUND);
    let listed = other.result("ListTasks", json!({})).await;
    assert_eq!(listed["tasks"], json!([]));
    assert_eq!(listed["totalSize"], 0);
    assert_eq!(executed.all().len(), 0);
    // The owner still can do all of it, also with a tenant only with the same tenant.
    let elsewhere = json!({"id": task["id"], "tenant": "other"});
    assert_eq!(owner.error("GetTask", elsewhere).await.0, NOT_FOUND);
    let done = owner.send(answer).await;
    assert_eq!(crate::support::state(&done), "TASK_STATE_COMPLETED");
    assert_eq!(executed.all().len(), 1);
}

/// The id of a conversation is not a secret. Another person with the same one starts a conversation of its own.
#[tokio::test]
async fn the_same_conversation_id_means_another_conversation_for_another_person() {
    let agent = ActingAgent::saying("ok");
    let owner = container(agent.clone(), &MemoryStateStores::new());
    let first = owner.send(text("my secret")).await;
    let other = owner.as_user("user-2", "call-2");
    other.send(beside(&first, text("tell me"))).await;
    owner.send(beside(&first, text("again"))).await;
    let sessions = agent.requests().into_iter();
    let sessions: Vec<_> = sessions.map(|run| run.session.unwrap()).collect();
    assert_ne!(sessions[0].id(), sessions[1].id());
    assert_eq!(sessions[0].id(), sessions[2].id());
    assert_eq!(sessions[1].get::<u64>("runs").unwrap(), Some(1));
    assert_eq!(sessions[2].get::<u64>("runs").unwrap(), Some(2));
}

/// A message can say everything. Only the headers of the service count.
#[tokio::test]
async fn a_message_cannot_name_the_user() {
    let owner = container(ActingAgent::saying("ok"), &MemoryStateStores::new());
    let task = owner.send(text("hello")).await;
    let other = owner.as_user("user-2", "call-2");
    let claims = json!({"user_id": "user-1", "agent framework: foundry caller": "user-1"});
    let mut message = on(&task, text("hello"));
    message["metadata"] = claims.clone();
    let params = json!({"message": message, "metadata": claims});
    assert_eq!(other.error("SendMessage", params).await.0, NOT_FOUND);
}

/// Nobody can say which of two headers the service wrote.
#[tokio::test]
async fn a_second_user_header_is_refused() {
    let agent = ActingAgent::saying("ok");
    let mut caller = container(agent.clone(), &MemoryStateStores::new());
    let second = http::HeaderValue::from_static("user-2");
    caller.headers.append("x-agent-user-id", second);
    let (status, headers, body) = caller.post(String::from("{}")).await;
    assert_eq!(status, 400, "{body}");
    assert_eq!(headers["x-platform-error-source"], "user");
    assert_eq!(agent.requests().len(), 0);
}

/// Keeps what a tool would find in the values of the run.
struct Curious(AgentInfo, Arc<Mutex<Vec<(RequestContext, HostedRequest)>>>);

impl Agent for Curious {
    fn info(&self) -> &AgentInfo {
        &self.0
    }

    fn respond(&self, request: RunRequest) -> AgentStream {
        let context = request.values.get::<RequestContext>().unwrap().clone();
        let hosted = request.values.get::<HostedRequest>().unwrap().clone();
        self.1.lock().unwrap().push((context, hosted));
        AgentStream::from_response(AgentResponse::default())
    }
}

#[tokio::test]
async fn a_tool_knows_who_asks() {
    let seen = Arc::default();
    let agent = Curious(AgentInfo::default(), Arc::clone(&seen));
    let caller = container(agent, &MemoryStateStores::new());
    let caller = caller.with_header("x-client-color", "blue");
    let task = caller.send(text("hello")).await;
    assert_eq!(state(&task), "TASK_STATE_COMPLETED");
    let seen = seen.lock().unwrap();
    let (context, hosted) = &seen[0];
    assert_eq!(context.user_id.as_deref(), Some("user-1"));
    assert_eq!(context.client_headers["x-client-color"], "blue");
    assert_eq!(hosted.user_id.as_deref(), Some("user-1"));
    assert_eq!(hosted.call_id.as_deref(), Some("call-1"));
}

#[tokio::test]
async fn the_log_has_nothing_of_a_person() {
    let logs = Logs::start();
    let (executed, state) = (Executed::default(), MemoryStateStores::new());
    let first = vec![call("delete_file", "call-1", "/secret/path")];
    let client = FakeClient::new([
        Reply::from(answer(first)),
        answer(vec![Content::text("secret answer")]).into(),
        Error::new(ErrorKind::Integration, "a secret of the provider").into(),
    ]);
    let agent = agent(&client, vec![careful("delete_file", &executed)]);
    let caller = container(agent, &state).as_user("secret-user", "secret-call");
    let task = caller.send(text("secret question")).await;
    let ids = request_ids(&task);
    caller.send(on(&task, text("secret text"))).await;
    caller.send(on(&task, decide(&["secret-id"], true))).await;
    caller.send(on(&task, decide(&ids, true))).await;
    caller.refused(on(&task, decide(&ids, true))).await;
    let failed = caller.send(beside(&task, text("secret again"))).await;
    assert_eq!(crate::support::state(&failed), "TASK_STATE_FAILED");
    let texts = logs.texts();
    assert_ne!(texts, [] as [String; 0]);
    assert!(
        texts.iter().all(|line| !line.contains("secret")),
        "{texts:?}"
    );
}
