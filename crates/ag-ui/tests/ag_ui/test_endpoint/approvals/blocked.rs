//! The agent cannot run an approved call now. The person need not approve it again.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use agent_framework_ag_ui::{AgUiOptions, ApprovalStatus, MemorySnapshots};
use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_core::{
    BoxFuture, ContextProvider, MiddlewareSet, ToolCall, ToolContext, Turn, from_fn,
};
use agent_framework_testkit::Reply;

use super::surfaces::{Surfaces, never_paints};
use super::*;

const DISABLED: &str = "APPROVAL_INVOCATION_DISABLED";

#[tokio::test]
async fn test_endpoint_agent_approval_resume_remains_retryable_when_local_tool_is_temporarily_unavailable()
 {
    let weather = weather_with(|agent| {
        let options = AgUiOptions::new().snapshots(MemorySnapshots::new());
        let agent = AgUiAgent::with_options(agent, options);
        Talk::scoped(agent, "thread-weather")
    })
    .await;
    let yes = || answer(WEATHER, &json!({"accepted": true}));
    weather.agent.set(chat_agent(&weather.client, NO_TOOLS));
    let events = weather.talk.resume(&[yes()]).await;
    assert_eq!(codes(&events), json!(["APPROVAL_TOOL_UNAVAILABLE"]));
    let message = &last(&events)["message"];
    assert!(has(message, "temporarily unavailable"));
    assert_eq!(weather.ran.all(), [""; 0]);

    let tool = weather_tool(&weather.ran);
    weather.agent.set(chat_agent(&weather.client, tool));
    let events = weather.talk.resume(&[yes()]).await;
    no_error(&events);
    assert_eq!(results_in(&events), json!([[WEATHER, "Sunny in Seattle"]]));
    assert_eq!(weather.ran.all(), ["get_weather:Seattle"]);
}

#[tokio::test]
async fn test_endpoint_agent_unavailable_local_executor_releases_every_unstarted_batch_intent() {
    let client = FakeClient::new([says("Should not run.")]);
    let agent = screen(&client, NO_TOOLS);
    let thread = "thread-unavailable-batch";
    let local = asked(
        &agent,
        thread,
        ("approval-local", "call-local", "missing_local_tool", "{}"),
    );
    let place = at(&format!("{SCOPE}/{thread}"));
    let mut hosted = NewApproval::new(
        ApprovalOwner::Hosted,
        place,
        "approval-hosted",
        "call-hosted",
        "hosted_tool",
        "{}",
    );
    hosted.server_label = Some("hosted-server".into());
    let hosted = agent.approvals().ask(hosted).unwrap().id;

    let talk = Talk::new(agent.clone(), thread);
    let events = talk
        .resume(&[agree("approval-local"), agree("approval-hosted")])
        .await;
    assert_eq!(codes(&events), json!(["APPROVAL_TOOL_UNAVAILABLE"]));
    for id in [local, hosted] {
        assert_eq!(status(agent.approvals(), id), ApprovalStatus::Pending);
    }
    assert_eq!(client.calls(), 0);
}

#[tokio::test]
async fn test_endpoint_agent_approval_resume_remains_pending_when_invocation_is_disabled() {
    for surfaces in Surfaces::ALL {
        check_disabled(surfaces).await;
    }
}

async fn check_disabled(surfaces: Surfaces) {
    let ran = Ran::new();
    let tools = vec![ran.guarded("local_action", &["document"], "Applied")];
    let id = "call_local_action";
    let draft = json!({"document": "Approved draft"});
    let call = call_with_id(id, "local_action", id, draft);
    let client = FakeClient::new([reply(&[json!([call])]), says("Done.")]);
    let changing = Changing::new(chat_agent(&client, tools.clone()));
    let options = AgUiOptions::new().snapshots(MemorySnapshots::new());
    let agent = surfaces.around(changing.clone(), &never_paints(), options);
    let talk = Talk::scoped(agent, "thread-disabled-resume");
    let questions = talk.ask("Apply the draft").await;
    assert_eq!(questions[0]["id"], id);

    changing.set(without_calls(&client, tools.clone()));
    let text =
        "Function invocation is disabled; the approved tool remains pending for an explicit retry.";
    for _ in 0..2 {
        let events = talk.resume(&[agree(id)]).await;
        assert_eq!(codes(&events), json!([DISABLED]));
        assert_eq!(last(&events)["message"], text);
        assert_eq!(results_in(&events), json!([]));
        assert_eq!(ran.all(), [""; 0]);
        assert_eq!(client.calls(), 1);
    }

    changing.set(chat_agent(&client, tools));
    let events = talk.resume(&[agree(id)]).await;
    no_error(&events);
    assert_eq!(results_in(&events), json!([[id, "Applied Approved draft"]]));
    assert_eq!(ran.all(), ["local_action:Approved draft"]);
    assert_eq!(client.calls(), 2);
}

