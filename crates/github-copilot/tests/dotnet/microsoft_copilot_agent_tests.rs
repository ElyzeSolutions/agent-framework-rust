use std::sync::Arc;

use agent_framework_core::types::UsageDetails;
use agent_framework_core::{AgentExt, Session};
use agent_framework_github_copilot::CopilotOptions;
use agent_framework_github_copilot::copilot_sdk::handler::{UserInputHandler, UserInputResponse};
use agent_framework_github_copilot::copilot_sdk::hooks::{HookEvent, HookOutput, SessionHooks};
use agent_framework_github_copilot::copilot_sdk::session_events::ReasoningSummary;
use agent_framework_github_copilot::copilot_sdk::{
    CreateSessionOptions, InfiniteSessionConfig, McpServerConfig, RequestId, SessionEvent,
    SessionId, SystemMessageConfig,
};
use agent_framework_testkit::in_time;
use async_trait::async_trait;
use serde_json::{Value, json};

use crate::common::{FakeCopilot, delta, event, idle, message, stream};
use crate::part_of;

struct Handlers;

#[async_trait]
impl UserInputHandler for Handlers {
    async fn handle(
        &self,
        _session: SessionId,
        _request: Option<RequestId>,
        _question: String,
        _choices: Option<Vec<String>>,
        _allow_freeform: Option<bool>,
    ) -> Option<UserInputResponse> {
        None
    }
}

#[async_trait]
impl SessionHooks for Handlers {
    async fn on_hook(&self, _event: HookEvent) -> HookOutput {
        HookOutput::None
    }
}

fn existing() -> Session {
    let session = Session::new();
    session.set_service_id(Some("existing-session".into()));
    session
}

fn session(change: impl Fn(&mut CreateSessionOptions) + Send + Sync + 'static) -> CopilotOptions {
    CopilotOptions::default().with_session(change)
}

/// What Copilot gets for a new conversation, and for one that goes on.
async fn both(options: CopilotOptions) -> [Value; 2] {
    let fake = FakeCopilot::usual();
    let agent = fake.builder().options(options).build().unwrap();
    in_time(agent.run("Hi")).await.unwrap();
    in_time(agent.run("Hi").session(&existing())).await.unwrap();
    [fake.created(), fake.resumed()]
}

fn many() -> CopilotOptions {
    session(|all| {
        all.model = Some("gpt-4o".to_owned());
        let system = SystemMessageConfig::new().with_mode("append");
        all.system_message = Some(system.with_content("Be helpful"));
        all.working_directory = Some("/workspace".into());
        all.config_directory = Some("/config".into());
        all.inference.reasoning_effort = Some("high".to_owned());
        all.inference.reasoning_summary = Some(ReasoningSummary::Detailed);
        all.inference.context_tier = Some("long_context".to_owned());
        all.tools.available_tools = Some(vec!["tool1".to_owned(), "tool2".to_owned()]);
        all.tools.excluded_tools = Some(vec!["tool3".to_owned()]);
        all.hooks.handlers = Some(Arc::new(Handlers));
        let mut infinite = InfiniteSessionConfig::default();
        infinite.enabled = Some(false);
        all.state.infinite_sessions = Some(infinite);
        all.interaction.on_user_input_request = Some(Arc::new(Handlers));
        let server = json!({ "type": "stdio", "command": "server", "tools": ["*"] });
        let server: McpServerConfig = serde_json::from_value(server).unwrap();
        all.mcp.servers = Some([("server1".to_owned(), server)].into_iter().collect());
        all.skills.disabled_skills = Some(vec!["skill1".to_owned()]);
    })
}

