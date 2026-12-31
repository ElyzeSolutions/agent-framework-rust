//! `test_orchestration_request_info.py`

use std::sync::Arc;

use agent_framework_core::Agent;
use agent_framework_core::types::{Message, Role};
use agent_framework_orchestrations::{
    AgentApproval, AgentRequestInfoResponse, ConcurrentBuilder, GroupChatBuilder, ParticipantName,
    SequentialBuilder, request_info_executor,
};
use agent_framework_testkit::ScriptedAgent;
use agent_framework_workflows::{
    AgentExecutorRequest, AgentExecutorResponse, DataValue, Executor, Workflow, WorkflowBuilder,
    WorkflowData as _,
};

use crate::common::{done, echo};
use crate::test_group_chat::each_once;

fn named(name: &str) -> Arc<dyn Agent> {
    echo(name)
}

mod test_resolve_request_info_filter {
    use super::*;

    /// The agents of a workflow that wait for a person.
    fn asking(builder: &SequentialBuilder) -> Vec<String> {
        let workflow = builder.build().unwrap();
        let executors = workflow.graph().executors().iter();
        let executors = executors.filter(|one| one.workflow().is_some());
        executors.map(|one| one.id().to_owned()).collect()
    }

    fn three() -> SequentialBuilder {
        SequentialBuilder::new([named("writer"), named("reviewer"), named("other")])
    }

    /// Without the setting, nobody asks.
    #[test]
    fn test_returns_empty_set_for_none_input() {
        assert_eq!(asking(&three()), [""; 0]);
    }

    /// An empty list filters nothing, so all agents ask.
    #[test]
    fn test_returns_empty_set_for_empty_list() {
        let builder = three().with_request_info_for([""; 0]);
        assert_eq!(asking(&builder), ["writer", "reviewer", "other"]);
    }

    #[test]
    fn test_resolves_string_names() {
        let builder = three().with_request_info_for(["writer", "other"]);
        assert_eq!(asking(&builder), ["writer", "other"]);
    }

    #[test]
    fn test_resolves_agent_display_names() {
        let builder = three().with_request_info_for([&named("writer"), &named("reviewer")]);
        assert_eq!(asking(&builder), ["writer", "reviewer"]);
    }

    #[test]
    fn test_mixed_types() {
        let agent = ParticipantName::from(&named("writer"));
        let builder = three().with_request_info_for(["other".into(), agent]);
        assert_eq!(asking(&builder), ["writer", "other"]);
    }
}

mod test_agent_request_info_response {
    use super::*;

    #[test]
    fn test_create_response_with_messages() {
        let messages = vec![Message::user("Additional info")];
        let answer = AgentRequestInfoResponse {
            messages: messages.clone(),
        };
        assert_eq!(answer.messages, messages);
        let value = DataValue::new(answer.clone()).to_json().unwrap();
        let kind = AgentRequestInfoResponse::data_type();
        let again = DataValue::typed_json(kind, value);
        assert_eq!(again.get::<AgentRequestInfoResponse>().unwrap(), answer);
    }

    #[test]
    fn test_from_messages_factory() {
        let messages = [Message::user("Message 1"), Message::user("Message 2")];
        let answer = AgentRequestInfoResponse::from_messages(messages.clone());
        assert_eq!(answer.messages, messages);
    }

    #[test]
    fn test_from_strings_factory() {
        let answer = AgentRequestInfoResponse::from_messages(["First message", "Second message"]);
        let seen: Vec<_> = answer.messages.iter().map(Message::text).collect();
        assert_eq!(seen, ["First message", "Second message"]);
        assert!(answer.messages.iter().all(|one| one.role == Role::USER));
    }

    #[test]
    fn test_approve_factory() {
        let answer = AgentRequestInfoResponse::approve();
        assert_eq!(answer.messages.len(), 0);
    }
}

mod test_agent_request_info_executor {
    use super::*;

    fn answer(text: &str) -> AgentExecutorResponse {
        AgentExecutorResponse {
            executor_id: "test_agent".to_owned(),
            agent_response: Message::assistant(text).into(),
            full_conversation: vec![Message::assistant(text)],
        }
    }

    /// The executor, and an agent that gets its messages.
    fn workflow(agent: &Arc<ScriptedAgent>) -> Workflow {
        let asks = request_info_executor("test_executor").unwrap();
        let agent: Arc<dyn Agent> = Arc::<ScriptedAgent>::clone(agent);
        let builder = WorkflowBuilder::new(&asks).output_from([&asks]);
        builder.edge(&asks, &agent).build().unwrap()
    }