#[tokio::test]
async fn test_endpoint_agent_disabled_mixed_resume_preserves_terminal_progress_for_retry() {
    let ran = Ran::new();
    let tools = vec![ran.guarded("record_city", &["city"], "Recorded")];
    let cities = ["Seattle", "Portland", "Tokyo"].map(|city| {
        let id = format!("call-{}", city.to_lowercase());
        call_with_id(&id, "record_city", &id, json!({"city": city}))
    });
    let client = FakeClient::new([reply(&[json!(cities)]), says("Done.")]);
    let changing = Changing::new(chat_agent(&client, tools.clone()));
    let store = Arc::new(MemorySnapshots::new());
    let shared = Arc::<MemorySnapshots>::clone(&store);
    let options = AgUiOptions::new().shared_snapshots(shared);
    let thread = "thread-disabled-mixed-decisions";
    let talk = Talk::scoped(AgUiAgent::with_options(changing.clone(), options), thread);
    let questions = talk.ask("Record three cities").await;
    let ids = json!(["call-seattle", "call-portland", "call-tokyo"]);
    assert_eq!(set(&each(&questions, "id")), set(&ids));

    let answers = [
        agree("call-seattle"),
        disagree("call-portland"),
        cancel("call-tokyo"),
    ];
    changing.set(without_calls(&client, tools.clone()));
    for _ in 0..2 {
        let events = talk.resume(&answers).await;
        assert_eq!(codes(&events), json!([DISABLED]));
        assert_eq!(results_in(&events), json!([]));
        assert_eq!(ran.all(), [""; 0]);
    }
    let snapshot = kept(&*store, "tenant-a", thread).await;
    assert_eq!(each(&snapshot["interrupt"], "id"), json!(["call-seattle"]));

    changing.set(chat_agent(&client, tools));
    let events = talk.resume(&answers).await;
    no_error(&events);
    assert_eq!(
        results_in(&events),
        json!([["call-seattle", "Recorded Seattle"]])
    );
    assert_eq!(ran.all(), ["record_city:Seattle"]);
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Block {
    Disabled,
    ProviderFails,
}

/// Asks for a call of this server and for one of the model service. The service writes `hosted` when it gets a yes.
fn two_owners(ran: &Ran, local: &[Value]) -> FakeClient {
    let mut contents = local.to_vec();
    contents.push(hosted_question("hosted", "hosted_action", "hosted-call"));
    let ran = ran.clone();
    let done = move || {
        let ran = ran.clone();
        Reply::decide(move |request| {
            let contents = contents_in(&messages_of(request));
            let yes = of_type(&contents, "function_approval_response");
            for response in items(&yes).filter(|response| response["id"] == "hosted") {
                assert_eq!(response["approved"], true);
                ran.log("hosted");
            }
            says("Done.")
        })
    };
    FakeClient::new([reply(&[contents.into()]), done(), done()])
}

// Python has a third way: a provider changes the settings of the client while the run starts. Settings of an agent are fixed here.
#[tokio::test]
async fn test_endpoint_disabled_resume_keeps_local_and_hosted_grants_retryable() {
    for block in [Block::Disabled, Block::ProviderFails] {
        let ran = Ran::new();
        let tools = vec![ran.guarded("local_action", &[], "Local completed")];
        let local = call_with_id("local", "local_action", "local-call", "{}");
        let client = two_owners(&ran, &[local]);
        let changing = Changing::new(chat_agent(&client, tools.clone()));
        let talk = Talk::new(AgUiAgent::new(changing.clone()), "cross-owner");
        let questions = talk.ask("Run both actions").await;
        let ids = each(&questions, "id");
        assert_eq!(set(&ids), set(&json!(["local", "hosted"])));
        let answers: Vec<_> = items(&ids).map(|id| agree(id.clone())).collect();

        changing.set(match block {
            Block::Disabled => without_calls(&client, tools.clone()),
            Block::ProviderFails => {
                let agent = ChatAgent::builder(client.clone()).tools(tools.clone());
                agent.provider(Broken).build().unwrap()
            }
        });
        for _ in 0..2 {
            let events = talk.resume(&answers).await;
            let code = match block {
                Block::Disabled => DISABLED,
                Block::ProviderFails => "Storage",
            };
            assert_eq!(codes(&events), json!([code]), "{block:?}");
            assert_eq!(ran.all(), [""; 0]);
        }

        changing.set(chat_agent(&client, tools));
        for _ in 0..2 {
            no_error(&talk.resume(&answers).await);
            assert_eq!(ran.all(), ["local_action", "hosted"], "{block:?}");
        }
    }
}

/// A provider that cannot prepare the run.
struct Broken;

impl ContextProvider for Broken {
    fn id(&self) -> &'static str {
        "preparation"
    }

    fn before_run<'a>(&'a self, _: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        let error = Error::new(ErrorKind::Storage, "Provider is temporarily unavailable");
        Box::pin(std::future::ready(Err(error)))
    }
}

