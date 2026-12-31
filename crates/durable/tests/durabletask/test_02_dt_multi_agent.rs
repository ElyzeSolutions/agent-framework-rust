//! Two agents on one worker, each with its own tool.

mod test_multi_agent {
    use agent_framework_core::types::{AgentResponse, ContentKind, FunctionCall};
    use agent_framework_core::{ChatRequest, Tool};
    use agent_framework_testkit::{FakeClient, Reply, answer, results, say, tool};

    use crate::town::{Town, agent, ask};

    /// Calls the tool in each turn, and repeats its result.
    fn model(name: &'static str) -> FakeClient {
        let rule = move |request: &ChatRequest| {
            let last = request.messages.visible().last();
            if let Some((_, text)) = results(last).first() {
                return say(*text);
            }
            let id = format!("call_{}", request.messages.visible().count());
            answer(vec![FunctionCall::new(id, name, "{}").into()])
        };
        FakeClient::new(std::iter::repeat_n(Reply::decide(rule), 10))
    }

    fn open() -> (Town, Tool, Tool) {
        let weather = tool("get_weather", &[], |_| "sunny".to_owned());
        let tip = tool("calculate_tip", &[], |_| "10.00".to_owned());
        let town = Town::open(|tasks| {
            let one = agent("WeatherAgent", &model("get_weather"), vec![weather.clone()]);
            one.register(tasks).unwrap();
            let two = agent("MathAgent", &model("calculate_tip"), vec![tip.clone()]);
            two.register(tasks).unwrap();
        });
        (town, weather, tip)
    }

    fn calls(answer: &AgentResponse) -> Vec<&str> {
        let contents = answer.messages.iter().flat_map(|message| &message.contents);
        let calls = contents.filter_map(|content| match &content.kind {
            ContentKind::FunctionCall(call) => Some(call.name.as_str()),
            _ => None,
        });
        calls.collect()
    }

    #[tokio::test]
    async fn test_multiple_agents_registered() {
        let (town, ..) = open();
        for name in ["WeatherAgent", "MathAgent"] {
            assert_eq!(town.agent(name).name(), name);
        }
    }

    #[tokio::test]
    async fn test_weather_agent_with_tool() {
        let (town, weather, tip) = open();
        let agent = town.agent("WeatherAgent");
        let answer = ask(&agent, &agent.create_session(), "Seattle?").await;
        assert_eq!(answer.text(), "sunny");
        assert_eq!(calls(&answer), ["get_weather"]);
        assert_eq!((weather.call_count(), tip.call_count()), (1, 0));
    }

    #[tokio::test]
    async fn test_math_agent_with_tool() {
        let (town, weather, tip) = open();
        let agent = town.agent("MathAgent");
        let answer = ask(&agent, &agent.create_session(), "20% of $50?").await;
        assert_eq!(answer.text(), "10.00");
        assert_eq!(calls(&answer), ["calculate_tip"]);
        assert_eq!((weather.call_count(), tip.call_count()), (0, 1));
    }

    #[tokio::test]
    async fn test_multiple_calls_to_same_agent() {
        let (town, weather, _) = open();
        let agent = town.agent("WeatherAgent");
        let session = agent.create_session();
        for (calls, city) in [(1, "Chicago?"), (2, "Los Angeles?")] {
            assert_eq!(ask(&agent, &session, city).await.text(), "sunny");
            assert_eq!(weather.call_count(), calls);
        }
    }
}
