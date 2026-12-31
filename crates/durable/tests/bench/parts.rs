//! Small executors and agents for the tests.

use std::collections::HashSet;
use std::hash::Hash;
use std::sync::{Arc, Mutex};

use agent_framework_agent::ChatAgent;
use agent_framework_core::Agent;
use agent_framework_core::types::{AgentResponse, Content, Message, Role};
use agent_framework_testkit::{FakeClient, in_time, say};
use agent_framework_workflows::{
    AgentExecutor, AgentExecutorResponse, Context, DataType, DataValue, Executor, Workflow,
    WorkflowBuilder,
};
use serde_json::{Value, json};

/// What the executors of a test saw. Each step makes its workflow new, so a test keeps its notes outside.
#[derive(Clone, Default)]
pub struct Notes(Arc<Mutex<Vec<String>>>);

impl Notes {
    pub fn add(&self, text: impl Into<String>) {
        self.0.lock().unwrap().push(text.into());
    }

    pub fn all(&self) -> Vec<String> {
        self.0.lock().unwrap().clone()
    }

    pub fn sorted(&self) -> Vec<String> {
        let mut all = self.all();
        all.sort();
        all
    }
}

/// Sends its text on with its own name behind it.
pub fn relay(id: &str) -> Executor {
    let name = id.to_owned();
    let run = move |text: String, ctx: Context<String>| {
        let name = name.clone();
        async move {
            ctx.send(format!("{text}>{name}"));
            Ok(())
        }
    };
    Executor::function(id, run).unwrap()
}

/// Sends the same text on.
pub fn pass(id: &str) -> Executor {
    let run = |text: String, ctx: Context<String>| async move {
        ctx.send(text);
        Ok(())
    };
    Executor::function(id, run).unwrap()
}

/// Gives its text as an output.
pub fn sink(id: &str) -> Executor {
    let run = |text: String, ctx: Context<(), String>| async move {
        ctx.output(text);
        Ok(())
    };
    Executor::function(id, run).unwrap()
}

/// Joins a list of texts to one output.
pub fn join(id: &str) -> Executor {
    let run = |texts: Vec<String>, ctx: Context<(), String>| async move {
        ctx.output(texts.join("+"));
        Ok(())
    };
    Executor::function(id, run).unwrap()
}

/// Asks the outside with this id, and gives the answer as an output.
pub fn asker(id: &str, request: &str) -> Executor {
    let request = request.to_owned();
    Executor::builder(id)
        .on(move |text: String, ctx: Context<(), String>| {
            let request = request.clone();
            async move {
                ctx.ask_with_id::<String, String>(&request, text);
                Ok(())
            }
        })
        .on_answer(
            |question: String, answer: String, ctx: Context<(), String>| async move {
                ctx.output(format!("{question}={answer}"));
                Ok(())
            },
        )
        .build()
        .unwrap()
}

/// A workflow with one executor.
pub fn single(name: &str, executor: &Executor) -> Workflow {
    WorkflowBuilder::new(executor).name(name).build().unwrap()
}

/// An agent whose model gives these answers. The answers go on over all steps of a test.
pub fn agent(name: &str, client: &FakeClient) -> Arc<dyn Agent> {
    let agent = ChatAgent::builder(client.clone()).name(name).build();
    Arc::new(agent.unwrap())
}

/// The agent as an executor with its name as the id.
pub fn node(name: &str, client: &FakeClient) -> Executor {
    AgentExecutor::new(agent(name, client))
        .id(name)
        .build()
        .unwrap()
}

/// A model that gives these texts one after the other.
pub fn model(texts: &[&str]) -> FakeClient {
    FakeClient::new(texts.iter().map(|text| say(*text)))
}

/// The texts that the model got in each call, with their roles.
pub fn seen(client: &FakeClient) -> Vec<Vec<String>> {
    let calls = client.requests();
    let text = |message: &Message| format!("{}:{}", message.role, message.text());
    calls
        .iter()
        .map(|call| call.messages.visible().map(text).collect())
        .collect()
}

/// A question for a permission, as an agent gives it.
pub fn permission(id: &str, call: &str) -> Content {
    let call = Content::function_call(call, "delete_file", "{}");
    Content::approval_request(id, call)
}

pub fn assistant(text: &str) -> Message {
    Message::new(Role::ASSISTANT, vec![Content::text(text)])
}

/// Sends its own id some times, to one executor or along its edges.
pub fn emitter(id: &str, target: Option<&str>, times: usize) -> Executor {
    let (name, target) = (id.to_owned(), target.map(str::to_owned));
    let run = move |_: String, ctx: Context<String>| {
        let (name, target) = (name.clone(), target.clone());
        async move {
            for _ in 0..times {
                match &target {
                    Some(target) => ctx.send_to(target, name.clone()),
                    None => ctx.send(name.clone()),
                }
            }
            Ok(())
        }
    };
    Executor::function(id, run).unwrap()
}

/// Notes each message with its sources: `sink:left+right<left,right`. The part before the `<` is also its output.
pub fn noted(id: &str, notes: &Notes) -> Executor {
    let note = |notes: Notes| {
        move |text: String, ctx: &Context<(), String>| {
            let text = format!("{}:{text}", ctx.executor_id());
            notes.add(format!("{text}<{}", ctx.source_ids().join(",")));
            assert_eq!(ctx.source_id().is_ok(), ctx.source_ids().len() == 1);
            ctx.output(text);
        }
    };
    let (one, many) = (note(notes.clone()), note(notes.clone()));
    Executor::builder(id)
        .on(move |text: String, ctx: Context<(), String>| {
            one(text, &ctx);
            async { Ok(()) }
        })
        .on(move |texts: Vec<String>, ctx: Context<(), String>| {
            many(texts.join("+"), &ctx);
            async { Ok(()) }
        })
        .build()
        .unwrap()
}

