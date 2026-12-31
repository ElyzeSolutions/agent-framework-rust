//! The way of a message through the workflow of an app.

use agent_framework_workflows::{Condition, Selection, Switch, Workflow, WorkflowBuilder};
use serde_json::{Value, json};

use crate::stage::{Notes, Stage, echo, pass, stage};

const NAME: &str = "routing";

/// Runs the workflow with this message, and gives the executors that ran after the first one.
async fn route(host: &Stage, message: &Value) -> Vec<String> {
    host.run_root(NAME, message).await;
    let steps = host.log().steps.into_iter().skip(1);
    let steps = steps.map(|(name, _)| name.trim_start_matches("dafx-routing-").to_owned());
    steps.collect()
}

async fn routed(make: fn() -> Workflow) -> Vec<String> {
    route(&stage(make), &json!("any message")).await
}

fn end(id: &str) -> agent_framework_workflows::Executor {
    echo(id, &Notes::default())
}

fn from(source: &agent_framework_workflows::Executor) -> WorkflowBuilder {
    WorkflowBuilder::new(source).name(NAME)
}

fn always() -> Condition {
    Condition::new("always", |_: &Value| true)
}

/// Chooses the targets that the message names.
fn choosing() -> Workflow {
    let source = pass("source");
    let (first, second, other) = (pass("target_a"), end("target_b"), end("other_target"));
    let choose = Selection::new("choose", |message: &Value, _: &[String]| {
        serde_json::from_value(message.clone()).unwrap()
    });
    let build = from(&source).fan_out_select(&source, [&first, &second], choose);
    build.edge(&first, &other).build().unwrap()
}

#[tokio::test]
async fn test_invalid_selector_fails_before_scheduling_next_superstep() {
    for chosen in [
        json!(["other_target"]),
        json!(["target_a", "other_target"]),
        json!(["other_target", "target_a"]),
    ] {
        let host = stage(choosing);
        // The whole choice is refused, also its right part.
        assert_eq!(route(&host, &chosen).await, [""; 0]);
        let failure = host.failure("root");
        assert!(failure.contains("Invalid selection result"), "{failure}");
        assert_eq!(host.log().steps.len(), 1);
        assert_eq!(host.waiting(), []);
    }
}

mod test_route_message_through_edge_groups {
    use super::*;

    #[tokio::test]
    async fn test_single_edge_group_routes_when_condition_matches() {
        let steps = routed(|| {
            let (source, target) = (pass("src"), end("tgt"));
            let build = from(&source).edge_when(&source, &target, always());
            build.build().unwrap()
        });
        assert_eq!(steps.await, ["tgt"]);
    }

    #[tokio::test]
    async fn test_single_edge_group_does_not_route_when_condition_fails() {
        let steps = routed(|| {
            let (source, target) = (pass("src"), end("tgt"));
            let never = Condition::new("never", |_: &Value| false);
            let build = from(&source).edge_when(&source, &target, never);
            build.build().unwrap()
        });
        assert_eq!(steps.await, [""; 0]);
    }

    #[tokio::test]
    async fn test_single_edge_group_ignores_different_source() {
        let steps = routed(|| {
            let (other, source, target) = (pass("other_src"), end("src"), end("tgt"));
            // The first executor has no edge to the target, and the second one sends nothing.
            let build = from(&other).edge(&other, &source);
            let build = build.edge_when(&source, &target, always());
            build.build().unwrap()
        });
        assert_eq!(steps.await, ["src"]);
    }

    #[tokio::test]
    async fn test_switch_case_with_selection_func() {
        let steps = routed(|| {
            let source = pass("src");
            let switch = Switch::new().case(always(), end("target_a"));
            let switch = switch.otherwise(end("target_b"));
            from(&source).switch(&source, switch).build().unwrap()
        });
        assert_eq!(steps.await, ["target_a"]);
    }

    #[tokio::test]
    async fn test_fan_out_with_selection_func() {
        let steps = routed(|| {
            let source = pass("src");
            let targets = [end("fan_a"), end("fan_b"), end("fan_c")];
            let all = Selection::new("all", |_: &Value, targets: &[String]| targets.to_vec());
            let build = from(&source).fan_out_select(&source, &targets, all);
            build.build().unwrap()
        });
        assert_eq!(steps.await, ["fan_a", "fan_b", "fan_c"]);
    }

