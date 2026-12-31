//! Teams in which the agents give the conversation to each other.

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{AgentResponseUpdate, Content, Error, ErrorKind, Message};
use agent_framework_core::{StopToken, Tool};
use agent_framework_orchestrations::{
    AutonomousMode, HandoffAgentUserRequest, HandoffBuilder, SharedToolCalls,
};
use agent_framework_testkit::{FakeClient, Reply, answer, broken_pair, in_time, say, tool};
use agent_framework_workflows::{RequestInfo, Workflow, WorkflowEvent};

use crate::common::{done, outputs, pairs, streamed};

fn call(name: &str, id: &str) -> Content {
    Content::function_call(id, name, "{}")
}

/// The model says this and gives the conversation away.
fn gives(text: &str, target: &str, id: &str) -> Reply {
    let tool = format!("handoff_to_{target}");
    answer(vec![Content::text(text), call(&tool, id)]).into()
}

fn agent(client: &FakeClient, name: &str, tools: &[Tool]) -> ChatAgent {
    let agent = ChatAgent::builder(client.clone()).id(name).name(name);
    let agent = agent.tools(tools.to_vec()).save_each_call(true);
    agent.build().unwrap()
}

/// The agents `one` and `two` with these models. The first one starts.
fn duo(one: &FakeClient, two: &FakeClient) -> HandoffBuilder {
    let agents = [agent(one, "one", &[]), agent(two, "two", &[])];
    HandoffBuilder::new(&agents).start_agent("one")
}

/// Two models that give the conversation to each other for ever.
fn circle() -> (FakeClient, FakeClient) {
    let loops = |target: &'static str| {
        FakeClient::new((0..200).map(move |n| gives("your turn", target, &format!("c{n}"))))
    };
    (loops("two"), loops("one"))
}

fn received(client: &FakeClient, request: usize) -> Vec<Message> {
    let requests = client.requests();
    requests[request].messages.visible().cloned().collect()
}

fn texts(messages: &[Message]) -> Vec<String> {
    messages.iter().map(Message::text).collect()
}

fn questions(events: &[WorkflowEvent]) -> Vec<RequestInfo> {
    let open = events.iter().filter_map(|event| match event {
        WorkflowEvent::Request(request) => Some(request.clone()),
        _ => None,
    });
    open.collect()
}

async fn says(workflow: &Workflow, to: &RequestInfo, text: &str) -> Vec<WorkflowEvent> {
    let more = HandoffAgentUserRequest::create_response(text);
    let run = workflow.resume().answer(to.request_id.clone(), more);
    streamed(run).await
}

/// What a tool found is only for the agent that used it.
#[tokio::test]
async fn the_next_agent_does_not_see_the_tools_of_the_one_before() {
    let salary = tool("read_salary", &[], |_| "12345".to_owned());
    for shared in [SharedToolCalls::None, SharedToolCalls::WithoutHandoffs] {
        let one = FakeClient::new([
            answer(vec![call("read_salary", "secret-call")]).into(),
            gives("I looked it up.", "two", "c1"),
        ]);
        let two = FakeClient::new([say("done")]);
        let agents = [
            agent(&one, "one", std::slice::from_ref(&salary)),
            agent(&two, "two", &[]),
        ];
        let builder = HandoffBuilder::new(&agents).start_agent("one");
        let workflow = builder.shared_tool_calls(shared).build().unwrap();
        streamed(workflow.run("how much?".to_owned())).await;
        let heard = received(&two, 0);
        let all = serde_json::to_string(&heard).unwrap();
        let is_shared = shared != SharedToolCalls::None;
        assert_eq!(all.contains("12345"), is_shared);
        assert_eq!(all.contains("secret-call"), is_shared);
        assert!(!all.contains("handoff_to"));
        assert_eq!(heard[0].text(), "how much?");
        let last = heard.last().unwrap();
        assert_eq!(last.text(), "I looked it up.");
        assert_eq!(last.author_name.as_deref(), Some("one"));
    }
}