fn check_many(sent: &Value) {
    assert_eq!(sent["model"], "gpt-4o");
    let system = json!({ "mode": "append", "content": "Be helpful" });
    assert_eq!(sent["systemMessage"], system);
    assert_eq!(sent["workingDirectory"], "/workspace");
    assert_eq!(sent["configDirectory"], "/config");
    assert_eq!(sent["inference"]["reasoningEffort"], "high");
    assert_eq!(sent["inference"]["reasoningSummary"], "detailed");
    assert_eq!(sent["inference"]["contextTier"], "long_context");
    assert_eq!(sent["tools"]["availableTools"], json!(["tool1", "tool2"]));
    assert_eq!(sent["tools"]["excludedTools"], json!(["tool3"]));
    assert_eq!(sent["hooks"]["hasHandlers"], true);
    assert_eq!(sent["state"]["infiniteSessions"]["enabled"], false);
    assert_eq!(sent["interaction"]["requestUserInput"], true);
    assert_eq!(sent["mcp"]["servers"]["server1"]["command"], "server");
    assert_eq!(sent["skills"]["disabledSkills"], json!(["skill1"]));
    assert_eq!(sent["permissions"]["request"], true);
}

#[tokio::test]
async fn copy_session_options_copies_all_properties() {
    let [created, _] = both(many()).await;
    check_many(&created);
}

#[tokio::test]
async fn to_resume_session_options_copies_all_properties() {
    let [_, resumed] = both(many()).await;
    check_many(&resumed);
}

/// Everything else that a conversation can have. The two requests must say the same.
#[tokio::test]
async fn to_resume_session_options_preserves_every_shared_property() {
    let options = session(|all| {
        (many().session.unwrap())(all);
        all.client_name = Some("client".to_owned());
        all.enable_config_discovery = Some(true);
        all.extension_paths = Some(vec!["/extension".into()]);
        all.inference.allow_multiple_tool_calls = Some(false);
        all.inference.default_provider = Some(Some("own".to_owned()));
        all.inference.enable_citations = Some(true);
        all.policy.allowed_models = Some(vec!["gpt-4o".to_owned()]);
        all.policy.enforce_managed_model_defaults = Some(true);
        all.events.include_sub_agent_streaming_events = Some(false);
        all.canvases.request_renderer = Some(true);
        all.extensions.enabled = Some(true);
        all.agents.excluded_builtin_agents = Some(vec!["explore".to_owned()]);
        all.skills.directories = Some(vec!["/skills".into()]);
        all.state.max_images_retained = Some(3);
        all.instructions.organization_text = Some("Be exact".to_owned());
        all.instructions.on_demand_discovery = Some(true);
        all.instructions.include_additional_directories = Some(true);
        all.instructions.directories = Some(vec!["/instructions".into()]);
        all.instructions.skip_custom_instructions = Some(true);
        all.hooks.enable_repository_hooks = Some(true);
        all.git.enable_host_git_operations = Some(true);
        all.git.coauthor_enabled = Some(false);
        all.github.token = Some("per-session-token".to_owned());
        all.plugins.directories = Some(vec!["/plugins".into()]);
        all.filesystem.track_file_changes = Some(true);
        all.filesystem.additional_directories = Some(vec!["/more".into()]);
        all.execution.max_tool_turns = Some(9);
        all.experiments.enable_experimental_mode = Some(true);
    });
    let [mut created, mut resumed] = both(options).await;
    let lists = ["extensionPaths", "enableConfigDiscovery", "clientName"];
    assert!(lists.iter().all(|name| created.get(name).is_some()));
    for sent in [&mut created, &mut resumed] {
        // Each conversation has its own.
        sent.as_object_mut().unwrap().remove("sessionId").unwrap();
    }
    assert_eq!(created, resumed);
}

#[tokio::test]
async fn to_resume_session_options_with_repository_hooks_unset_defaults_to_disabled() {
    let [_, resumed] = both(CopilotOptions::default()).await;
    assert_eq!(resumed["hooks"]["enableRepositoryHooks"], false);
}

#[tokio::test]
async fn to_resume_session_options_with_repository_hooks_configured_preserves_value() {
    for enabled in [true, false] {
        let options = session(move |all| all.hooks.enable_repository_hooks = Some(enabled));
        for sent in both(options).await {
            assert_eq!(sent["hooks"]["enableRepositoryHooks"], enabled);
        }
    }
}

#[tokio::test]
async fn to_resume_session_options_with_git_hub_token_preserves_token() {
    let options = session(|all| all.github.token = Some("per-session-token".to_owned()));
    let [_, resumed] = both(options).await;
    assert_eq!(resumed["github"]["token"], "per-session-token");
}