    #[tokio::test]
    async fn test_request_info_handler() {
        let result = done(workflow(&echo("agent")).run(answer("Agent response"))).await;
        let requests = result.requests();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].data.get(), Some(answer("Agent response")));
        let expected = AgentRequestInfoResponse::data_type();
        assert_eq!(requests[0].response_type, expected);
    }

    /// The new messages go to the agent, which must answer.
    #[tokio::test]
    async fn test_handle_request_info_response_with_messages() {
        let agent = echo("agent");
        let workflow = workflow(&agent);
        let result = done(workflow.run(answer("Original"))).await;
        let id = result.requests()[0].request_id.as_str();
        let more = AgentRequestInfoResponse::from_messages(["Additional input"]);
        let result = done(workflow.resume().answer(id, more)).await;
        assert_eq!(agent.inputs(), [["Additional input"]]);
        assert_eq!(result.output_values().len(), 0);
    }

    #[tokio::test]
    async fn test_handle_request_info_response_approval() {
        let agent = echo("agent");
        let workflow = workflow(&agent);
        let result = done(workflow.run(answer("Original"))).await;
        let id = result.requests()[0].request_id.as_str();
        let good = AgentRequestInfoResponse::approve();
        let result = done(workflow.resume().answer(id, good)).await;
        let expected = [answer("Original")];
        assert_eq!(result.outputs::<AgentExecutorResponse>(), expected);
        assert_eq!(agent.runs(), 0);
    }
}

mod test_agent_approval_executor {
    use super::*;

    fn executor(change: fn(AgentApproval) -> AgentApproval) -> (Executor, Arc<ScriptedAgent>) {
        let description = Some("Test agent description");
        let agent = ScriptedAgent::described("test_agent", description, |_, _| "yes");
        let inner: Arc<dyn Agent> = Arc::<ScriptedAgent>::clone(&agent);
        let executor = change(AgentApproval::new(inner)).build().unwrap();
        (executor, agent)
    }

    /// The input of the agent for a conversation that ends with an answer.
    async fn seen(change: fn(AgentApproval) -> AgentApproval) -> Vec<String> {
        let (executor, agent) = executor(change);
        let workflow = WorkflowBuilder::new(&executor).build().unwrap();
        let messages = vec![Message::user("hello"), Message::assistant("prior")];
        done(workflow.run(AgentExecutorRequest::new(messages))).await;
        agent.inputs().remove(0)
    }

    #[test]
    fn test_initialization() {
        let (executor, _) = executor(|one| one);
        assert_eq!(executor.id(), "test_agent");
        let inner = executor.workflow().unwrap();
        let start = inner.graph().executor(inner.start_id()).unwrap();
        let info = start.agent().unwrap().info();
        let expected = Some("Test agent description");
        assert_eq!(info.description.as_deref(), expected);
    }

    #[test]
    fn test_builds_workflow_with_agent_and_request_info_executors() {
        let (executor, _) = executor(|one| one);
        let executors = executor.workflow().unwrap().graph().executors();
        let kinds: Vec<_> = executors.iter().map(Executor::kind).collect();
        assert_eq!(kinds, ["AgentExecutor", "AgentRequestInfoExecutor"]);
    }

    /// The outer workflow asks the person.
    #[tokio::test]
    async fn test_propagate_request_enabled() {
        let (executor, _) = executor(|one| one);
        let workflow = WorkflowBuilder::new(&executor).build().unwrap();
        let input = AgentExecutorRequest::new(vec![Message::user("hello")]);
        let result = done(workflow.run(input)).await;
        let question = &result.requests()[0].data;
        let question: AgentExecutorResponse = question.get().unwrap();
        assert_eq!(question.agent_response.text(), "yes");
    }

    #[tokio::test]
    async fn test_ensure_trailing_user_turn_defaults_to_false() {
        assert_eq!(seen(|one| one).await, ["hello", "prior"]);
    }

    #[tokio::test]
    async fn test_ensure_trailing_user_turn_stored_on_executor() {
        let seen = seen(AgentApproval::user_turn_last).await;
        assert_eq!(seen, ["hello", "prior", "please continue."]);
    }

    /// Also with the other settings.
    #[tokio::test]
    async fn test_ensure_trailing_user_turn_propagated_to_inner_agent_executor() {
        let seen = seen(|one| one.last_answer_only().user_turn_last().direct_output()).await;
        assert_eq!(seen.last().unwrap(), "please continue.");
    }

    #[tokio::test]
    async fn test_ensure_trailing_user_turn_false_propagated_to_inner_agent_executor() {
        let seen = seen(|one| one.last_answer_only().direct_output()).await;
        assert_eq!(seen.last().unwrap(), "prior");
    }
}

mod test_request_info_filter_validation {
    use agent_framework_core::types::Result;

    use super::*;

    fn build_all(agent: &str) -> Vec<Result<Workflow>> {
        let agents = [named("drafter"), named("publisher")];
        let sequential = SequentialBuilder::new(&agents);
        let concurrent = ConcurrentBuilder::new(&agents);
        let chat = GroupChatBuilder::new(&agents).select(each_once);
        vec![
            sequential.with_request_info_for([agent]).build(),
            concurrent.with_request_info_for([agent]).build(),
            chat.with_request_info_for([agent]).build(),
        ]
    }

    #[test]
    fn test_unknown_agent_name_raises() {
        for result in build_all("Publisher") {
            let error = result.unwrap_err();
            assert!(error.message().contains("'Publisher'"), "{error}");
        }
    }

    #[test]
    fn test_known_agent_name_builds() {
        for result in build_all("publisher") {
            let _: Workflow = result.unwrap();
        }
    }
}
