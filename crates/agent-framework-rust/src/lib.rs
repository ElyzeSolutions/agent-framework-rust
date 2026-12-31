//! Build AI agents in Rust with the behavior of [Microsoft Agent Framework](https://github.com/microsoft/agent-framework).
//!
//! A program needs only this package. The names of each agent are here at the top. All other parts are modules, and each one has a feature
//! with the same name (`hosting_openai` is the feature `hosting-openai`):
//!
//! ```toml
//! [dependencies]
//! agent-framework-rust = { version = "0.1", features = ["openai"] }
//! tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
//! ```
//!
//! ```no_run
//! use agent_framework::openai::client::OpenAiChatClient;
//! use agent_framework::{AgentExt, ChatAgent, Result};
//!
//! #[tokio::main]
//! async fn main() -> Result<()> {
//!     let agent = ChatAgent::builder(OpenAiChatClient::from_environment()?)
//!         .instructions("You are a friendly assistant. Keep your answers brief.")
//!         .build()?;
//!     let answer = agent.run("What is the largest city in France?").await?;
//!     println!("{}", answer.text());
//!     Ok(())
//! }
//! ```
//!
//! Without a feature there is no client, no TLS and no database driver. The default features `reqwest` and `axum` bring nothing alone: they
//! only say that the clients and the servers that you choose come with a ready transport and ready routes.

/// The contracts between the parts: clients, tools, sessions, middleware, providers, streams.
pub use agent_framework_core as core;
/// Spans, measurements and log lines for agents and clients.
pub use agent_framework_telemetry as telemetry;
/// How a client sends its requests, and how a program brings a way of its own.
pub use agent_framework_transport as transport;

/// Agents, and where their conversations are kept.
pub use agent_framework_agent as agent;

pub use agent_framework_agent::ChatAgent;
pub use agent_framework_core::types::{
    AgentResponse, Content, Error, ErrorKind, Message, Result, Role,
};
pub use agent_framework_core::{
    Agent, AgentExt, ChatClient, ChatOptions, ContextProvider, Session, Tool, types,
};

/// Agents on other machines, and a server for your own ones, over the A2A protocol.
#[cfg(feature = "a2a")]
pub use agent_framework_a2a as a2a;

/// Agents for a user interface, over the AG-UI protocol.
#[cfg(feature = "ag-ui")]
pub use agent_framework_ag_ui as ag_ui;

/// Hooks of the AGENT-HOOKS-0.1 contract.
#[cfg(feature = "agent-hooks")]
pub use agent_framework_agent_hooks as agent_hooks;

/// The models of Anthropic.
#[cfg(feature = "anthropic")]
pub use agent_framework_anthropic as anthropic;

/// Azure AI Search as a vector store and as context.
#[cfg(feature = "azure-ai-search")]
pub use agent_framework_azure_ai_search as azure_ai_search;

/// Sign in to Azure: the Azure CLI, a managed identity, a workload identity or an app.
#[cfg(feature = "azure-identity")]
pub use agent_framework_azure_identity as azure_identity;

/// Sessions in Azure Blob Storage.
#[cfg(feature = "azure-storage")]
pub use agent_framework_azure_storage as azure_storage;

/// Durable agents as an Azure Functions app.
#[cfg(feature = "azurefunctions")]
pub use agent_framework_azurefunctions as azurefunctions;

/// The models of Amazon Bedrock.
#[cfg(feature = "bedrock")]
pub use agent_framework_bedrock as bedrock;

/// Streamed Markdown in blocks, for a screen.
#[cfg(feature = "blocks")]
pub use agent_framework_blocks as blocks;

/// Agents behind the chat window of OpenAI ChatKit.
#[cfg(feature = "chatkit")]
pub use agent_framework_chatkit as chatkit;

/// The Claude Code program as an agent.
#[cfg(feature = "claude")]
pub use agent_framework_claude as claude;

/// Layers around a model client: a cache, routing, another client after a failure, images and a selection of tools.
#[cfg(feature = "clients")]
pub use agent_framework_clients as clients;

/// Embeddings of Cohere.
#[cfg(feature = "cohere")]
pub use agent_framework_cohere as cohere;

/// Long conversations made smaller.
#[cfg(feature = "compaction")]
pub use agent_framework_compaction as compaction;

/// Files read by Azure Content Understanding.
#[cfg(feature = "contentunderstanding")]
pub use agent_framework_contentunderstanding as contentunderstanding;

/// Agents of Microsoft Copilot Studio.
#[cfg(feature = "copilotstudio")]
pub use agent_framework_copilotstudio as copilotstudio;

/// History, memory and vectors in Azure Cosmos DB. With `workflows` also checkpoints.
#[cfg(feature = "cosmos")]
pub use agent_framework_cosmos as cosmos;

/// Agents and workflows from YAML.
#[cfg(feature = "declarative")]
pub use agent_framework_declarative as declarative;

/// A screen for developers: run agents and workflows on your own computer.
#[cfg(feature = "devui")]
pub use agent_framework_devui as devui;

/// Vectors in Azure DocumentDB.
#[cfg(feature = "documentdb")]
pub use agent_framework_documentdb as documentdb;

/// Vectors in DuckDB. The program brings the driver, or the feature `duckdb-driver` does.
#[cfg(feature = "duckdb")]
pub use agent_framework_duckdb as duckdb;

/// Durable agents on the Durable Task Scheduler.
#[cfg(feature = "durable")]
pub use agent_framework_durable as durable;

