//! All servers at one address.

use std::sync::Arc;

use agent_framework_a2a::protocol::{AgentCapabilities, AgentInterface};
use agent_framework_a2a::{A2AExecutor, A2AServer, Answers, CardBuilder};
use agent_framework_agent::{ChatAgent, MemorySessionStore};
use agent_framework_core::types::{Message, Result};
use agent_framework_hosting::web::WebLimits;
use agent_framework_hosting::{AgentState, Agents, Owner, WorkflowState};
use agent_framework_hosting_mcp::{
    AgentMcpServer, AgentMcpTool, McpHosts, McpOwnerRule, McpTool, WorkflowMcpTool,
};
use agent_framework_hosting_openai::AllowedOptions;
use agent_framework_hosting_openai::chat_completions::ChatCompletionsServer;
use agent_framework_hosting_openai::conversations::{ConversationsServer, MemoryConversations};
use agent_framework_hosting_openai::responses::{ResponsesServer, ResponsesSettings, StepRule};
use agent_framework_workflows::{Context, Executor, Workflow, WorkflowAgent, WorkflowBuilder};
use axum::Router;
use axum::routing::get;
use serde_json::json;
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

use crate::model::Model;
use crate::{Outcome, people, tools};

/// The running servers. They end with this value.
pub(crate) struct Site {
    pub(crate) url: String,
    pub(crate) work: JoinHandle<()>,
}

impl Drop for Site {
    fn drop(&mut self) {
        self.work.abort();
    }
}

impl Site {
    /// Starts them at a free port that only this machine can reach.
    pub(crate) async fn start() -> Outcome<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let url = format!("http://{}", listener.local_addr()?);
        let model = Model::default();
        let router = Router::new()
            .nest("/v1", openai(&model)?)
            .nest("/open/v1", open(&model)?)
            .nest("/steps/v1", steps())
            .nest_service("/mcp", mcp_over(&model)?)
            .nest("/a2a", a2a(&model, &url, Answers::Tasks, "/a2a").await?)
            .nest(
                "/a2a-messages",
                a2a(&model, &url, Answers::Messages, "/a2a-messages").await?,
            )
            .route(
                "/versus/open",
                get(move || std::future::ready(model.open_requests().to_string())),
            );
        let work = tokio::spawn(async move {
            if let Err(error) = axum::serve(listener, router).await {
                eprintln!("versus-clients: the server ended: {error}");
            }
        });
        Ok(Self { url, work })
    }
}

fn agent(model: &Model) -> Result<ChatAgent> {
    ChatAgent::builder(model.clone())
        .name("guide")
        .description("Knows the way")
        .tools(tools::all())
        .build()
}

fn openai(model: &Model) -> Result<Router> {
    let state = AgentState::new(agent(model)?);
    let store = Arc::new(MemoryConversations::default());
    let responses = ResponsesServer::new(state.clone())
        .conversations(Arc::<MemoryConversations>::clone(&store));
    let agents = Agents::new().with(state.clone())?;
    let conversations = ConversationsServer::new(store).with_agents(agents);
    let (rule, limits) = (people::rule(), WebLimits::default());
    Ok(Router::new()
        .merge(responses.router(rule.clone(), limits))
        .merge(conversations.router(rule.clone(), limits))
        .merge(ChatCompletionsServer::new(state).router(rule, limits)))
}

/// Trusts its callers: all their options reach the model, and any id is a conversation.
fn open(model: &Model) -> Result<Router> {
    let agent = ChatAgent::builder(model.clone()).name("open").build()?;
    let state = AgentState::new(agent);
    let responses = ResponsesServer::new(state.clone()).settings(ResponsesSettings {
        allowed: AllowedOptions::all(),
        ..ResponsesSettings::default()
    });
    let completions = ChatCompletionsServer::new(state).allowed(AllowedOptions::all());
    let (rule, limits) = (people::rule(), WebLimits::default());
    Ok(Router::new()
        .merge(responses.router(rule.clone(), limits))
        .merge(completions.router(rule, limits)))
}

/// A workflow that shows its steps.
fn steps() -> Router {
    let make = async || -> Result<WorkflowAgent> {
        let find = |_: Vec<Message>, context: Context<String>| async move {
            context.send("a fact".to_owned());
            Ok(())
        };
        let find = Executor::function("find", find)?;
        let write = |fact: String, context: Context<(), String>| async move {
            context.output(format!("I found {fact}"));
            Ok(())
        };
        let write = Executor::function("write", write)?;
        let flow = WorkflowBuilder::new(&find)
            .name("report")
            .edge(&find, &write);
        flow.build()?.as_agent().build()
    };
    let state = AgentState::from_factory_each_time("report", make);
    let server = ResponsesServer::new(state).settings(ResponsesSettings {
        steps: StepRule::ShowResults,
        ..ResponsesSettings::default()
    });
    server.router(people::rule(), WebLimits::default())
}

fn shout() -> Result<Workflow> {
    let shout = |text: String, context: Context<(), String>| async move {
        context.output(text.to_uppercase());
        Ok(())
    };
    let shout = Executor::function("shout", shout)?;
    WorkflowBuilder::new(&shout).name("shout").build()
}

fn mcp_of(model: &Model) -> Result<AgentMcpServer> {
    let agent = AgentMcpTool::builder(AgentState::new(agent(model)?))
        .name("guide")
        .parameter("chat", json!({"type": "string"}))
        .session_parameter("chat")
        .build()?;
    let flow = WorkflowState::new("shout", || std::future::ready(shout()));
    let flow = WorkflowMcpTool::builder::<String>(flow);
    let flow = flow.argument("text").build()?;
    let me = Owner::new("me")?;
    let rule = McpOwnerRule::new(move |_| Some(me.clone()));
    Ok(
        AgentMcpServer::new([McpTool::from(agent), McpTool::from(flow)], rule)?
            .about("guides", "1.0"),
    )
}

/// The server for one person over standard input and output.
pub(crate) fn mcp() -> Result<AgentMcpServer> {
    mcp_of(&Model::default())
}

fn mcp_over(model: &Model) -> Result<Router> {
    let limits = WebLimits::default();
    Ok(mcp_of(model)?.router(people::rule(), McpHosts::local(), limits))
}

async fn a2a(model: &Model, url: &str, answers: Answers, path: &str) -> Result<Router> {
    let agent = agent(model)?;
    let card = CardBuilder::new(&agent, "1.0.0")
        .interface(AgentInterface::new(format!("{url}{path}"), "JSONRPC"))
        .interface(AgentInterface::new(format!("{url}{path}"), "HTTP+JSON"))
        .capabilities(AgentCapabilities {
            streaming: Some(true),
            ..AgentCapabilities::default()
        })
        .build()
        .await?;
    let executor = A2AExecutor::builder(agent)
        .sessions(Arc::new(MemorySessionStore::default()))
        .build()?;
    let server = A2AServer::builder(executor)
        .answers(answers)
        .isolate_by(people::caller)
        .card(card);
    Ok(server.build().router())
}
