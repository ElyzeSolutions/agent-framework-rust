//! Tools that need a skill first.

use agent_framework_core::types::{ChatResponse, Content, JsonMap, Message, Role};
use agent_framework_core::{
    ChatContext, ChatOptions, ChatRequest, ChatStream, ContextProvider, Endpoint, GateAnswer,
    MiddlewareFuture, MiddlewareSet, Next, Session, Tool, ToolCall, ToolContext, Turn, Values,
};
use agent_framework_skills::{PreloadSkills, SkillsProvider};

use agent_framework_testkit::{FakeClient, TestAgent, answer, contents, results, say};
use serde_json::{Value, json};

use crate::{finished, skill};

const MISSING: &str = "Error: Tool 'move' needs the skill 'board'. Load it with `load_skill`, then call the tool again.";

/// The model of the test.
struct End;

impl Endpoint<ChatContext> for End {
    fn call<'a>(&'a self, context: &'a mut ChatContext) -> MiddlewareFuture<'a, ChatContext> {
        context.reply = Some(ChatStream::from_response(ChatResponse::default()));
        Box::pin(std::future::ready(Ok(())))
    }
}

/// One run with the parts of the gate.
struct Run(MiddlewareSet);

impl Run {
    async fn start(mut turn: Turn) -> Self {
        let provider = SkillsProvider::new([skill("board", "Boards.", "Text")]);
        let provider = provider
            .require_skill("Board", ["move"])
            .require_skill("unknown", ["other"]);
        provider.before_run(&mut turn).await.unwrap();
        Self(turn.take_middleware())
    }

    async fn ask(&self, messages: impl Into<Vec<Message>>, options: ChatOptions) {
        let request = ChatRequest::new(messages.into(), options);
        let mut context = ChatContext::new(request);
        let next = Next::new(&self.0.chat, &End);
        next.run(&mut context).await.unwrap();
        assert!(context.reply.is_some());
    }

    /// What the model reads: the text of the gate, or `moved` when the call passes.
    fn call(&self, tool: &str) -> String {
        let schema = json!({"type": "object"});
        let tool = Tool::with_schema(tool, "A tool.", schema, async |_: JsonMap, _| "never");
        let call = ToolCall::new(tool, JsonMap::new(), ToolContext::default());
        assert_eq!(self.0.gates.len(), 1);
        match self.0.gates[0].check(&call) {
            GateAnswer::Refuse(text) => text,
            answer => {
                assert_eq!(answer, GateAnswer::Pass);
                "moved".to_owned()
            }
        }
    }
}

fn board() -> [Message; 2] {
    finished("1", "load_skill", "Text", Some("board"))
}

#[tokio::test]
async fn a_tool_waits_for_its_skill() {
    let run = Run::start(Turn::default()).await;
    run.ask([Message::user("Move it")], ChatOptions::default())
        .await;
    assert_eq!(run.call("move"), MISSING);
    run.ask(board(), ChatOptions::default()).await;
    assert_eq!(run.call("move"), "moved");
}

/// The rule for a skill that the run does not have would stop the tool for ever.
#[tokio::test]
async fn only_tools_with_a_rule_that_can_be_met_wait() {
    let run = Run::start(Turn::default()).await;
    for tool in ["other", "free"] {
        assert_eq!(run.call(tool), "moved");
    }
}

#[tokio::test]
async fn a_text_that_is_gone_does_not_count() {
    let run = Run::start(Turn::default()).await;
    run.ask(board(), ChatOptions::default()).await;
    run.ask([Message::user("Move it")], ChatOptions::default())
        .await;
    assert_eq!(run.call("move"), MISSING);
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
    assert_eq!(run.call("move"), "moved");
}

#[tokio::test]
async fn a_text_of_an_earlier_run_or_of_the_program_counts_before_the_first_call() {
    let mut old = Turn::default();
    old.add_messages("history", board());
    let mut preloaded = Turn::default();
    preloaded.values = Values::new().with(PreloadSkills::new(["board"]));
    for turn in [old, preloaded] {
        assert_eq!(Run::start(turn).await.call("move"), "moved");
    }
}

/// The person is asked one time, after the model loaded the skill. Their yes counts also when the text of the skill is gone.
#[tokio::test]
async fn a_person_is_asked_only_after_the_skill_is_there() {
    let call = |id: &str, name: &str, arguments: Value| {
        let arguments = arguments.as_object().cloned().unwrap();
        answer(vec![Content::function_call(id, name, arguments)])
    };
    let client = FakeClient::new([
        call("1", "move", json!({})),
        call("2", "load_skill", json!({"skill_name": "board"})),
        call("3", "move", json!({})),
        say("done"),
    ]);
    let schema = json!({"type": "object"});
    let tool = Tool::with_schema("move", "Moves.", schema, async |_: JsonMap, _| "moved");
    let tool = tool.needs_approval();
    let skills = SkillsProvider::new([skill("board", "Boards.", "Text")]);
    let skills = skills
        .load_without_approval()
        .require_skill("board", ["move"]);
    let agent = TestAgent::new(&client, std::slice::from_ref(&tool)).provider(skills);
    let session = Session::new();
    let paused = agent.run(&session, ["Move it"], false).await;
    assert_eq!(client.calls(), 3);
    let last = client.requests().pop().unwrap();
    let results = results(last.messages.visible());
    assert_eq!(results[0], ("1", MISSING));
    assert_eq!(results[1].0, "2");
    let parts = contents(&paused.response().messages).into_iter();
    let requests = parts.filter(|content| content.as_approval_request().is_some());
    let requests: Vec<&Content> = requests.collect();
    assert_eq!(requests.len(), 1);
    assert_eq!(tool.call_count(), 0);

    // The agent has no history, so this run does not have the text of the skill.
    let yes = requests[0].to_approval_response(true).unwrap();
    let input = Message::new(Role::USER, vec![yes]);
    let played = agent.run(&session, [input], false).await;
    assert_eq!(played.response().text(), "done");
    assert_eq!(tool.call_count(), 1);
}

#[tokio::test]
async fn without_a_rule_there_is_no_middleware() {
    let mut turn = Turn::default();
    let provider = SkillsProvider::new([skill("board", "Boards.", "Text")]);
    let provider = provider.require_skill("unknown", ["move"]);
    provider.before_run(&mut turn).await.unwrap();
    let set = turn.take_middleware();
    assert!(set.is_empty());
}
