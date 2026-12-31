//! Asks an A2A server with the agent of this framework, and writes down what the agent gave.

use agent_framework_a2a::A2AAgent;
use agent_framework_a2a::protocol::CancelTaskRequest;
use agent_framework_core::types::{AgentResponse, Content, Error};
use agent_framework_core::{AgentExt as _, ChatOptions, Session};
use futures_util::StreamExt as _;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::Outcome;

/// What to do. The turns are one conversation.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Order {
    /// The address with the card.
    url: String,
    /// The kinds of connection.
    bindings: Vec<String>,
    turns: Vec<Turn>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Turn {
    text: String,
    #[serde(default)]
    stream: bool,
    #[serde(default)]
    background: bool,
    /// Cancels the task that a turn in the background began.
    #[serde(default)]
    cancel: bool,
}

pub(crate) async fn ask(order: &str) -> Outcome<bool> {
    let order: Order = serde_json::from_str(order)?;
    let agent = A2AAgent::builder()
        .discover(order.url)
        .allow_http_in_card()
        .bindings(order.bindings)
        .build()
        .await?;
    let session = Session::new();
    let mut turns = Vec::new();
    for turn in &order.turns {
        turns.push(match play(&agent, &session, turn).await {
            Ok(seen) => seen,
            Err(error) => {
                json!({"error": format!("{:?}", error.kind()), "text": error.to_string()})
            }
        });
    }
    let name = agent.card().map(|card| card.name.clone());
    let seen = json!({"name": name, "turns": turns});
    let mut out = tokio::io::stdout();
    tokio::io::AsyncWriteExt::write_all(&mut out, seen.to_string().as_bytes()).await?;
    tokio::io::AsyncWriteExt::flush(&mut out).await?;
    Ok(true)
}

fn shown(answer: &AgentResponse) -> Value {
    let contents = answer.messages.iter().flat_map(|message| &message.contents);
    let contents: Vec<_> = contents.map(Content::to_json).collect();
    json!({
        "text": answer.text(),
        "contents": contents,
        "waits": answer.continuation_token.is_some(),
    })
}

async fn play(agent: &A2AAgent, session: &Session, turn: &Turn) -> Result<Value, Error> {
    let mut options = ChatOptions::default();
    if turn.background {
        options.extra.insert("background".to_owned(), true.into());
    }
    let run = agent
        .run(turn.text.as_str())
        .session(session)
        .options(options);
    if turn.stream {
        let mut stream = run.stream();
        let mut updates = Vec::new();
        while let Some(update) = stream.next().await {
            updates.push(update?.text());
        }
        let mut seen = shown(&stream.finish().await?);
        if let Some(fields) = seen.as_object_mut() {
            fields.insert("updates".to_owned(), json!(updates));
        }
        return Ok(seen);
    }
    let mut answer = run.await?;
    let mut polls = 0;
    if turn.cancel {
        let id = agent_framework_a2a::A2ASession::of(session).task_id;
        let request = CancelTaskRequest {
            id: id.unwrap_or_default(),
            metadata: None,
            tenant: None,
        };
        let task = agent.client().cancel_task(&request).await;
        let task = task.map_err(|error| {
            Error::new(
                agent_framework_core::types::ErrorKind::Agent,
                error.to_string(),
            )
        })?;
        return Ok(json!({"state": task.status.state}));
    }
    while let Some(token) = answer
        .continuation_token
        .clone()
        .filter(|_| turn.background)
    {
        polls += 1;
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        answer = agent.poll_task(&token).await?;
    }
    let mut seen = shown(&answer);
    if let Some(fields) = seen.as_object_mut() {
        fields.insert("polls".to_owned(), polls.into());
    }
    Ok(seen)
}
