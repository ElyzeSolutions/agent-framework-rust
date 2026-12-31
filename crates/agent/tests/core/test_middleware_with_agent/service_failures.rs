//! A middleware ends the run, and the service keeps the conversation. The service has the calls, so it needs a result for each one.

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{ChatResponse, FunctionResult, Message, Role};
use agent_framework_core::{AgentExt, ChatRequest, MiddlewareSet, Session, ToolChoice};
use agent_framework_testkit::{FakeClient, Requests, answer, contents, in_time, say, tool};

use super::failures::{denies, rejects_result};
use super::{call, weather, weather_call};

fn on(conversation: &str, mut response: ChatResponse) -> ChatResponse {
    response.conversation_id = Some(conversation.to_owned());
    response
}

fn build(
    client: &FakeClient,
    tool: agent_framework_core::Tool,
    set: MiddlewareSet,
) -> (ChatAgent, Requests) {
    let requests = Requests::new();
    let agent = ChatAgent::builder(client.clone()).tools(tool);
    let agent = agent.middleware(set.with_chat(requests.clone()));
    (agent.build().unwrap(), requests)
}

/// Runs until the run fails, and gives the text of the error.
async fn fails(agent: &ChatAgent, input: Message, session: &Session, is_streamed: bool) -> String {
    let run = agent.run(input).session(session);
    let end = if is_streamed {
        in_time(run.stream().finish()).await
    } else {
        in_time(run).await
    };
    end.unwrap_err().message().to_owned()
}

/// The results of the last request. It is in this conversation, and the model cannot call a tool.
fn settled(request: &ChatRequest, conversation: &str) -> Vec<FunctionResult> {
    let options = &request.options;
    assert_eq!(options.tool_choice, Some(ToolChoice::NONE));
    assert_eq!(options.conversation_id.as_deref(), Some(conversation));
    let contents = contents(request.messages.visible()).into_iter();
    contents
        .filter_map(|content| content.as_function_result().cloned())
        .collect()
}

mod test_middleware_failure {
    use super::*;

    async fn settles_a_denied_call(is_streamed: bool) {
        let client = FakeClient::new([on("conv_123", call()), say("settled")]);
        let (agent, requests) = build(&client, weather(), denies("policy denied"));
        let session = Session::new();
        let input = Message::user("get the weather");
        let error = fails(&agent, input, &session, is_streamed).await;
        assert_eq!(error, "policy denied");
        assert_eq!(session.service_id(), Some("conv_123".into()));
        assert_eq!(requests.all().len(), 2);
        let results = settled(&requests.last(), "conv_123");
        let [result] = results.as_slice() else {
            panic!("one result: {results:?}")
        };
        assert_eq!(result.call_id, "call_1");
        assert_eq!(result.exception.as_deref(), Some("MiddlewareFailure"));
    }

    #[tokio::test]
    async fn test_failure_settles_dangling_calls_on_service_conversation() {
        settles_a_denied_call(false).await;
    }

    #[tokio::test]
    async fn test_failure_settles_service_conversation_streaming() {
        settles_a_denied_call(true).await;
    }

    #[tokio::test]
    async fn test_failure_settles_completed_real_result_on_service_conversation() {
        for is_streamed in [false, true] {
            let work = tool("sample_tool_function", &["location"], |_| {
                "real result".to_owned()
            });
            let client = FakeClient::new([on("conv_456", call()), on("conv_456", say("settled"))]);
            let set = MiddlewareSet::new().with_tool(rejects_result());
            let (agent, requests) = build(&client, work.clone(), set);
            let input = Message::user("get the weather");
            let error = fails(&agent, input, &Session::new(), is_streamed).await;
            assert_eq!(error, "result rejected");
            assert_eq!(work.call_count(), 1);
            assert_eq!(requests.all().len(), 2);
            let results = settled(&requests.last(), "conv_456");
            let results = results.iter();
            let results: Vec<_> = results
                .map(|one| (one.call_id.as_str(), one.text(), one.exception.as_deref()))
                .collect();
            assert_eq!(results, [("call_1", "real result", None)]);
        }
    }

    #[tokio::test]
    async fn test_failure_without_service_conversation_makes_no_settlement_request() {
        let client = FakeClient::new([call()]);
        let (agent, _) = build(&client, weather(), denies("policy denied"));
        let input = Message::user("get the weather");
        let error = fails(&agent, input, &Session::new(), false).await;
        assert_eq!(error, "policy denied");
        assert_eq!(client.calls(), 1);
    }

    /// The next run must go on behind the answer that has the results, not behind the open calls.
    #[tokio::test]
    async fn test_failure_settlement_advances_response_id_continuation() {
        let client = FakeClient::new([on("resp_1", call()), on("resp_2", say("settled"))]);
        let (agent, _) = build(&client, weather(), denies("policy denied"));
        let session = Session::new();
        fails(&agent, Message::user("get the weather"), &session, false).await;
        assert_eq!(session.service_id(), Some("resp_2".into()));
        assert_eq!(client.calls(), 2);
    }

    /// The call is from an earlier run, and the service has it already.
    async fn settles_an_approved_call(is_streamed: bool) {
        let guarded = weather().needs_approval();
        let first = answer(vec![weather_call("call_1", "x")]);
        let client = FakeClient::new([on("resp_1", first), on("resp_2", say("settled"))]);
        let (agent, requests) = build(&client, guarded.clone(), denies("replay denied"));
        let session = Session::new();
        let paused = in_time(agent.run("go").session(&session)).await.unwrap();
        let asked = contents(&paused.messages).into_iter();
        let approvals: Vec<_> = asked
            .filter_map(|content| content.to_approval_response(true).ok())
            .collect();
        assert_eq!(approvals.len(), 1);
        assert_eq!(session.service_id(), Some("resp_1".into()));

        let approval = Message::new(Role::USER, approvals);
        let error = fails(&agent, approval, &session, is_streamed).await;
        assert_eq!(error, "replay denied");
        assert_eq!(guarded.call_count(), 0);
        let results = settled(&requests.last(), "resp_1");
        let [result] = results.as_slice() else {
            panic!("one result: {results:?}")
        };
        assert_eq!(result.call_id, "call_1");
        assert_eq!(result.exception.as_deref(), Some("MiddlewareFailure"));
        assert_eq!(session.service_id(), Some("resp_2".into()));
    }

    #[tokio::test]
    async fn test_failure_during_approved_replay_settles_and_escapes() {
        settles_an_approved_call(false).await;
    }

    #[tokio::test]
    async fn test_failure_during_approved_replay_streaming() {
        settles_an_approved_call(true).await;
    }
}
