//! Compaction of the messages that an agent sends.

use std::sync::Arc;

use agent_framework_agent::{ChatAgent, SessionHistory};
use agent_framework_compaction::{
    AgentTriggeredCompactionStrategy, SKILL_CONTEXT_NAME_KEY, SlidingWindowStrategy,
    ToolResultCompactionStrategy, TruncationStrategy, UnloadSkillsCompactionStrategy,
};
use agent_framework_core::transcript::Tokenizer;
use agent_framework_core::types::{Content, JsonMap, Message, Role};
use agent_framework_core::{
    Agent, AgentExt, ChatOptions, Compaction, History, HistoryStore, MiddlewareSet, RunEvent,
    RunRequest, Session, ToolCall, from_fn,
};
use agent_framework_skills::{
    InlineSkill, InlineSkillResource, SKILL_CONTEXT_NAME, SkillFrontmatter, SkillsProvider,
};
use agent_framework_testkit::{
    Events, FakeClient, answer, contents, describe, in_time, results, saved_history, say, tool,
};
use serde_json::json;

use crate::support::{assistant, map, play};

/// Counts each text as this number.
struct Fixed(u64);

impl Tokenizer for Fixed {
    fn count(&self, _: &str) -> u64 {
        self.0
    }
}

fn truncation() -> Compaction {
    Compaction::new(TruncationStrategy::new(1, 1).unwrap())
}

fn counted(compaction: Compaction, tokens: u64) -> Compaction {
    Compaction {
        tokenizer: Some(Arc::new(Fixed(tokens))),
        ..compaction
    }
}

fn window() -> Compaction {
    counted(Compaction::new(SlidingWindowStrategy::new(2).unwrap()), 9)
}

/// Sends a question and an answer to an agent with these settings: of the client, of the agent, and of the run. Gives the roles that
/// the model sees, and the tokens before and after the compaction. In Python each message has its count.
async fn sent(client: Compaction, agent: Compaction, run: Compaction) -> (Vec<Role>, u64, u64) {
    let model = FakeClient::default();
    let agent = ChatAgent::builder(model.clone())
        .tool_loop(|config| {
            config.is_enabled = false;
            config.compaction = client;
        })
        .compaction(agent);
    let agent = agent.build().unwrap();
    let events = Events::new();
    let mut request = RunRequest::new([Message::user("Hello"), assistant("Previous response")]);
    request.compaction = run;
    request.observer = Some(Arc::new(events.clone()));
    in_time(agent.respond(request).finish()).await.unwrap();
    let requests = model.requests();
    let roles = requests[0].messages.visible().map(|one| one.role.clone());
    let counts = events.all().into_iter().find_map(|event| match event {
        RunEvent::CompactionEnded { before, after, .. } => Some((before, after)),
        _ => None,
    });
    let (before, after) = counts.unwrap();
    (roles.collect(), before, after)
}

#[tokio::test]
async fn test_chat_agent_compaction_overrides_client_defaults() {
    let sent = sent(counted(truncation(), 5), window(), Compaction::default()).await;
    assert_eq!(sent, (vec![Role::USER, Role::ASSISTANT], 9 + 9, 9 + 9));
}

#[tokio::test]
async fn test_chat_agent_uses_client_compaction_defaults_when_agent_unset() {
    let nothing = Compaction::default;
    let (roles, ..) = sent(truncation(), nothing(), nothing()).await;
    assert_eq!(roles, [Role::ASSISTANT]);
}

#[tokio::test]
async fn test_chat_agent_run_level_compaction_and_tokenizer_override_agent_defaults() {
    let run = counted(truncation(), 23);
    let sent = sent(Compaction::default(), window(), run).await;
    assert_eq!(sent, (vec![Role::ASSISTANT], 23 + 23, 23));
}

#[tokio::test]
async fn test_agent_triggered_compaction_applies_before_next_model_call() {
    for is_streamed in [false, true] {
        let rule = TruncationStrategy::new(2, 2).unwrap();
        let rule = rule.preserve_first_user_group(true);
        let strategy = AgentTriggeredCompactionStrategy::new(rule).unwrap();
        let tool = strategy.tool().clone();
        let arguments = r#"{"reason": "planning complete"}"#;
        let call = Content::function_call("compact-1", tool.name(), arguments);
        let client = FakeClient::new([answer(vec![call]), say("done")]);
        let agent = ChatAgent::builder(client.clone())
            .tools(tool)
            .compaction(Compaction::new(strategy));
        let agent = agent.build().unwrap();
        let input = [
            Message::user("original task"),
            assistant("obsolete planning detail"),
            Message::user("plan"),
        ];
        let answer = play(agent.run(input), is_streamed).await.unwrap();
        assert_eq!(answer.text(), "done");
        let sent = client.requests();
        let sent: Vec<_> = sent
            .iter()
            .map(|request| describe(request.messages.visible()))
            .collect();
        let first = [
            "user:text:original task",
            "assistant:text:obsolete planning detail",
            "user:text:plan",
        ];
        let second = [
            "user:text:original task",
            "user:text:plan",
            "assistant:function_call:compact-1",
            "tool:function_result:compact-1",
        ];
        assert_eq!(sent, [first.to_vec(), second.to_vec()]);
    }
}