/// The person must say how it goes on, and then the agents can start again.
#[tokio::test]
async fn agents_that_go_in_circles_ask_the_person_at_the_limit() {
    let (one, two) = circle();
    let builder = duo(&one, &two).max_handoffs(3);
    // The prompts without a person do not go around the limit.
    let workflow = builder.autonomous_mode(AutonomousMode::new());
    let workflow = workflow.build().unwrap();
    let events = streamed(workflow.run("go".to_owned())).await;
    let open = questions(&events);
    assert_eq!(open.len(), 1);
    assert_eq!(&*open[0].source_executor_id, "two");
    assert_eq!((one.calls(), two.calls()), (2, 2));
    let warned = |event: &WorkflowEvent| format!("{event:?}").contains("gave the conversation");
    assert!(events.iter().any(warned));

    let events = says(&workflow, &open[0], "stop that").await;
    assert_eq!(questions(&events).len(), 1);
    assert_eq!(one.calls() + two.calls(), 8);
    let last = received(&two, 2);
    assert_eq!(broken_pair(&last), None);
    assert!(texts(&last).contains(&"stop that".to_owned()));
}

/// The usual limit comes before the limit of the rounds of a workflow, and no limit means the one of the workflow.
#[tokio::test]
async fn the_usual_limit_ends_a_circle() {
    let (one, two) = circle();
    let workflow = duo(&one, &two).build().unwrap();
    let events = streamed(workflow.run("go".to_owned())).await;
    assert_eq!(questions(&events).len(), 1);
    assert_eq!(one.calls() + two.calls(), 51);

    let (one, two) = circle();
    let builder = duo(&one, &two).max_handoffs(None).max_iterations(20);
    let run = builder.build().unwrap().run("go".to_owned());
    let error = in_time(run).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::WorkflowConvergence);
}

#[tokio::test]
async fn a_stop_reaches_the_agent_that_has_the_conversation() {
    let one = FakeClient::new([gives("", "two", "c1")]);
    let two = FakeClient::new([Reply::Silent(Vec::new())]);
    let workflow = duo(&one, &two).build().unwrap();
    let token = StopToken::new();
    let run = workflow.run("go".to_owned()).stop(&token);
    let stop = async {
        while two.open_requests() == 0 {
            tokio::task::yield_now().await;
        }
        token.stop("enough");
    };
    let (result, ()) = in_time(async { tokio::join!(run.into_future(), stop) }).await;
    assert_eq!(result.unwrap_err().kind(), ErrorKind::Cancelled);
    assert_eq!(two.open_requests(), 0);
}

/// The next input starts a new turn, and the failed handoff is forgotten.
#[tokio::test]
async fn a_failure_ends_the_run_and_the_team_can_go_on() {
    let one = FakeClient::new([gives("", "two", "c1"), say("hello again").into()]);
    let failure = Error::new(ErrorKind::ChatClient, "no service");
    let two = FakeClient::new([Reply::from(failure)]);
    let workflow = duo(&one, &two).build().unwrap();
    let error = in_time(workflow.run("go".to_owned())).await.unwrap_err();
    assert!(error.to_string().contains("no service"), "{error}");
    let events = streamed(workflow.run("again".to_owned())).await;
    let said = pairs(&[("one", "hello again")]);
    assert_eq!(outputs(&events), said);
}

/// Each part of the stream has the name of its agent.
#[tokio::test]
async fn the_stream_says_who_speaks() {
    let one = FakeClient::new([gives("one speaks", "two", "c1")]);
    let two = FakeClient::new([say("two speaks")]);
    let workflow = duo(&one, &two).build().unwrap();
    let events = streamed(workflow.run("go".to_owned())).await;
    let mut speakers = Vec::new();
    for event in &events {
        if let WorkflowEvent::Output { executor_id, data } = event {
            let update: AgentResponseUpdate = data.get().unwrap();
            if !update.text().is_empty() {
                let author = update.author_name.clone().unwrap();
                assert_eq!(author, **executor_id);
                speakers.push((author, update.text()));
            }
        }
    }
    let expected = pairs(&[("one", "one speaks"), ("two", "two speaks")]);
    assert_eq!(speakers, expected);
}

#[tokio::test]
async fn an_empty_answer_ends_the_conversation_and_a_new_input_goes_on() {
    let one = FakeClient::new([say("first"), say("second")]);
    let two = FakeClient::default();
    let workflow = duo(&one, &two).build().unwrap();
    let events = streamed(workflow.run("go".to_owned())).await;
    let open = questions(&events);
    let end = HandoffAgentUserRequest::terminate();
    let run = workflow.resume().answer(open[0].request_id.clone(), end);
    let result = done(run).await;
    assert!(result.requests().is_empty() && workflow.open_requests().is_empty());
    assert_eq!(one.calls(), 1);
    streamed(workflow.run("more".to_owned())).await;
    assert_eq!(texts(&received(&one, 1)), ["go", "first", "more"]);
}