/// Runs a workflow in the memory and in the scheduler, and checks that its executors noted the same.
pub async fn both(
    make: impl Fn(&Notes) -> Workflow + Send + Sync + 'static,
) -> (Vec<String>, super::Bench, super::Turn) {
    let (core, durable) = (Notes::default(), Notes::default());
    let workflow = make(&core);
    in_time(workflow.run("go".to_owned())).await.unwrap();
    let kept = durable.clone();
    let mut bench = super::Bench::new(move || make(&kept));
    let turn = bench.run(workflow.name(), "root", json!("go")).await;
    assert_eq!(durable.sorted(), core.sorted());
    bench.same_after_restart("root", &turn).await;
    (durable.all(), bench, turn)
}

/// What an agent gives to the next executor.
pub fn answer_of(
    id: impl Into<String>,
    answer: AgentResponse,
    talk: Vec<Message>,
) -> AgentExecutorResponse {
    AgentExecutorResponse {
        executor_id: id.into(),
        agent_response: answer,
        full_conversation: talk,
    }
}

/// Sends the answer of an agent with these messages as its conversation.
pub fn history(id: &str, messages: Vec<Message>) -> Executor {
    let name = id.to_owned();
    let run = move |_: String, ctx: Context<AgentExecutorResponse>| {
        let answer = AgentResponse::new(messages.clone());
        ctx.send(answer_of(&name, answer, messages.clone()));
        async { Ok(()) }
    };
    Executor::function(id, run).unwrap()
}

/// Adds its own message to a conversation and sends it on.
pub fn branch(id: &str) -> Executor {
    let own = id.to_owned();
    let run = move |prior: AgentExecutorResponse, ctx: Context<AgentExecutorResponse>| {
        let message = with_id(&own, Some(&own));
        let mut talk = prior.full_conversation;
        talk.push(message.clone());
        ctx.send(answer_of(&own, message.into(), talk));
        async { Ok(()) }
    };
    Executor::function(id, run).unwrap()
}

/// An answer with this text and this public id.
pub fn with_id(text: &str, id: Option<&str>) -> Message {
    let mut message = Message::assistant(text);
    message.message_id = id.map(Into::into);
    message
}

/// The ids of the messages in a request to an agent.
pub fn wire_ids(request: &Value) -> Vec<&str> {
    let ids = request["contextMessageIds"]
        .as_array()
        .into_iter()
        .flatten();
    ids.map(|id| id.as_str().unwrap()).collect()
}

/// The texts of the messages in a request to an agent.
pub fn wire_texts(request: &Value) -> Vec<String> {
    let messages = request["contextMessages"].clone();
    let messages: Vec<Message> = serde_json::from_value(messages).unwrap();
    messages.iter().map(Message::text).collect()
}

/// So many different values are there.
pub fn different<T: Eq + Hash>(values: impl IntoIterator<Item = T>) -> usize {
    values.into_iter().collect::<HashSet<T>>().len()
}

/// A workflow that asks for an answer of this type, and takes all values that pass. Its output is the answer.
pub fn gate(kind: &DataType, notes: &Notes) -> Workflow {
    let (kind, notes) = (kind.clone(), notes.clone());
    let gate = Executor::builder("gate")
        .on(move |_: String, ctx: Context<(), Value>| {
            ctx.ask_value(
                "approval",
                DataValue::new("decision".to_owned()),
                kind.clone(),
            );
            async { Ok(()) }
        })
        .on_answer(
            move |question: String, answer: Value, ctx: Context<(), Value>| {
                assert_eq!(
                    (question.as_str(), ctx.request_id()),
                    ("decision", Some("approval"))
                );
                notes.add(answer.to_string());
                ctx.output(answer);
                async { Ok(()) }
            },
        );
    single("typed", &gate.build().unwrap())
}

/// Two executors that ask at the same time. The first one asks again after its answer.
pub fn siblings(notes: &Notes) -> Workflow {
    let seed = pass("seed");
    let note = notes.clone();
    let first = Executor::builder("a")
        .on(|_: String, ctx: Context<(), String>| {
            ctx.ask_with_id::<String, String>("qA", "initial".to_owned());
            async { Ok(()) }
        })
        .on_answer(
            move |question: String, answer: String, ctx: Context<(), String>| {
                let id = ctx.request_id().unwrap_or_default().to_owned();
                note.add(format!("{id}={answer}"));
                if id == "qA" {
                    ctx.output(format!("derived-{answer}"));
                    ctx.ask_with_id::<String, String>("qC", "follow-up".to_owned());
                } else {
                    assert_eq!((id.as_str(), question.as_str()), ("qC", "follow-up"));
                }
                async { Ok(()) }
            },
        );
    let note = notes.clone();
    let second = Executor::builder("b")
        .on(|_: String, ctx: Context<(), String>| {
            ctx.ask_with_id::<String, String>("qB", "other".to_owned());
            async { Ok(()) }
        })
        .on_answer(move |_: String, answer: String, ctx: Context<(), String>| {
            note.add(format!("qB={answer}"));
            ctx.output(answer);
            async { Ok(()) }
        });
    let (first, second) = (first.build().unwrap(), second.build().unwrap());
    let build = WorkflowBuilder::new(&seed).name("siblings");
    build.fan_out(&seed, [&first, &second]).build().unwrap()
}
