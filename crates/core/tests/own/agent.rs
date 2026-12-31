//! The friendly way to run an agent, and the notebook of a run.

use std::sync::{Arc, Mutex};

use agent_framework_core::types::{AgentResponse, AgentResponseUpdate, Content, JsonMap, Message};
use agent_framework_core::{
    Agent, AgentExt, AgentInfo, AgentStream, BoxFuture, ChatOptions, Delivery, ResponseStream,
    RunRequest, Session, StateId, Tool, ToolBody, ToolContext, ToolError, Turn,
};
use futures_util::StreamExt as _;
use serde_json::json;

/// Says what it got.
#[derive(Default)]
struct Parrot(AgentInfo);

impl Agent for Parrot {
    fn info(&self) -> &AgentInfo {
        &self.0
    }

    fn respond(&self, request: RunRequest) -> AgentStream {
        ResponseStream::generate(move |out| async move {
            let session = request.session.as_ref().map_or("", Session::id).to_owned();
            let input: Vec<_> = request.input.iter().map(Message::text).collect();
            let text = format!("{} in {session}, {:?}", input.join("+"), request.delivery);
            out.send(AgentResponseUpdate::text_part(text.clone())).await;
            Ok(AgentResponse::new(vec![Message::assistant(text)]))
        })
    }
}

#[tokio::test]
async fn await_gives_the_answer_and_stream_gives_the_parts() {
    let agent: Box<dyn Agent> = Box::new(Parrot::default());
    let session = Session::with_id("s");
    let answer = agent.run("Hello").session(&session).await.unwrap();
    assert_eq!(answer.text(), format!("Hello in s, {:?}", Delivery::Whole));
    let mut stream = agent
        .run(["One", "Two"])
        .options(ChatOptions::default())
        .stream();
    let first = stream.next().await.unwrap().unwrap();
    assert_eq!(
        first.text(),
        format!("One+Two in , {:?}", Delivery::Streamed)
    );
}

/// Remembers something itself, and can hold tools.
struct Keeper(AgentInfo, Vec<Tool>, Vec<StateId>);

impl Agent for Keeper {
    fn info(&self) -> &AgentInfo {
        &self.0
    }

    fn tools(&self) -> Vec<Tool> {
        self.1.clone()
    }

    fn respond(&self, _: RunRequest) -> AgentStream {
        ResponseStream::generate(|_| async { Ok(AgentResponse::default()) })
    }

    fn state_ids(&self) -> Vec<StateId> {
        let tools = self.1.iter().flat_map(Tool::state_ids);
        self.2.iter().cloned().chain(tools).collect()
    }
}

/// A tool that starts an agent.
struct Starts(Arc<dyn Agent>);

impl ToolBody for Starts {
    fn call(&self, _: JsonMap, _: ToolContext) -> BoxFuture<'_, Result<Vec<Content>, ToolError>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn agent(&self) -> Option<&Arc<dyn Agent>> {
        Some(&self.0)
    }
}

/// Holds tools, and says nothing about a memory.
struct Holder(AgentInfo, Vec<Tool>);

impl Agent for Holder {
    fn info(&self) -> &AgentInfo {
        &self.0
    }

    fn tools(&self) -> Vec<Tool> {
        self.1.clone()
    }

    fn respond(&self, _: RunRequest) -> AgentStream {
        ResponseStream::generate(|_| async { Ok(AgentResponse::default()) })
    }
}

fn asks(agent: impl Agent + 'static) -> Tool {
    let schema = json!({"type": "object"});
    Tool::from_body("ask", "Asks an agent.", schema, Starts(Arc::new(agent)))
}

#[test]
fn an_agent_names_the_memories_of_the_agents_behind_its_tools() {
    let (first, second) = (StateId::new(), StateId::new());
    let inner = Keeper(AgentInfo::default(), Vec::new(), vec![second.clone()]);
    let middle = Keeper(AgentInfo::default(), vec![asks(inner)], vec![first.clone()]);
    // A changed copy of the tool still starts the same agent.
    let tool = asks(middle).with_result_parser(|value| value);
    let outer = Holder(AgentInfo::default(), vec![tool]);
    assert_eq!(outer.state_ids(), [first, second]);
    assert!(outer.keeps_state());

    let harmless = Holder(AgentInfo::default(), vec![asks(Parrot::default())]);
    assert!(!harmless.keeps_state());
}