#[tokio::test]
async fn test_endpoint_fatal_approval_preserves_unstarted_siblings() {
    for is_in_tool in [false, true] {
        let ran = Ran::new();
        let is_open = Arc::new(AtomicBool::new(false));
        let gate = Arc::clone(&is_open);
        let deny = from_fn(move |call: &mut ToolCall, next| {
            let is_open = gate.load(Ordering::SeqCst);
            Box::pin(async move {
                match call.tool().name() {
                    "denied_action" if !is_in_tool => return Err(abort("Action denied")),
                    // The failure of the other call ends this one before it starts.
                    "allowed_action" if !is_open => std::future::pending::<()>().await,
                    _ => {}
                }
                next.run(call).await
            })
        });
        let log = ran.clone();
        let denied = move |_: JsonMap, _: ToolContext| {
            log.log("denied");
            std::future::ready(Err::<String, _>(abort("Action failed after starting")))
        };
        let schema = json!({"type": "object"});
        let denied = Tool::with_schema("denied_action", "", schema, denied).needs_approval();
        let allowed = ran.guarded("allowed_action", &[], "Allowed action completed");
        let local = [
            call_with_id("denied", "denied_action", "denied-call", "{}"),
            call_with_id("allowed", "allowed_action", "allowed-call", "{}"),
        ];
        let agent = ChatAgent::builder(two_owners(&ran, &local))
            .tools(vec![denied, allowed])
            .middleware(MiddlewareSet::new().with_tool(deny));
        let talk = Talk::new(AgUiAgent::new(agent.build().unwrap()), "fatal-batch");
        let questions = talk.ask("Act").await;
        let ids = ["denied", "allowed", "hosted"];
        assert_eq!(set(&each(&questions, "id")), set(&json!(ids)));

        let effects: Vec<String> = is_in_tool.then(|| "denied".into()).into_iter().collect();
        let events = talk.resume(&ids.map(agree)).await;
        assert_eq!(codes(&events), json!(["MiddlewareFailure"]));
        assert_eq!(ran.all(), effects);
        let events = talk.resume(&ids.map(agree)).await;
        assert_eq!(len(&codes(&events)), 1);
        assert_eq!(ran.all(), effects);

        is_open.store(true, Ordering::SeqCst);
        let first = if is_in_tool {
            Vec::new()
        } else {
            vec![cancel("denied")]
        };
        let answers = [first, vec![agree("allowed"), agree("hosted")]].concat();
        let expected = [effects, vec!["allowed_action".into(), "hosted".into()]].concat();
        for _ in 0..2 {
            no_error(&talk.resume(&answers).await);
            assert_eq!(ran.all(), expected);
        }
    }
}
