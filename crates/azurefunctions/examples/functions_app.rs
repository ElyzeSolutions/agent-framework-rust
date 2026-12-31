//! A Functions app with one agent, one orchestration and one workflow that asks a person. It needs no model: the agent counts the
//! messages that it gets.
//!
//! The workflow starts with `POST api/workflow/expense/run` and a body like `{"what": "train", "amount": 120}`. The answer has the
//! address of its status, and the status has the address for the decision: a body like `{"approved": true, "why": "ok"}`.
//!
//! `functions_app write <folder>` writes the files for the host into a folder. Copy this program into it as `app`, and start a
//! Functions host there with the settings `FUNCTIONS_WORKER_RUNTIME=custom`, `TASKHUB_NAME`,
//! `DURABLE_TASK_SCHEDULER_CONNECTION_STRING`, and `AzureWebJobsStorage` for the tools.

use std::error::Error;
use std::path::Path;
use std::sync::Arc;

use agent_framework_azurefunctions::{AppSettings, FunctionApp, WorkflowOptions, host_json};
use agent_framework_core::types::{AgentResponse, Message};
use agent_framework_core::{Agent, AgentInfo, AgentStream, RunRequest};
use agent_framework_durable::HistoryMode;
use agent_framework_workflows::{
    AgentExecutor, Context, DataType, Executor, SubWorkflow, Workflow, WorkflowBuilder,
    WorkflowData,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

struct Counter(AgentInfo);

impl Counter {
    fn agent() -> Arc<dyn Agent> {
        Arc::new(Self(AgentInfo {
            name: Some("Counter".into()),
            ..AgentInfo::default()
        }))
    }
}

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

#[derive(Clone, Serialize, Deserialize)]
struct Expense {
    what: String,
    amount: u32,
}

impl WorkflowData for Expense {
    fn data_type() -> DataType {
        DataType::named("expense")
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Decision {
    approved: bool,
    why: String,
}

impl WorkflowData for Decision {
    fn data_type() -> DataType {
        DataType::named("decision")
    }
}

/// Asks a person about a large expense. A small one needs no person.
fn decision() -> agent_framework_core::types::Result<Workflow> {
    let manager = Executor::builder("manager")
        .on(|expense: Expense, ctx: Context<(), String>| async move {
            if expense.amount < 100 {
                ctx.output(format!("{} is approved.", expense.what));
            } else {
                ctx.ask::<Expense, Decision>(expense);
            }
            Ok(())
        })
        .on_answer(
            |expense: Expense, answer: Decision, ctx: Context<(), String>| async move {
                let word = if answer.approved {
                    "approved"
                } else {
                    "refused"
                };
                ctx.output(format!("{} is {word}: {}", expense.what, answer.why));
                Ok(())
            },
        )
        .build()?;
    WorkflowBuilder::new(&manager).name("decision").build()
}

/// The decision, and then a letter of the agent about it.
fn expense() -> agent_framework_core::types::Result<Workflow> {
    let decision = SubWorkflow::new("decide", &decision()?).build()?;
    let letter = AgentExecutor::new(Counter::agent()).id("letter").build()?;
    WorkflowBuilder::new(&decision)
        .name("expense")
        .description("Decides about an expense.")
        .edge(&decision, &letter)
        .build()
}

fn app() -> Result<FunctionApp, Box<dyn Error>> {
    let mut app = FunctionApp::new(AppSettings {
        mcp_tools: true,
        // The agent has no memory. The entity gives it the whole conversation.
        configure: Some(Arc::new(|agent| agent.with_history(HistoryMode::Replay))),
        ..AppSettings::default()
    });
    app.add_agent(Counter::agent())?;
    // A changed workflow gets another version, and the old one stays here until its runs ended.
    let options = WorkflowOptions {
        version: "1".to_owned(),
        ..WorkflowOptions::default()
    };
    app.add_workflow_with(expense, options)?;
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