#[test]
fn a_memory_goes_to_one_request_only() {
    let (one, other) = (StateId::new(), StateId::new());
    assert_ne!(one, other);
    // The same memory in two places of one request.
    assert!(StateId::take_all(&[one.clone(), one.clone()]));
    assert!(!StateId::take_all(&[one, other.clone()]));
    assert!(!other.take());
}

#[test]
fn messages_of_a_provider_say_where_they_come_from() {
    let mut turn = Turn::default();
    turn.add_messages("memory", [Message::user("a")]);
    turn.add_messages_of("memory", &["old".to_owned()], [Message::user("b")]);
    let known = Message::user("c").with_property(
        "_attribution",
        json!({"source_id": "first", "origin_session_ids": ["x"]}),
    );
    turn.add_messages_of("search", &["x".to_owned(), "y".to_owned()], [known]);
    let messages = turn.context().iter().flat_map(|(_, messages)| messages);
    let marks: Vec<_> = messages
        .map(|message| message.additional_properties["_attribution"].clone())
        .collect();
    assert_eq!(
        marks,
        [
            json!({"source_id": "memory"}),
            json!({"source_id": "memory", "origin_session_ids": ["old"]}),
            json!({"source_id": "first", "origin_session_ids": ["x", "y"]}),
        ]
    );
    assert_eq!(turn.context().len(), 2, "one list for each provider");
}

#[test]
fn compaction_can_put_a_message_between_two_of_one_provider() {
    let mut turn = Turn::default();
    turn.add_messages("history", [Message::user("a"), Message::user("b")]);
    let taken = turn.take_context();
    assert_eq!(turn.context(), []);
    let [(id, messages)] = taken.try_into().unwrap();
    let [a, b] = messages.try_into().unwrap();
    let note = ("compaction".into(), vec![Message::user("note")]);
    turn.set_context(vec![(Arc::clone(&id), vec![a]), note, (id, vec![b])]);
    turn.add_messages("history", [Message::user("c")]);
    turn.add_messages("compaction", [Message::user("d")]);
    let texts = |(id, list): &(Arc<str>, Vec<Message>)| {
        let texts: Vec<_> = list.iter().map(Message::text).collect();
        format!("{id}: {}", texts.join(" "))
    };
    assert_eq!(
        turn.context().iter().map(texts).collect::<Vec<_>>(),
        [
            "history: a",
            "compaction: note",
            "history: b c",
            "compaction: d"
        ]
    );
}

/// Gets its tools later, so two agents can have each other.
struct Late(AgentInfo, Mutex<Vec<Tool>>, StateId);

impl Agent for Late {
    fn info(&self) -> &AgentInfo {
        &self.0
    }

    fn tools(&self) -> Vec<Tool> {
        self.1.lock().unwrap().clone()
    }

    fn respond(&self, _: RunRequest) -> AgentStream {
        ResponseStream::generate(|_| async { Ok(AgentResponse::default()) })
    }

    fn state_ids(&self) -> Vec<StateId> {
        let tools = self.tools();
        let tools = tools.iter().flat_map(Tool::state_ids);
        [self.2.clone()].into_iter().chain(tools).collect()
    }
}

#[test]
fn two_agents_that_have_each_other_name_both_memories() {
    let [first, second] = [(); 2].map(|()| {
        let info = AgentInfo::default();
        Arc::new(Late(info, Mutex::default(), StateId::new()))
    });
    let starts = |agent: &Arc<Late>| {
        let agent: Arc<dyn Agent> = Arc::<Late>::clone(agent);
        Tool::from_body(
            "ask",
            "Asks an agent.",
            json!({"type": "object"}),
            Starts(agent),
        )
    };
    first.1.lock().unwrap().push(starts(&second));
    second.1.lock().unwrap().push(starts(&first));
    for agent in [&first, &second] {
        // The second time is the same: nothing stays open after a search.
        for _ in 0..2 {
            let ids = agent.state_ids();
            assert!(ids.contains(&first.2) && ids.contains(&second.2));
        }
    }
    first.1.lock().unwrap().clear();
}