#[tokio::test]
async fn to_resume_session_options_preserves_default_provider_explicit_null_and_omission() {
    let [_, omitted] = both(CopilotOptions::default()).await;
    assert_eq!(omitted["inference"].get("defaultProvider"), None);
    let [_, cleared] = both(session(|all| all.inference.default_provider = Some(None))).await;
    let provider = cleared["inference"].get("defaultProvider");
    assert_eq!(provider, Some(&Value::Null));
}

/// The conversation streams only when somebody reads a stream, as in Python.
#[tokio::test]
async fn to_resume_session_options_with_null_source_returns_defaults() {
    let [_, resumed] = both(CopilotOptions::default()).await;
    for name in [
        "model",
        "systemMessage",
        "workingDirectory",
        "configDirectory",
        "continuePendingWork",
        "suppressResumeEvent",
    ] {
        assert_eq!(resumed.get(name), None, "{name}");
    }
    assert_eq!(resumed["inference"], json!({}));
    assert_eq!(resumed["tools"].get("definitions"), None);
    assert_eq!(resumed["interaction"]["requestUserInput"], false);
    assert_eq!(resumed["hooks"]["hasHandlers"], false);
    assert_eq!(resumed["hooks"]["enableRepositoryHooks"], false);
    assert_eq!(resumed["events"]["streaming"], false);
}

#[tokio::test]
async fn to_resume_session_options_round_trips_reasoning_summary() {
    let options = session(|all| {
        all.inference.reasoning_effort = Some("high".to_owned());
        all.inference.reasoning_summary = Some(ReasoningSummary::Detailed);
    });
    let [_, resumed] = both(options).await;
    let expected = json!({ "reasoningEffort": "high", "reasoningSummary": "detailed" });
    assert_eq!(resumed["inference"], expected);
}

#[tokio::test]
async fn serialize_and_deserialize_session_async_restores_session_id_and_state_async() {
    for is_new in [true, false] {
        let session = if is_new { Session::new() } else { existing() };
        session.set("topic", "weather".to_owned());
        let saved = serde_json::to_value(&session).unwrap();
        let restored: Session = serde_json::from_value(saved).unwrap();
        assert_eq!(restored.service_id(), session.service_id());
        restored.set("topic", "calendar".to_owned());
        let topic: Option<String> = session.get("topic").unwrap();
        assert_eq!(topic.as_deref(), Some("weather"));

        let fake = FakeCopilot::usual();
        in_time(fake.agent().run("Hi").session(&restored))
            .await
            .unwrap();
        let count = fake.sent("session.create").len();
        assert_eq!(count, usize::from(is_new));
        assert_eq!(fake.sent("session.resume").len(), 1 - count);
    }
}

#[tokio::test]
async fn deserialize_session_async_with_only_session_id_creates_usable_state_bag_async() {
    let saved = json!({ "session_id": "own", "service_session_id": "existing-session" });
    let restored: Session = serde_json::from_value(saved).unwrap();
    assert_eq!(restored.state().unwrap().len(), 0);
    let fake = FakeCopilot::usual();
    in_time(fake.agent().run("Hi").session(&restored))
        .await
        .unwrap();
    assert_eq!(fake.resumed()["sessionId"], "existing-session");
    restored.set("topic", "weather".to_owned());
    let topic: Option<String> = restored.get("topic").unwrap();
    assert_eq!(topic.as_deref(), Some("weather"));
}

/// A part without a text says nothing, as in Python. .NET gives the reader an empty part.
#[tokio::test]
async fn convert_to_agent_response_update_sparse_assistant_delta_keeps_available_metadata_async() {
    let none = event("assistant.message_delta", &Value::Null);
    let sparse = event(
        "assistant.message_delta",
        &json!({ "messageId": "message-1" }),
    );
    let fake = FakeCopilot::saying([none, sparse, delta("Hello"), idle()]);
    let (parts, _) = in_time(stream(fake.agent().run("Hi"))).await.unwrap();
    assert_eq!(parts.len(), 1);
    assert_eq!(parts[0].message_id.as_deref(), Some("message-1"));
    let time = parts[0].created_at.as_deref();
    assert_eq!(time, Some("2026-01-02T03:04:05Z"));
}

