//! `FoundryToolboxApprovalTests.cs`: approvals in a run, after a failure and together with a consent.

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{Content, ContentKind, FunctionCall, Message, Role};
use agent_framework_core::{AgentExt as _, Session, ToolError};
use agent_framework_foundry::toolbox::{HostedRequest, ToolboxSet};
use agent_framework_testkit::{FakeClient, answer, in_time, say};

use crate::toolboxes::{LINK, NEEDS_CONSENT, Remote, consent, invoke, of, ruled, rules};

/// A server whose tool always needs an approval.
async fn guarded() -> Remote {
    let remote = Remote::start().await;
    remote.set_tools([ruled("get_weather", "always".into())]);
    remote
}

#[tokio::test]
async fn discovered_tool_requires_decision_for_each_call_async() {
    for (is_stream, approved) in [(false, true), (false, false), (true, true), (true, false)] {
        let remote = guarded().await;
        let call = |id| {
            answer(vec![
                FunctionCall::new(id, "get_weather", "{\"city\":\"Amsterdam\"}").into(),
            ])
        };
        let model = FakeClient::new([call("call-1"), say("What?"), say("Done"), call("call-3")]);
        let agent = ChatAgent::builder(model).tool_source(remote.toolbox());
        let agent = agent.build().unwrap();
        let session = Session::new();
        let ask = async |input: Message| {
            let run = agent
                .run(input)
                .session(&session)
                .value(HostedRequest::new().user("ann"));
            let response = if is_stream {
                in_time(run.stream().finish()).await
            } else {
                in_time(run).await
            };
            let requests = response.unwrap();
            let requests = requests.user_input_requests().cloned();
            requests.collect::<Vec<_>>()
        };

        let [request] = <[Content; 1]>::try_from(ask(Message::user("The weather?")).await).unwrap();
        assert_eq!(remote.http.calls("tools/call").len(), 0);
        let mut changed = request.clone();
        let ContentKind::ApprovalRequest(body) = &mut changed.kind else {
            panic!("{request:?}");
        };
        let ContentKind::FunctionCall(call) = &mut body.function_call.kind else {
            panic!("{body:?}");
        };
        assert_eq!((&*call.call_id, &*call.name), ("call-1", "get_weather"));
        // A yes to other arguments is no answer to the question. In .NET it is a yes to the arguments of the model.
        *call = FunctionCall::new("call-1", "get_weather", "{\"city\":\"Rotterdam\"}");
        for (request, is_asked) in [(changed, false), (request, true)] {
            let decision = request.to_approval_response(approved).unwrap();
            ask(Message::new(Role::USER, vec![decision])).await;
            let calls = remote.http.calls("tools/call");
            assert_eq!(calls.len(), usize::from(approved && is_asked));
            if let Some(call) = calls.first() {
                assert_eq!(call.body["params"]["arguments"]["city"], "Amsterdam");
            }
        }

        assert_eq!(ask(Message::user("And now?")).await.len(), 1);
        assert_eq!(remote.http.calls("tools/call").len(), usize::from(approved));
    }
}

#[tokio::test]
async fn resolve_async_toolbox_recovers_for_later_response_requires_approval_async() {
    for (code, message, consents) in [
        (-32603, "Try again".to_owned(), 0),
        (NEEDS_CONSENT, consent(), 1),
    ] {
        let remote = guarded().await;
        remote.fail("tools/list", code, message);
        let set = ToolboxSet::new([remote.toolbox()]);
        let first = set.open(&of("ann", "1")).await;
        assert_eq!((first.tools.len(), first.consents.len()), (0, consents));
        remote.repair();
        let next = set.open(&of("ann", "1")).await;
        assert_eq!(rules(&next.tools), [("get_weather", true)]);
        assert_eq!(next.consents.len(), 0);
        assert_eq!(remote.http.calls("tools/call").len(), 0);
    }
}

#[tokio::test]
async fn discovered_tool_approval_wrapper_preserves_consent_async() {
    let remote = guarded().await;
    remote.fail("tools/call", NEEDS_CONSENT, consent());
    let ann = of("ann", "1");
    let tools = remote.toolbox().tools(&ann, None).await.unwrap();
    let result = invoke(&tools[0], &ann).await;
    let Err(ToolError::NeedsInput(contents)) = result else {
        panic!("{result:?}");
    };
    let [content] = <[Content; 1]>::try_from(contents).unwrap();
    let ContentKind::ConsentRequest(request) = &content.kind else {
        panic!("{content:?}");
    };
    assert_eq!(request.consent_link, LINK);
    assert_eq!(content.additional_properties["server_label"], "send_email");
    assert_eq!(remote.http.calls("tools/call").len(), 1);
}