/// Checks of the answers of agents.
#[cfg(feature = "evaluation")]
pub use agent_framework_evaluation as evaluation;

/// OpenTelemetry with OTLP and the console, set up from the usual variables.
#[cfg(feature = "exporters")]
pub use agent_framework_exporters as exporters;

/// Models, agents and services of Microsoft Foundry.
#[cfg(feature = "foundry")]
pub use agent_framework_foundry as foundry;

/// The server for agents that Microsoft Foundry hosts.
#[cfg(feature = "foundry-hosting")]
pub use agent_framework_foundry_hosting as foundry_hosting;

/// The A2A protocol for hosted agents of Microsoft Foundry.
#[cfg(feature = "foundry-hosting-a2a")]
pub use agent_framework_foundry_hosting_a2a as foundry_hosting_a2a;

/// The Invocations protocol for hosted agents of Microsoft Foundry.
#[cfg(feature = "foundry-hosting-invocations")]
pub use agent_framework_foundry_hosting_invocations as foundry_hosting_invocations;

/// The Responses protocol for hosted agents of Microsoft Foundry.
#[cfg(feature = "foundry-hosting-responses")]
pub use agent_framework_foundry_hosting_responses as foundry_hosting_responses;

/// Models on this computer with Foundry Local.
#[cfg(feature = "foundry-local")]
pub use agent_framework_foundry_local as foundry_local;

/// The models of Google.
#[cfg(feature = "gemini")]
pub use agent_framework_gemini as gemini;

/// The GitHub Copilot program as an agent.
#[cfg(feature = "github-copilot")]
pub use agent_framework_github_copilot as github_copilot;

/// An agent with a todo list, modes, files and notes.
#[cfg(feature = "harness")]
pub use agent_framework_harness as harness;

/// What each server around an agent needs.
#[cfg(feature = "hosting")]
pub use agent_framework_hosting as hosting;

/// Agents as tools of an MCP server.
#[cfg(feature = "hosting-mcp")]
pub use agent_framework_hosting_mcp as hosting_mcp;

/// Agents behind the APIs of OpenAI.
#[cfg(feature = "hosting-openai")]
pub use agent_framework_hosting_openai as hosting_openai;

/// Agents as a bot of Telegram.
#[cfg(feature = "hosting-telegram")]
pub use agent_framework_hosting_telegram as hosting_telegram;

/// Code of a model in small virtual machines.
#[cfg(feature = "hyperlight")]
pub use agent_framework_hyperlight as hyperlight;

/// Tools, prompts and skills of MCP servers.
#[cfg(feature = "mcp")]
pub use agent_framework_mcp as mcp;

/// The contracts for images, speech, files, vector stores and live sessions.
#[cfg(feature = "media")]
pub use agent_framework_media as media;

/// Long-term memory with Mem0.
#[cfg(feature = "mem0")]
pub use agent_framework_mem0 as mem0;

/// The models of Mistral AI.
#[cfg(feature = "mistral")]
pub use agent_framework_mistral as mistral;

/// Vectors in MongoDB.
#[cfg(feature = "mongodb")]
pub use agent_framework_mongodb as mongodb;

/// Python code of a model in the interpreter Monty.
#[cfg(feature = "monty")]
pub use agent_framework_monty as monty;

/// Embeddings of NVIDIA NIM.
#[cfg(feature = "nvidia")]
pub use agent_framework_nvidia as nvidia;

/// Models of Ollama.
#[cfg(feature = "ollama")]
pub use agent_framework_ollama as ollama;

/// The models of OpenAI and Azure OpenAI, and services with the same API.
#[cfg(feature = "openai")]
pub use agent_framework_openai as openai;

/// The bridge to OpenTelemetry, without exporters.
#[cfg(feature = "opentelemetry")]
pub use agent_framework_opentelemetry as opentelemetry;

/// Vectors in Oracle AI Database.
#[cfg(feature = "oracle")]
pub use agent_framework_oracle as oracle;

/// Teams of agents.
#[cfg(feature = "orchestrations")]
pub use agent_framework_orchestrations as orchestrations;

/// Vectors in PostgreSQL.
#[cfg(feature = "postgres")]
pub use agent_framework_postgres as postgres;

/// Policies of Microsoft Purview.
#[cfg(feature = "purview")]
pub use agent_framework_purview as purview;

/// Vectors in Qdrant.
#[cfg(feature = "qdrant")]
pub use agent_framework_qdrant as qdrant;

/// History, memory and vectors in Redis or Valkey.
#[cfg(feature = "redis")]
pub use agent_framework_redis as redis;

/// Labels that keep secrets in and strange instructions out.
#[cfg(feature = "security")]
pub use agent_framework_security as security;

/// Skills in code and in folders.
#[cfg(feature = "skills")]
pub use agent_framework_skills as skills;

/// Vectors in SQL Server.
#[cfg(feature = "sql-server")]
pub use agent_framework_sql_server as sql_server;

/// A shell and code execution for an agent.
#[cfg(feature = "tools")]
pub use agent_framework_tools as tools;

/// Typed questions with TypeSafe AI.
#[cfg(feature = "typesafe")]
pub use agent_framework_typesafe as typesafe;

/// Collections of records with vectors, and search as a tool.
#[cfg(feature = "vectors")]
pub use agent_framework_vectors as vectors;

/// Graphs of steps, with checkpoints and questions to a person.
#[cfg(feature = "workflows")]
pub use agent_framework_workflows as workflows;

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