    /// A fan-in waits for its other source.
    #[tokio::test]
    async fn test_fan_in_is_not_routed_directly() {
        let steps = routed(|| {
            let (first, second) = (pass("src_a"), end("src_b"));
            let build = from(&first).edge(&first, &second);
            let build = build.fan_in([&first, &second], end("aggregator"));
            build.build().unwrap()
        });
        assert_eq!(steps.await, ["src_b"]);
    }

    #[tokio::test]
    async fn test_multiple_edge_groups_aggregated() {
        let steps = routed(|| {
            let source = pass("src");
            let build = from(&source).edge_when(&source, end("t1"), always());
            let build = build.edge_when(&source, end("t2"), always());
            build.build().unwrap()
        });
        assert_eq!(steps.await, ["t1", "t2"]);
    }
}

mod test_build_agent_executor_response {
    use agent_framework_core::types::{Message, Role};
    use agent_framework_workflows::{AgentExecutorResponse, Context, Executor};

    use super::*;
    use crate::stage::{chain, node};

    /// What an executor gets after these agents.
    async fn response(agents: &'static [&'static str], input: &str) -> AgentExecutorResponse {
        let notes = Notes::default();
        let kept = notes.clone();
        let host = stage(move || {
            let notes = kept.clone();
            let run = move |response: AgentExecutorResponse, _: Context| {
                notes.add(serde_json::to_value(response).unwrap());
                async { Ok(()) }
            };
            let mut steps: Vec<_> = agents.iter().map(|id| node(id, id)).collect();
            steps.push(Executor::function("last", run).unwrap());
            chain(NAME, &steps)
        });
        host.run_root(NAME, &json!(input)).await;
        serde_json::from_value(notes.all().remove(0)).unwrap()
    }

    fn talk(response: &AgentExecutorResponse) -> Vec<(Role, String)> {
        let messages = response.full_conversation.iter();
        messages
            .map(|message: &Message| (message.role.clone(), message.text()))
            .collect()
    }

    #[tokio::test]
    async fn test_builds_response_with_text() {
        let response = response(&["my_executor"], "User input").await;
        assert_eq!(response.executor_id, "my_executor");
        assert_eq!(response.agent_response.text(), "echo: User input");
        assert_eq!(response.full_conversation.len(), 2);
    }

    #[tokio::test]
    async fn test_conversation_includes_previous_string_message() {
        let response = response(&["exec"], "User said this").await;
        let expected = [
            (Role::USER, "User said this".to_owned()),
            (Role::ASSISTANT, "echo: User said this".to_owned()),
        ];
        assert_eq!(talk(&response), expected);
    }

    #[tokio::test]
    async fn test_conversation_extends_previous_agent_executor_response() {
        let response = response(&["prev", "current"], "First").await;
        assert_eq!(response.executor_id, "current");
        let texts = talk(&response).into_iter().map(|(_, text)| text);
        let expected = ["First", "echo: First", "echo: echo: First"];
        assert_eq!(texts.collect::<Vec<_>>(), expected);
    }
}

/// The messages that an agent gets from what another executor sent.
mod test_extract_message_content {
    use agent_framework_core::types::{AgentResponse, Message};
    use agent_framework_workflows::{
        AgentExecutorRequest, AgentExecutorResponse, Context, Executor, WorkflowData,
    };

    use super::*;
    use crate::stage::{chain, node};

    /// The last text and all texts that the agent gets. `None`: it does not run.
    async fn extracted<T: WorkflowData + Clone + Sync>(
        message: T,
    ) -> Option<(String, Vec<String>)> {
        let host = stage(move || {
            let message = message.clone();
            let run = move |_: Value, ctx: Context<T>| {
                ctx.send(message.clone());
                async { Ok(()) }
            };
            let source = Executor::function("source", run).unwrap();
            chain(NAME, &[source, node("agent", "agent")])
        });
        host.run_root(NAME, &json!("go")).await;
        assert_eq!(host.root(NAME).await["runtimeStatus"], "Completed");
        let (_, request) = host.log().asked.into_iter().next()?;
        let messages = request["contextMessages"].clone();
        let messages: Vec<Message> = serde_json::from_value(messages).unwrap();
        let texts = messages.iter().map(Message::text).collect();
        Some((request["message"].as_str().unwrap().to_owned(), texts))
    }

