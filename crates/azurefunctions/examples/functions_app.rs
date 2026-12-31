//! A Functions app with one agent and one orchestration. It needs no model: the agent counts the messages that it gets.
//!
//! `functions_app write <folder>` writes the files for the host into a folder. Copy this program into it as `app`, and start a
//! Functions host there with the settings `FUNCTIONS_WORKER_RUNTIME=custom`, `TASKHUB_NAME`,
//! `DURABLE_TASK_SCHEDULER_CONNECTION_STRING`, and `AzureWebJobsStorage` for the tools.

use std::error::Error;
use std::path::Path;
use std::sync::Arc;

use agent_framework_azurefunctions::{AppSettings, FunctionApp, host_json};
use agent_framework_core::types::{AgentResponse, Message};
use agent_framework_core::{Agent, AgentInfo, AgentStream, RunRequest};
use agent_framework_durable::HistoryMode;
use serde_json::{Value, json};

struct Counter(AgentInfo);

impl Agent for Counter {
    fn info(&self) -> &AgentInfo {
        &self.0
    }

    fn respond(&self, request: RunRequest) -> AgentStream {
        let text = request.input.last().map_or_default(Message::text);
        let answer = Message::assistant(format!("{}: {text}", request.input.len()));
        AgentStream::generate(|_| async move { Ok(AgentResponse::new(vec![answer])) })
    }
}

fn app() -> Result<FunctionApp, Box<dyn Error>> {
    let mut app = FunctionApp::new(AppSettings {
        mcp_tools: true,
        // The agent has no memory. The entity gives it the whole conversation.
        configure: Some(Arc::new(|agent| agent.with_history(HistoryMode::Replay))),
        ..AppSettings::default()
    });
    app.add_agent(Arc::new(Counter(AgentInfo {
        name: Some("Counter".into()),
        ..AgentInfo::default()
    })))?;
    let counter = app.orchestrated_agent("Counter")?;
    app.tasks()
        .orchestration("ask_twice", "", [], move |context, input| {
            let session = counter.create_session(context)?;
            let question = Message::user(input.as_str().unwrap_or_default());
            let first = counter.run(context, &[question], &session)?;
            let second = counter.run(context, &[Message::user(first.text())], &session)?;
            Ok::<Value, _>(json!([first.text(), second.text()]))
        })?;
    Ok(app)
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    if let [word, folder] = arguments.as_slice()
        && word == "write"
    {
        let folder = Path::new(folder);
        std::fs::create_dir_all(folder)?;
        app()?.write_functions(folder)?;
        std::fs::write(folder.join("host.json"), host_json("app").to_string())?;
        return Ok(());
    }
    app()?.serve().await?;
    Ok(())
}
