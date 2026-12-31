//! A question that waits outlives a run that fails.

use agent_framework_agent::ChatAgent;
use agent_framework_core::{AgentExt as _, Session, keys};
use agent_framework_testkit::{FakeClient, Reply, answer, broken_pair, results, say, tool};

use crate::support::{broken, call, decide, last, play};

#[tokio::test]
async fn run_async_when_automatic_rejection_fails_original_request_can_be_approved_async() {
    for (is_streamed, saves_each_call) in
        [(false, false), (false, true), (true, false), (true, true)]
    {
        let weather = tool("GetWeather", &[], |_| "Sunny".to_owned()).needs_approval();
        let client = FakeClient::new([
            Reply::from(answer(vec![call("call1", "GetWeather")])),
            Reply::from(broken()),
            Reply::from(say("Done.")),
        ]);
        let agent = ChatAgent::builder(client.clone()).tools(weather.clone());
        let agent = agent.save_each_call(saves_each_call).build().unwrap();
        let session = Session::new();
        let asked = play(agent.run("Weather?").session(&session), is_streamed).await;
        let asked = asked.unwrap();
        let failed = play(agent.run("Never mind.").session(&session), is_streamed).await;
        failed.unwrap_err();

        let done = agent.run(decide(&asked, true)).session(&session);
        let done = play(done, is_streamed).await.unwrap();
        assert_eq!(done.text(), "Done.");
        assert_eq!(weather.call_count(), 1);
        let request = last(&client);
        assert_eq!(results(request.messages.visible()), [("call1", "Sunny")]);
        assert_eq!(broken_pair(request.messages.visible()), None);
        let waiting = session.get::<serde_json::Value>(keys::APPROVALS).unwrap();
        let waiting = waiting.and_then(|record| record.get("pending_approval_requests").cloned());
        let waiting = waiting.unwrap_or_default();
        assert!(waiting.as_array().is_none_or(Vec::is_empty), "{waiting}");
    }
}
