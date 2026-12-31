//! A link that is replaced, closed or never opened: what its server still says must do nothing.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use agent_framework_core::types::{JsonMap, Result};
use agent_framework_core::{BoxFuture, ToolContext, Values};
use agent_framework_mcp::{
    CallHeaders, Credentials, Elicitation, ElicitationAnswer, McpError, McpHost, McpServer, Notice,
    Refusal, Sampling,
};
use agent_framework_testkit::in_time;
use serde_json::json;

use crate::settle;
use crate::support::fake::{FakeServer, text_result, tool};
use crate::support::gate::Gate;
use crate::support::model::FakeModel;
use crate::support::{find, object, run_with};

const CHANGES: [Notice; 2] = [Notice::ToolsChanged, Notice::PromptsChanged];

/// How a link goes away without the program.
#[derive(Clone, Copy, Debug)]
enum Loss {
    /// A call finds it, and the server opens a new link for it.
    InACall,
    /// The next call sees that the link is closed.
    Before,
}

const LOSSES: [Loss; 2] = [Loss::InACall, Loss::Before];

async fn call(server: &McpServer) {
    let values = Values::new();
    let call = server.call_tool("a", JsonMap::new(), &values);
    in_time(call).await.unwrap();
}

/// Replaces the first link, and gives the host that its server still has.
async fn replace(fake: &FakeServer, server: &McpServer, loss: Loss) -> Arc<dyn McpHost> {
    in_time(server.connect(&Values::new())).await.unwrap();
    let host = fake.setup().host;
    match loss {
        Loss::InACall => {
            fake.next("tools/call", Err(McpError::Closed));
        }
        Loss::Before => fake.drop_links(),
    }
    call(server).await;
    settle().await;
    assert_eq!(fake.connects(), 2, "{loss:?}");
    host
}

/// What the server saw: its connections and its requests.
fn work(fake: &FakeServer) -> (usize, Vec<&'static str>) {
    (fake.connects(), fake.methods())
}

#[tokio::test]
async fn a_late_change_over_a_replaced_link_opens_nothing_after_the_close() {
    for loss in LOSSES {
        let fake = FakeServer::new().with_tools([tool("a")]);
        let server = fake.server();
        let old = replace(&fake, &server, loss).await;
        in_time(server.close()).await;
        let before = work(&fake);
        for change in CHANGES {
            old.notice(change);
        }
        settle().await;
        assert_eq!(work(&fake), before, "{loss:?}");
    }
}

/// The new link has its own stream of changes.
#[tokio::test]
async fn a_replaced_link_does_not_load_the_lists_of_the_new_one() {
    for loss in LOSSES {
        let fake = FakeServer::new().with_tools([tool("a")]);
        let server = fake.server();
        let old = replace(&fake, &server, loss).await;
        let before = work(&fake);
        old.notice(Notice::ToolsChanged);
        settle().await;
        assert_eq!(work(&fake), before, "{loss:?}");
        fake.tell(Notice::ToolsChanged);
        settle().await;
        assert_ne!(work(&fake), before, "{loss:?}");
    }
}

/// A connector can keep the host also when it gives no link.
#[tokio::test]
async fn a_link_that_did_not_open_changes_nothing() {
    let fake = FakeServer::new().with_tools([tool("a")]);
    fake.fail_connect(McpError::Lost);
    let server = fake.server();
    in_time(server.connect(&Values::new())).await.unwrap_err();
    let before = work(&fake);
    fake.tell(Notice::ToolsChanged);
    settle().await;
    assert_eq!(work(&fake), before);
}

fn question() -> JsonMap {
    let schema = json!({"type": "object", "properties": {"city": {"type": "string"}}});
    object(json!({"mode": "form", "message": "Which city?", "requestedSchema": schema}))
}

fn message() -> JsonMap {
    let content = json!({"type": "text", "text": "hi"});
    object(json!({"messages": [{"role": "user", "content": content}], "maxTokens": 10}))
}

/// Neither the model nor the person hears from a server whose link is gone.
#[tokio::test]
async fn a_server_that_is_gone_cannot_ask() {
    let asked = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&asked);
    let person = Elicitation::new(move |_| {
        count.fetch_add(1, Ordering::SeqCst);
        async { Ok(ElicitationAnswer::Accept(object(json!({"city": "Bern"})))) }
    });
    let model = FakeModel::text("ok");
    let sampling = Sampling::new(model.client()).approve_with(|_: &JsonMap| true);
    for loss in LOSSES {
        let fake = FakeServer::legacy().with_tools([tool("a")]);
        let server = fake.builder().elicitation(person.clone());
        let server = server.sampling(sampling.clone()).build().unwrap();
        let old = replace(&fake, &server, loss).await;
        let new = fake.setup().host;
        assert!(in_time(new.elicit(question())).await.is_ok());
        assert!(in_time(new.sample(message())).await.is_ok());
        let before = (asked.load(Ordering::SeqCst), model.requests().len());
        in_time(server.close()).await;
        for host in [old, new] {
            in_time(host.elicit(question())).await.unwrap_err();
            in_time(host.sample(message())).await.unwrap_err();
        }
        let after = (asked.load(Ordering::SeqCst), model.requests().len());
        assert_eq!(after, before, "{loss:?}");
    }
}