/// The person writes something new while a tool waits for a yes. The agent that waits hears it after its tool.
#[tokio::test]
async fn an_agent_hears_later_what_was_said_while_its_tool_waited() {
    let mail = tool("send_mail", &[], |_| "sent".to_owned()).needs_approval();
    let one = FakeClient::new([gives("", "two", "c1"), say("I am one").into()]);
    let two = FakeClient::new([
        answer(vec![call("send_mail", "mail")]),
        say("mail is sent"),
        say("I know"),
    ]);
    let agents = [
        agent(&one, "one", &[]),
        agent(&two, "two", std::slice::from_ref(&mail)),
    ];
    let builder = HandoffBuilder::new(&agents).start_agent("one");
    let workflow = builder.build().unwrap();
    let events = streamed(workflow.run("write to Ada".to_owned())).await;
    let approval = questions(&events).remove(0);
    streamed(workflow.run("are you there?".to_owned())).await;
    assert_eq!((one.calls(), two.calls()), (2, 1));

    let question: Content = approval.data.get().unwrap();
    let yes = question.to_approval_response(true).unwrap();
    let run = workflow.resume().answer(approval.request_id, yes);
    let events = streamed(run).await;
    assert_eq!(mail.call_count(), 1);
    let last = received(&two, 1);
    assert_eq!(broken_pair(&last), None);
    let open = questions(&events);
    says(&workflow, &open[0], "good").await;
    let last = received(&two, 2);
    assert_eq!(broken_pair(&last), None);
    let last = texts(&last);
    let place = |text: &str| last.iter().position(|one| one == text).unwrap();
    assert!(place("mail is sent") < place("are you there?"));
    assert!(place("are you there?") < place("I am one"));
    assert!(place("I am one") < place("good"));
}

#[tokio::test]
async fn the_model_reads_when_to_choose_an_agent() {
    let one = FakeClient::new([say("hi")]);
    let builder = duo(&one, &FakeClient::default());
    let builder = builder.handoff_when("one", "two", "for old questions");
    let builder = builder.handoff_when("one", "two", "for refunds");
    streamed(builder.build().unwrap().run("go".to_owned())).await;
    let tools = &one.requests()[0].options.tools;
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0].spec().description, "for refunds");
    assert_eq!(
        one.requests()[0].options.allow_multiple_tool_calls,
        Some(false)
    );
}

#[test]
fn a_setting_for_an_unknown_agent_is_an_error() {
    let builder = || duo(&FakeClient::default(), &FakeClient::default());
    let mode = AutonomousMode::new;
    for builder in [
        builder().start_agent("three"),
        builder().handoff("three", ["one"]),
        builder().handoff("one", ["three"]),
        builder().autonomous_mode(mode().only(["three"])),
        builder().autonomous_mode(mode().prompt_of("three", "go on")),
        builder().autonomous_mode(mode().turn_limit_of("three", 1)),
    ] {
        let error = builder.build().unwrap_err();
        assert!(error.message().contains("'three'"), "{error}");
    }
}

/// The provider gave both calls the same id. The first one decides, as with two different ids.
#[tokio::test]
async fn two_handoffs_with_one_id_still_move_the_conversation() {
    for ids in [["c1", "c2"], ["c1", "c1"]] {
        let both = vec![
            call("handoff_to_two", ids[0]),
            call("handoff_to_three", ids[1]),
        ];
        let one = FakeClient::new([answer(both)]);
        let (two, three) = (
            FakeClient::new([say("I am two")]),
            FakeClient::new([say("I am three")]),
        );
        let agents = [
            agent(&one, "one", &[]),
            agent(&two, "two", &[]),
            agent(&three, "three", &[]),
        ];
        let builder = HandoffBuilder::new(&agents).start_agent("one");
        streamed(builder.build().unwrap().run("Hello".to_owned())).await;
        assert_eq!((two.calls(), three.calls()), (1, 0), "{ids:?}");
    }
}