#[tokio::test]
async fn streamed_assistant_events_aggregate_text_and_usage_without_duplicating_final_message_async()
 {
    let usage = json!({
        "model": "test-model",
        "inputTokens": 12,
        "outputTokens": 2,
        "cacheWriteTokens": 4,
        "cost": 3,
        "duration": 125,
    });
    let second = delta(" morning");
    let fake = FakeCopilot::saying([
        delta("Good"),
        second.clone(),
        message("Good morning"),
        event("assistant.usage", &usage),
        idle(),
    ]);
    let agent = fake.builder().id("agent").build().unwrap();
    let (parts, answer) = in_time(stream(agent.run("Hi"))).await.unwrap();
    assert_eq!(parts.len(), 3);
    assert_eq!(parts[1].text(), " morning");
    assert_eq!(parts[1].message_id.as_deref(), Some("message-1"));
    let raw = parts[1].contents[0].raw.get::<SessionEvent>().unwrap();
    assert_eq!(raw.data, second["data"]);
    assert_eq!(answer.agent_id.as_deref(), Some("agent"));
    assert_eq!(answer.response_id.as_deref(), Some("message-1"));
    assert_eq!(answer.text(), "Good morning");
    assert_eq!(answer.messages.len(), 1);
    let counts = UsageDetails::new()
        .with(UsageDetails::INPUT, 12)
        .with(UsageDetails::OUTPUT, 2)
        .with(UsageDetails::TOTAL, 14)
        .with(UsageDetails::CACHE_CREATION, 4)
        .with("cost", 3)
        .with("duration", 125);
    assert_eq!(answer.usage_details, Some(counts));
}

/// An empty message, or one without data, is no error.
#[tokio::test]
async fn convert_to_agent_response_update_assistant_message_event_when_not_streaming_handles_null_data()
 {
    let empty = json!({ "messageId": "message-1", "content": "" });
    for (data, id) in [(Value::Null, None), (empty, Some("message-1"))] {
        let fake = FakeCopilot::saying([event("assistant.message", &data), idle()]);
        let answer = in_time(fake.agent().run("Hi")).await.unwrap();
        assert_eq!(answer.text(), "");
        assert_eq!(answer.response_id.as_deref(), id);
    }
}

#[tokio::test]
async fn convert_to_agent_response_update_assistant_usage_event_preserves_reasoning_tokens() {
    for reasoning in [Some(42), Some(0), None] {
        let usage = json!({
            "model": "test-model",
            "inputTokens": 100,
            "outputTokens": 50,
            "cacheReadTokens": 25,
            "reasoningTokens": reasoning,
        });
        let part = part_of(event("assistant.usage", &usage)).await;
        let counts = part.contents[0].as_usage().unwrap();
        assert_eq!(counts.get(UsageDetails::REASONING), reasoning);
        assert_eq!(counts.get(UsageDetails::INPUT), Some(100));
        assert_eq!(counts.get(UsageDetails::OUTPUT), Some(50));
        assert_eq!(counts.get(UsageDetails::CACHE_READ), Some(25));
        assert_eq!(counts.get(UsageDetails::TOTAL), Some(150));
    }
    // An event without counts is no part.
    let fake = FakeCopilot::saying([event("assistant.usage", &Value::Null), idle()]);
    let (parts, answer) = in_time(stream(fake.agent().run("Hi"))).await.unwrap();
    assert_eq!(parts.len(), 0);
    assert_eq!(answer.usage_details, None);
}

#[tokio::test]
async fn convert_to_agent_response_update_assistant_usage_event_preserves_additional_usage_counts()
{
    let usage = json!({
        "model": "test-model",
        "cacheWriteTokens": 8,
        "cost": 3.0,
        "duration": 1250,
    });
    let part = part_of(event("assistant.usage", &usage)).await;
    let content = &part.contents[0];
    let counts = content.as_usage().unwrap();
    assert_eq!(counts.get(UsageDetails::CACHE_CREATION), Some(8));
    assert_eq!(counts.get("cost"), Some(3));
    assert_eq!(counts.get("duration"), Some(1250));
    let raw = content.raw.get::<SessionEvent>().unwrap();
    assert_eq!(raw.data, usage);
}
