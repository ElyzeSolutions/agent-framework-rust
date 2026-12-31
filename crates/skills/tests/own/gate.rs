//! Tools that need a skill first.

use std::sync::Mutex;

use agent_framework_core::types::{ChatResponse, Content, JsonMap, Message};
use agent_framework_core::{
    ChatContext, ChatOptions, ChatRequest, ChatStream, ContextProvider, Endpoint, MiddlewareFuture,
    MiddlewareSet, Next, Tool, ToolCall, ToolContext, Turn, Values,
};
use agent_framework_skills::{PreloadSkills, SkillsProvider};

use crate::{finished, skill, text};

const MISSING: &str = "Error: Tool 'move' needs the skill 'board'. Load it with `load_skill`, then call the tool again.";

/// The model and the tools of the test. It counts the tools that ran.
#[derive(Default)]
struct End(Mutex<usize>);

impl Endpoint<ChatContext> for End {
    fn call<'a>(&'a self, context: &'a mut ChatContext) -> MiddlewareFuture<'a, ChatContext> {
        context.reply = Some(ChatStream::from_response(ChatResponse::default()));
        Box::pin(std::future::ready(Ok(())))
    }
}

impl Endpoint<ToolCall> for End {
    fn call<'a>(&'a self, call: &'a mut ToolCall) -> MiddlewareFuture<'a, ToolCall> {
        *self.0.lock().unwrap() += 1;
        call.output = Some(vec![Content::text("moved")]);
        Box::pin(std::future::ready(Ok(())))
    }
}

/// One run with the parts of the gate.
struct Run(MiddlewareSet, End);

impl Run {
    async fn start(mut turn: Turn) -> Self {
        let provider = SkillsProvider::new([skill("board", "Boards.", "Text")]);
        let provider = provider
            .require_skill("Board", ["move"])
            .require_skill("unknown", ["other"]);
        provider.before_run(&mut turn).await.unwrap();
        Self(turn.take_middleware(), End::default())
    }

    async fn ask(&self, messages: impl Into<Vec<Message>>, options: ChatOptions) {
        let request = ChatRequest::new(messages.into(), options);
        let mut context = ChatContext::new(request);
        let next = Next::new(&self.0.chat, &self.1);
        next.run(&mut context).await.unwrap();
        assert!(context.reply.is_some());
    }

    async fn call(&self, tool: &str) -> String {
        self.run(new_call(tool)).await
    }

    async fn run(&self, mut call: ToolCall) -> String {
        let next = Next::new(&self.0.tool, &self.1);
        next.run(&mut call).await.unwrap();
        text(&call.output.unwrap())
    }
}

fn new_call(tool: &str) -> ToolCall {
    let schema = serde_json::json!({"type": "object"});
    let tool = Tool::with_schema(tool, "A tool.", schema, async |_: JsonMap, _| "never");
    ToolCall::new(tool, JsonMap::new(), ToolContext::default())
}

fn board() -> [Message; 2] {
    finished("1", "load_skill", "Text", Some("board"))
}

#[tokio::test]
async fn a_tool_waits_for_its_skill() {
    let run = Run::start(Turn::default()).await;
    run.ask([Message::user("Move it")], ChatOptions::default())
        .await;
    assert_eq!(run.call("move").await, MISSING);
    assert_eq!(*run.1.0.lock().unwrap(), 0);
    run.ask(board(), ChatOptions::default()).await;
    assert_eq!(run.call("move").await, "moved");
}

/// The rule for a skill that the run does not have would stop the tool for ever.
#[tokio::test]
async fn only_tools_with_a_rule_that_can_be_met_wait() {
    let run = Run::start(Turn::default()).await;
    for tool in ["other", "free"] {
        assert_eq!(run.call(tool).await, "moved");
    }
}

#[tokio::test]
async fn a_text_that_is_gone_does_not_count() {
    let run = Run::start(Turn::default()).await;
    run.ask(board(), ChatOptions::default()).await;
    run.ask([Message::user("Move it")], ChatOptions::default())
        .await;
    assert_eq!(run.call("move").await, MISSING);
}

/// The request has only the new messages then.
#[tokio::test]
async fn a_text_counts_on_when_the_service_has_the_conversation() {
    let run = Run::start(Turn::default()).await;
    let options = ChatOptions {
        conversation_id: Some("conversation".to_owned()),
        ..ChatOptions::default()
    };
    run.ask(board(), options.clone()).await;
    run.ask([Message::user("Move it")], options).await;
    assert_eq!(run.call("move").await, "moved");
}

#[tokio::test]
async fn a_text_of_an_earlier_run_or_of_the_program_counts_before_the_first_call() {
    let mut old = Turn::default();
    old.add_messages("history", board());
    let mut preloaded = Turn::default();
    preloaded.values = Values::new().with(PreloadSkills::new(["board"]));
    for turn in [old, preloaded] {
        assert_eq!(Run::start(turn).await.call("move").await, "moved");
    }
}

#[tokio::test]
async fn a_call_that_a_person_approved_runs() {
    let run = Run::start(Turn::default()).await;
    assert_eq!(run.run(new_call("move").approved()).await, "moved");
}

#[tokio::test]
async fn without_a_rule_there_is_no_middleware() {
    let mut turn = Turn::default();
    let provider = SkillsProvider::new([skill("board", "Boards.", "Text")]);
    let provider = provider.require_skill("unknown", ["move"]);
    provider.before_run(&mut turn).await.unwrap();
    let set = turn.take_middleware();
    assert!(set.chat.is_empty() && set.tool.is_empty());
}