/// While a server asks, the clocks of its connection stand. An old question must not stop the clocks of the new link.
#[tokio::test]
async fn an_open_question_ends_with_its_link() {
    let door = Gate::new();
    let person = door.clone();
    let person = Elicitation::new(move |_| {
        let door = person.clone();
        async move {
            door.pass().await;
            Ok(ElicitationAnswer::Decline)
        }
    });
    let slow = Gate::new();
    let never = slow.clone();
    let fake = FakeServer::legacy().with_tools([tool("a")]);
    let fake = fake.on_async("prompts/get", move |_| {
        let never = never.clone();
        async move {
            never.pass().await;
            Ok(json!({}))
        }
    });
    let server = fake.builder().elicitation(person);
    let server = server.request_timeout(Some(Duration::from_millis(200)));
    let server = server.build().unwrap();
    in_time(server.connect(&Values::new())).await.unwrap();
    let old = fake.setup().host;
    let asks = tokio::spawn(async move { old.elicit(question()).await });
    in_time(door.arrival()).await;
    fake.next("tools/call", Err(McpError::Closed));
    call(&server).await;
    in_time(asks).await.unwrap().unwrap_err();
    let values = Values::new();
    let late = server.get_prompt("p", JsonMap::new(), &values);
    in_time(late).await.unwrap_err();
}

/// Counts how many times the program had to get new headers.
struct Source(Arc<AtomicUsize>);

impl Credentials for Source {
    fn headers<'a>(&'a self, _values: &'a Values) -> BoxFuture<'a, Result<CallHeaders>> {
        Box::pin(async { Ok(CallHeaders::default().of("ada")) })
    }

    fn headers_after<'a>(
        &'a self,
        _values: &'a Values,
        _refusal: &'a Refusal,
    ) -> BoxFuture<'a, Result<Option<CallHeaders>>> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Ok(None) })
    }
}

#[tokio::test]
async fn nobody_signs_in_for_a_link_that_is_gone() {
    let gate = Gate::new();
    let asked = Arc::new(AtomicUsize::new(0));
    let source = Source(Arc::clone(&asked));
    let fake = FakeServer::new().with_tools([tool("a")]);
    let server = fake.builder().credentials(Arc::new(source));
    let server = server.build().unwrap();
    let old = replace(&fake, &server, Loss::InACall).await;
    let door = gate.clone();
    let fake = fake.on_async("tools/call", move |_| {
        let door = door.clone();
        async move {
            door.pass().await;
            Ok(text_result("ok"))
        }
    });
    // A run uses the connection, so there is a person who could sign in.
    let runs = tokio::spawn(async move { call(&server).await });
    in_time(gate.arrival()).await;
    let refusal = Refusal::sign_in(None);
    assert!(!in_time(old.renew_headers(&refusal)).await);
    assert_eq!(asked.load(Ordering::SeqCst), 0);
    in_time(fake.setup().host.renew_headers(&refusal)).await;
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    gate.open();
    in_time(runs).await.unwrap();
}

#[tokio::test]
async fn the_progress_of_a_lost_call_does_not_mix_with_the_new_one() {
    let fake = FakeServer::new().with_tools([tool("a")]);
    let server = fake.server();
    let tools = server.tools(&Values::new(), None).await.unwrap();
    let context = ToolContext::default();
    let mut news = context.progress.reader();
    let done = run_with(find(&tools, "a"), json!({}), context);
    in_time(done).await.unwrap();
    fake.listener().tell(5.0, None, None);
    let late = tokio::select! {
        biased;
        value = news.next() => value,
        () = settle() => None,
    };
    assert_eq!(late, None);
}

/// Asserts that the end of the server waits for the first link, which stands at this door.
async fn ends_after(server: &McpServer, fake: &FakeServer, gate: &Gate) {
    let end = {
        let server = server.clone();
        tokio::spawn(async move { server.close().await })
    };
    in_time(gate.arrival()).await;
    settle().await;
    let closed = |number: usize| fake.log().contains(&format!("close {number}"));
    assert!(closed(2) && !closed(1), "{:?}", fake.log());
    assert!(!end.is_finished(), "the first link still closes");
    gate.open();
    in_time(end).await.unwrap();
    assert!(closed(1));
}

/// A program can delete the files of a server after its end. So no process of an old link may still run then.
#[tokio::test]
async fn the_end_of_the_server_waits_for_a_link_that_was_lost() {
    for loss in LOSSES {
        let fake = FakeServer::new().with_tools([tool("a")]);
        let gate = Gate::new();
        fake.stop_close(1, &gate);
        let server = fake.server();
        replace(&fake, &server, loss).await;
        ends_after(&server, &fake, &gate).await;
    }
}

#[tokio::test]
async fn the_end_of_the_server_waits_for_a_person_who_lost_the_place() {
    let fake = FakeServer::new().with_tools([tool("a")]);
    let gate = Gate::new();
    fake.stop_close(1, &gate);
    let builder = fake.builder().credentials(crate::sign_in());
    let one = std::num::NonZeroUsize::MIN;
    let server = builder.max_people(one).build().unwrap();
    for token in ["ann-1", "ben-1"] {
        in_time(server.connect(&crate::run_of(token)))
            .await
            .unwrap();
    }
    ends_after(&server, &fake, &gate).await;
}
