//! An approval: the tool runs only after a person said yes to exactly this call.

use std::io::{self, Write};
use std::sync::Arc;

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{Content, Message, Result, Role};
use agent_framework_core::{AgentExt, ChatClient, Session, Tool};
use schemars::JsonSchema;
use serde::Deserialize;

#[derive(Deserialize, JsonSchema)]
struct Event {
    /// The name of the event.
    name: String,
    /// The date of the event.
    date: String,
}

#[tokio::main]
async fn main() -> Result<()> {
    println!("{}", add_event(examples::chat_client()?, ask_person).await?);
    Ok(())
}

async fn add_event(client: Arc<dyn ChatClient>, decide: impl Fn(&str) -> bool) -> Result<String> {
    let add_to_calendar = Tool::new(
        "add_to_calendar",
        "Add an event to the calendar.",
        async |event: Event| format!("Added '{}' on {}", event.name, event.date),
    );
    let agent = ChatAgent::builder_with(client)
        .instructions("You are a helpful calendar assistant.")
        .tools(add_to_calendar.needs_approval())
        .build()?;
    let session = Session::new();

    let question = "Add a dentist appointment on March 15th.";
    let mut answer = agent.run(question).session(&session).await?;
    loop {
        let mut decisions = Vec::new();
        for request in answer.user_input_requests() {
            decisions.push(request.to_approval_response(decide(&describe(request)))?);
        }
        if decisions.is_empty() {
            return Ok(answer.text());
        }
        // The session has the calls that wait, so only the decisions go back.
        let decisions = Message::new(Role::USER, decisions);
        answer = agent.run(decisions).session(&session).await?;
    }
}

/// The tool and its arguments, for the person.
fn describe(request: &Content) -> String {
    let call = request.as_approval_request();
    match call.and_then(|request| request.function_call.as_function_call()) {
        Some(call) => format!(
            "{} {}",
            call.name,
            serde_json::Value::from(call.arguments_map())
        ),
        None => "an unknown call".to_owned(),
    }
}

fn ask_person(call: &str) -> bool {
    print!("The agent wants to run: {call}\nAllow it? [y/N] ");
    let mut line = String::new();
    let answered = io::stdout()
        .flush()
        .and_then(|()| io::stdin().read_line(&mut line));
    answered.is_ok() && line.trim().eq_ignore_ascii_case("y")
}

#[cfg(test)]
#[path = "../../tests/approval.rs"]
mod tests;