    fn texts(last: &str, all: &[&str]) -> (String, Vec<String>) {
        let all = all.iter().map(|text| (*text).to_owned());
        (last.to_owned(), all.collect())
    }

    fn response(messages: Vec<Message>) -> AgentExecutorResponse {
        AgentExecutorResponse {
            executor_id: "exec".to_owned(),
            agent_response: AgentResponse::new(messages.clone()),
            full_conversation: messages,
        }
    }

    #[tokio::test]
    async fn test_extract_from_string() {
        let found = extracted("Hello, world!".to_owned()).await;
        assert_eq!(found, Some(texts("Hello, world!", &["Hello, world!"])));
    }

    #[tokio::test]
    async fn test_extract_from_agent_executor_response_with_text() {
        let message = response(vec![Message::assistant("Response text")]);
        let found = extracted(message).await;
        assert_eq!(found, Some(texts("Response text", &["Response text"])));
    }

    /// The agent gets each message as it is, and not one text of all.
    #[tokio::test]
    async fn test_extract_from_agent_executor_response_with_messages() {
        let messages = vec![Message::user("First"), Message::assistant("Last message")];
        let found = extracted(response(messages)).await;
        assert_eq!(
            found,
            Some(texts("Last message", &["First", "Last message"]))
        );
    }

    #[tokio::test]
    async fn test_extract_from_agent_executor_request() {
        let messages = vec![Message::user("First"), Message::user("Last request")];
        let found = extracted(AgentExecutorRequest::new(messages)).await;
        assert_eq!(
            found,
            Some(texts("Last request", &["First", "Last request"]))
        );
    }

    /// An agent cannot take an object. It does not run with an empty text.
    #[tokio::test]
    async fn test_extract_from_dict_returns_empty() {
        let found = extracted(json!({"messages": [{"text": "Hello"}]})).await;
        assert_eq!(found, None);
    }

    #[tokio::test]
    async fn test_extract_returns_empty_for_unknown_type() {
        assert_eq!(extracted(json!(12_345)).await, None);
    }
}

mod test_edge_group_integration {
    use agent_framework_workflows::{DataType, WorkflowData};
    use serde::{Deserialize, Serialize};

    use super::*;

    #[derive(Debug, Clone, Serialize, Deserialize)]
    struct SpamResult {
        is_spam: bool,
        reason: String,
    }

    impl WorkflowData for SpamResult {
        fn data_type() -> DataType {
            DataType::named("spam_result")
        }
    }

    fn sorting() -> Workflow {
        use agent_framework_workflows::{Context, Executor};

        let detect = |result: SpamResult, ctx: Context<SpamResult>| {
            ctx.send(result);
            async { Ok(()) }
        };
        let detector = Executor::function("detector", detect).unwrap();
        let handler = |id: &str| {
            let run = |_: SpamResult, _: Context| async { Ok(()) };
            Executor::function(id, run).unwrap()
        };
        let spam = Condition::new("spam", |result: &SpamResult| result.is_spam);
        let good = Condition::new("good", |result: &SpamResult| !result.is_spam);
        let build = from(&detector).edge_when(&detector, handler("spam_handler"), spam);
        let build = build.edge_when(&detector, handler("email_handler"), good);
        build.build().unwrap()
    }

    #[tokio::test]
    async fn test_conditional_routing_by_message_type() {
        for (is_spam, reason, expected) in [
            (true, "Suspicious content", "spam_handler"),
            (false, "Clean", "email_handler"),
        ] {
            let message = json!({"is_spam": is_spam, "reason": reason});
            assert_eq!(route(&stage(sorting), &message).await, [expected]);
        }
    }

    #[tokio::test]
    async fn test_fan_out_to_multiple_workers() {
        let host = stage(|| {
            let coordinator = pass("coordinator");
            let workers = [end("worker_1"), end("worker_2"), end("worker_3")];
            let build = from(&coordinator).fan_out(&coordinator, &workers);
            build.build().unwrap()
        });
        let steps = route(&host, &json!({"task": "process"})).await;
        assert_eq!(steps, ["worker_1", "worker_2", "worker_3"]);
    }
}
