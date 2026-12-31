//! An executor with an agent inside and a turn of its own.

use std::sync::Arc;

use agent_framework_core::types::{AgentResponse, Content, JsonMap, Message, Result};
use agent_framework_testkit::{AgentReply, ScriptedAgent, in_time};
use agent_framework_workflows::{
    AgentContext, AgentExecutor, AgentExecutorRequest, AgentHost, CheckpointStorage as _,
    InMemoryCheckpointStorage, Workflow, WorkflowBuilder,
};

/// Runs the agent until it says "done". Each other answer goes back to it.
async fn until_done(host: AgentHost, ctx: AgentContext) -> Result<()> {
    while let Some(answer) = host.run(&ctx).await? {
        host.remember(host.take_waiting());
        host.remember(answer.messages.iter().cloned());
        if answer.text() == "done" {
            break;
        }
        host.add([Message::user(format!("after {}", answer.text()))]);
    }
    Ok(())
}

fn workflow(agent: &Arc<ScriptedAgent>, storage: &Arc<InMemoryCheckpointStorage>) -> Workflow {
    let agent: Arc<ScriptedAgent> = Arc::clone(agent);
    let executor = AgentExecutor::new(agent).on_turn(until_done);
    let storage: Arc<InMemoryCheckpointStorage> = Arc::clone(storage);
    let builder = WorkflowBuilder::new(executor.build().unwrap()).name("turns");
    builder.checkpoints(storage).build().unwrap()
}

fn asks_first(run: usize) -> AgentReply {
    match run {
        1 => {
            let call = Content::function_call("call-1", "send_mail", "{}");
            vec![Content::approval_request("ask-1", call)].into()
        }
        2 => "almost".into(),
        _ => "done".into(),
    }
}

fn texts(answers: &[AgentResponse]) -> Vec<String> {
    answers.iter().map(AgentResponse::text).collect()
}

/// The own turn also comes after the answer to a question of the agent, and in another process.
#[tokio::test]
async fn an_own_turn_goes_on_after_an_answer_and_a_restart() {
    let agent = ScriptedAgent::new("worker", |run, _| asks_first(run));
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let first = in_time(workflow(&agent, &storage).run("go".to_owned()));
    let first = first.await.unwrap();
    let question: Content = first.requests()[0].data.get().unwrap();
    assert_eq!(
        texts(&first.outputs::<AgentResponse>()),
        Vec::<String>::new()
    );

    let saved = storage.latest("turns").await.unwrap().unwrap();
    let answer = question.to_approval_response(true).unwrap();
    let again = workflow(&agent, &storage);
    let run = again.resume().checkpoint(saved.checkpoint_id.as_str());
    let run = run.answer(first.requests()[0].request_id.as_str(), answer);
    let result = in_time(run).await.unwrap();
    assert_eq!(texts(&result.outputs()), ["almost", "done"]);
    assert_eq!(agent.runs(), 3);
    assert_eq!(agent.last_input()[0].text(), "after almost");
}

/// An own handler can use the host, and a reset forgets everything.
#[tokio::test]
async fn an_own_handler_resets_the_agent() {
    let agent = ScriptedAgent::saying("worker", "yes");
    let inner: Arc<ScriptedAgent> = Arc::clone(&agent);
    let (build, host) = AgentExecutor::new(inner).parts().unwrap();
    let own = host.clone();
    let build = build.on(move |forget: bool, _: AgentContext| {
        let host = own.clone();
        async move {
            if forget {
                host.reset();
            }
            Ok(())
        }
    });
    let executor = build.build().unwrap();
    let workflow = WorkflowBuilder::new(&executor).build().unwrap();
    let quiet = AgentExecutorRequest {
        messages: vec![Message::user("remember me")],
        should_respond: false,
    };
    in_time(workflow.run(quiet)).await.unwrap();
    assert_eq!(host.waiting().len(), 1);
    in_time(workflow.run(true)).await.unwrap();
    assert_eq!(host.waiting(), Vec::<Message>::new());
    in_time(workflow.run("hello".to_owned())).await.unwrap();
    assert_eq!(agent.inputs(), [["hello"]]);
}

/// An agent on another machine can ask with a text. Its id is a field that only JSON shows.
#[tokio::test]
async fn a_text_with_an_id_is_a_question() {
    let question = |id: serde_json::Value| {
        let fields = [
            ("type", "text".into()),
            ("text", "What is your name?".into()),
            ("user_input_request", true.into()),
            ("id", id),
        ];
        let fields = fields.map(|(name, value)| (name.to_owned(), value));
        Content::from_json(JsonMap::from_iter(fields)).unwrap()
    };
    let ask = question("ask-1".into());
    let agent = ScriptedAgent::new("remote", move |run, _| match run {
        1 => AgentReply::from(vec![ask.clone()]),
        _ => "done".into(),
    });
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let first = in_time(workflow(&agent, &storage).run("go".to_owned()));
    assert_eq!(first.await.unwrap().requests()[0].request_id, "ask-1");
    // The id is still there after a restart.
    let saved = storage.latest("turns").await.unwrap().unwrap();
    let other = workflow(&agent, &storage);
    let answer = other.resume().checkpoint(saved.checkpoint_id);
    let last = in_time(answer.answer("ask-1", Content::text("Alice"))).await;
    assert_eq!(texts(&last.unwrap().outputs::<AgentResponse>()), ["done"]);
    assert_eq!(agent.inputs()[1], ["Alice"]);

    for no_id in ["".into(), serde_json::Value::Null, 7.into()] {
        let agent = ScriptedAgent::saying("remote", vec![question(no_id)]);
        let failed = in_time(workflow(&agent, &storage).run("go".to_owned())).await;
        assert!(failed.is_err());
    }
}