/// An earlier load of this skill.
fn loaded(skill: &str) -> [Message; 2] {
    let call_id = format!("load-{skill}");
    let arguments = json!({"skill_name": skill}).to_string();
    let call = Content::function_call(&call_id, "load_skill", arguments);
    let mut result = Content::function_result(&call_id, format!("{skill} instructions"));
    let key = SKILL_CONTEXT_NAME_KEY.to_owned();
    result.additional_properties.insert(key, json!(skill));
    [
        Message::new(Role::ASSISTANT, vec![call]),
        Message::tool(vec![result]),
    ]
}

#[tokio::test]
async fn test_unload_skills_uses_middleware_rewritten_selection() {
    let strategy = AgentTriggeredCompactionStrategy::new(UnloadSkillsCompactionStrategy::new());
    let strategy = strategy.unwrap();
    let tool = strategy.tool().clone();
    let name = tool.name().to_owned();
    let rewrite = from_fn(move |call: &mut ToolCall, next| {
        let is_unload = call.tool().name() == name;
        Box::pin(async move {
            if is_unload {
                call.arguments = map(json!({"skill_name": "excel"}));
            }
            next.run(call).await?;
            if is_unload {
                let output = call.output.as_mut().unwrap();
                output.push(Content::text("middleware note"));
            }
            Ok(())
        })
    });
    let call = Content::function_call("unload-1", tool.name(), r#"{"skill_name": "pdf"}"#);
    let client = FakeClient::new([answer(vec![call]), say("done")]);
    let agent = ChatAgent::builder(client.clone())
        .tools(tool)
        .compaction(Compaction::new(strategy))
        .middleware(MiddlewareSet::new().with_tool(rewrite));
    let agent = agent.build().unwrap();
    let mut input = vec![Message::user("work")];
    input.extend(loaded("pdf"));
    input.extend(loaded("excel"));
    input.push(Message::user("unload the selected skill"));
    let answer = in_time(agent.run(input)).await.unwrap();
    assert_eq!(answer.text(), "done");
    let sent = client.requests();
    let contents = contents(sent[1].messages.visible()).into_iter();
    let calls = contents.filter_map(|one| Some(one.as_function_call()?.call_id.as_str()));
    assert_eq!(calls.collect::<Vec<_>>(), ["load-pdf", "unload-1"]);
}

fn skill(name: &str) -> InlineSkill {
    let about = SkillFrontmatter::new(name, format!("{name} skill")).unwrap();
    let text = format!("{name} resource content");
    let resource = InlineSkillResource::text(format!("{name}-reference"), text).unwrap();
    let skill = InlineSkill::new(about, format!("{name} instructions"));
    skill.with_resource(resource).unwrap()
}

/// Reads the skill `pdf` with this tool, which a middleware can turn into `excel`, and unloads one of the two.
async fn read_then_unload(is_streamed: bool, reader: &'static str, unload: &str, is_changed: bool) {
    let strategy = AgentTriggeredCompactionStrategy::new(UnloadSkillsCompactionStrategy::new());
    let strategy = strategy.unwrap();
    let provider = SkillsProvider::new([skill("pdf"), skill("excel")]);
    let provider = provider.load_without_approval().read_without_approval();
    let is_resource = reader == "read_skill_resource";
    let rewrite = from_fn(move |call: &mut ToolCall, next| {
        if is_changed && call.tool().name() == reader {
            call.arguments
                .insert("skill_name".to_owned(), json!("EXCEL"));
            if is_resource {
                let name = json!("excel-reference");
                call.arguments.insert("resource_name".to_owned(), name);
            }
        }
        Box::pin(async move { next.run(call).await })
    });
    let mut arguments: JsonMap = map(json!({"skill_name": "pdf"}));
    if is_resource {
        arguments.insert("resource_name".to_owned(), json!("pdf-reference"));
    }
    let load = Content::function_call("load-1", reader, arguments.clone());
    let chosen: JsonMap = map(json!({"skill_name": unload}));
    let unload_call = Content::function_call("unload-1", strategy.tool().name(), chosen);
    let client = FakeClient::new([answer(vec![load]), answer(vec![unload_call]), say("done")]);
    let agent = ChatAgent::builder(client.clone())
        .tools(strategy.tool().clone())
        .provider(provider)
        .middleware(MiddlewareSet::new().with_tool(rewrite))
        .compaction(Compaction::new(strategy))
        .options(&ChatOptions {
            store: Some(false),
            ..ChatOptions::default()
        });
    let agent = agent.build().unwrap();
    let run = agent.run("Read a skill, then unload the selected skill.");
    let end = play(run, is_streamed).await.unwrap();
    assert_eq!(end.messages.last().unwrap().text(), "done");
    let sent = client.requests();
    assert_eq!(sent.len(), 3);

    let real = if is_changed { "excel" } else { "pdf" };
    let shown = contents(sent[1].messages.visible());
    let call = shown.iter().find_map(|one| one.as_function_call()).unwrap();
    assert_eq!(call.arguments_map(), arguments);
    let content = shown.iter().find(|one| one.as_function_result().is_some());
    let content = content.unwrap();
    let result = content.as_function_result().unwrap();
    assert_eq!(result.exception, None);
    assert_eq!(
        content.additional_properties[SKILL_CONTEXT_NAME],
        json!(real)
    );
    let text = result.text();
    let expected = if is_resource {
        format!("{real} resource content")
    } else {
        format!("{real} instructions")
    };
    assert!(text.contains(&expected), "{text}");

    let last = describe(sent[2].messages.visible());
    let has = |part: &str| last.iter().any(|one| one == part);
    assert_eq!(has("assistant:function_call:load-1"), unload != real);
    assert_eq!(has("tool:function_result:load-1"), unload != real);
    assert!(has("assistant:function_call:unload-1"));
    assert!(has("tool:function_result:unload-1"));
}

#[tokio::test]
async fn test_unload_skills_uses_effective_loaded_skill_identity() {
    for reader in ["load_skill", "read_skill_resource"] {
        for unload in ["pdf", "excel"] {
            for (is_streamed, is_changed) in
                [(false, false), (false, true), (true, false), (true, true)]
            {
                read_then_unload(is_streamed, reader, unload, is_changed).await;
            }
        }
    }
}

/// The answer has what the run said. The history has the summary too, in front of the messages that it replaces.
#[tokio::test]
async fn test_agent_run_returns_and_persists_compaction_summaries() {
    for is_streamed in [false, true] {
        let weather = tool("lookup_weather", &["location"], |values| {
            format!("Weather in {}: sunny", values["location"].as_str().unwrap())
        });
        let call = |call_id: &str, place: &str| {
            let arguments = json!({"location": place}).to_string();
            answer(vec![Content::function_call(
                call_id,
                "lookup_weather",
                arguments,
            )])
        };
        let client = FakeClient::new([
            call("call_1", "London"),
            call("call_2", "Paris"),
            say("done"),
        ]);
        let store = SessionHistory::new().skip_excluded();
        let agent = ChatAgent::builder(client)
            .tools(weather)
            .compaction(Compaction::new(ToolResultCompactionStrategy::new(1)))
            .provider(History::new(store.clone()));
        let agent = agent.build().unwrap();
        let session = Session::new();
        let run = agent
            .run("What is the weather in London?")
            .session(&session);
        let answer = play(run, is_streamed).await.unwrap();
        let expected = [
            ("call_1", "Weather in London: sunny"),
            ("call_2", "Weather in Paris: sunny"),
        ];
        assert_eq!(results(&answer.messages), expected);

        let summary = "assistant:text:[Tool results: lookup_weather: Weather in London: sunny]";
        let rest = [
            "assistant:function_call:call_2",
            "tool:function_result:call_2",
            "assistant:text:done",
        ];
        let question = "user:text:What is the weather in London?";
        let hidden = [
            "assistant:function_call:call_1",
            "tool:function_result:call_1",
        ];
        let all = [&[question, summary][..], &hidden, &rest].concat();
        assert_eq!(describe(&saved_history(&session)), all);
        // The next turn gets the summary, and not what it replaces.
        let loaded = store.load(&session).await.unwrap();
        assert_eq!(
            describe(&loaded),
            [&[question, summary][..], &rest].concat()
        );
    }
}
