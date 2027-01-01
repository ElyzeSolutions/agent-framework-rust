# agent-framework-rust

Build AI agents in Rust with the behavior of [Microsoft Agent Framework](https://github.com/microsoft/agent-framework).

This package is all that a program needs. It has a small core, and a feature for each other part.

```toml
[dependencies]
agent-framework-rust = { version = "0.1", features = ["openai"] }
schemars = "1"
serde = { version = "1", features = ["derive"] }
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
```

```rust,no_run
use agent_framework::openai::client::OpenAiChatClient;
use agent_framework::{AgentExt, ChatAgent, Result, Tool};
use schemars::JsonSchema;
use serde::Deserialize;

#[derive(Deserialize, JsonSchema)]
struct Place {
    /// The name of the city.
    city: String,
}

#[tokio::main]
async fn main() -> Result<()> {
    let weather = Tool::new("get_weather", "Get the weather.", async |place: Place| {
        format!("The weather in {} is sunny.", place.city)
    });
    // The key comes from `OPENAI_API_KEY`, and the model from `OPENAI_CHAT_MODEL`.
    let agent = ChatAgent::builder(OpenAiChatClient::from_environment()?)
        .instructions("You are a friendly assistant. Keep your answers brief.")
        .tools([weather])
        .build()?;
    let answer = agent.run("Is it sunny in Basel?").await?;
    println!("{}", answer.text());
    Ok(())
}
```

`schemars` and `serde` are only for tools with arguments and for structured answers.

## Features

A feature with the name `hosting-openai` gives the module `agent_framework::hosting_openai`.

**Models**

| Feature | What it is |
| --- | --- |
| `openai` | The models of OpenAI and Azure OpenAI, and services with the same API. |
| `anthropic` | The models of Anthropic. |
| `gemini` | The models of Google. |
| `mistral` | The models of Mistral AI. |
| `ollama` | Models of Ollama. |
| `bedrock` | The models of Amazon Bedrock. |
| `foundry` | Models, agents and services of Microsoft Foundry. |
| `foundry-local` | Models on this computer with Foundry Local. |
| `typesafe` | Typed questions with TypeSafe AI. |
| `cohere` | Embeddings of Cohere. |
| `nvidia` | Embeddings of NVIDIA NIM. |
| `clients` | Layers around a model client: a cache, routing, another client after a failure, images and a selection of tools. |
| `media` | The contracts for images, speech, files, vector stores and live sessions. |

**Agents that run in another place**

| Feature | What it is |
| --- | --- |
| `claude` | The Claude Code program as an agent. |
| `github-copilot` | The GitHub Copilot program as an agent. |
| `copilotstudio` | Agents of Microsoft Copilot Studio. |
| `a2a` | Agents on other machines, and a server for your own ones, over the A2A protocol. |

**Work with several steps and agents**

| Feature | What it is |
| --- | --- |
| `workflows` | Graphs of steps, with checkpoints and questions to a person. |
| `orchestrations` | Teams of agents. |
| `declarative` | Agents and workflows from YAML. |
| `durable` | Durable agents on the Durable Task Scheduler. |
| `azurefunctions` | Durable agents as an Azure Functions app. |
| `harness` | An agent with a todo list, modes, files and notes. |

**Tools and knowledge**

| Feature | What it is |
| --- | --- |
| `mcp` | Tools, prompts and skills of MCP servers. |
| `mcp-oauth` | The complete sign-in of a person at the authorization server of an MCP server. |
| `skills` | Skills in code and in folders. |
| `tools` | A shell and code execution for an agent. |
| `monty` | Python code of a model in the interpreter Monty. |
| `hyperlight` | Code of a model in small virtual machines. |
| `contentunderstanding` | Files read by Azure Content Understanding. |
| `mem0` | Long-term memory with Mem0. |

**Conversations**

| Feature | What it is |
| --- | --- |
| `compaction` | Long conversations made smaller. |
| `blocks` | Streamed Markdown in blocks, for a screen. |

**Data**

| Feature | What it is |
| --- | --- |
| `vectors` | Collections of records with vectors, and search as a tool. |
| `postgres` | Vectors in PostgreSQL. |
| `sql-server` | Vectors in SQL Server. |
| `oracle` | Vectors in Oracle AI Database. |
| `duckdb` | Vectors in DuckDB. The program brings the driver, or the feature `duckdb-driver` does. |
| `qdrant` | Vectors in Qdrant. |
| `azure-ai-search` | Azure AI Search as a vector store and as context. |
| `cosmos` | History, memory and vectors in Azure Cosmos DB. With `workflows` also checkpoints. |
| `mongodb` | Vectors in MongoDB. |
| `documentdb` | Vectors in Azure DocumentDB. |
| `redis` | History, memory and vectors in Redis or Valkey. |
| `azure-storage` | Sessions in Azure Blob Storage. |

**Servers and screens**

| Feature | What it is |
| --- | --- |
| `hosting` | What each server around an agent needs. |
| `hosting-openai` | Agents behind the APIs of OpenAI. |
| `hosting-mcp` | Agents as tools of an MCP server. |
| `hosting-telegram` | Agents as a bot of Telegram. |
| `foundry-hosting` | The server for agents that Microsoft Foundry hosts. |
| `foundry-hosting-responses` | The Responses protocol for hosted agents of Microsoft Foundry. |
| `foundry-hosting-invocations` | The Invocations protocol for hosted agents of Microsoft Foundry. |
| `foundry-hosting-a2a` | The A2A protocol for hosted agents of Microsoft Foundry. |
| `ag-ui` | Agents for a user interface, over the AG-UI protocol. |
| `chatkit` | Agents behind the chat window of OpenAI ChatKit. |
| `devui` | A screen for developers: run agents and workflows on your own computer. |

**Safety and quality**

| Feature | What it is |
| --- | --- |
| `azure-identity` | Sign in to Azure: the Azure CLI, a managed identity, a workload identity or an app. |
| `security` | Labels that keep secrets in and strange instructions out. |
| `agent-hooks` | Hooks of the AGENT-HOOKS-0.1 contract. |
| `purview` | Policies of Microsoft Purview. |
| `evaluation` | Checks of the answers of agents. |
| `opentelemetry` | The bridge to OpenTelemetry, without exporters. |
| `exporters` | OpenTelemetry with OTLP and the console, set up from the usual variables. |

Without a feature there is no client, no TLS and no database driver.

`reqwest` and `axum` are on by default and bring nothing alone: they say that the clients and the servers that you choose come with a ready
way to send requests and with ready routes. Without them (`default-features = false`) a program brings its own.

Two features bring them in any case: `a2a` has the client and the server, with `reqwest` and `axum`, and `openai-realtime`, which adds live
sessions with speech to `openai`, needs the connection of `reqwest`. For only one side of A2A, use the crate `agent-framework-rust-a2a` with
`default-features = false` and its feature `client` or `server`.

Three features bring or load a large library, so they have their own names: `duckdb-driver`, `foundry-local-sdk` and `monty-pool`.
`duckdb-driver` does not compile DuckDB itself. Let the crate `duckdb` do it, or name the folder of a library that is there in
`DUCKDB_LIB_DIR`:

```toml
duckdb = { version = "1.20001", features = ["bundled", "json"] }
```

The real virtual machines of Hyperlight are only in the crate `agent-framework-rust-hyperlight`, feature `wasm`: its build needs more than
usual, see [docs/hyperlight.md](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/hyperlight.md).

## What to expect of version 0.1

- The interface can change with each 0.x version.
- A new field in a struct with a default is not a breaking change. So write `..Default::default()` at the end, also when you set all
  fields: `ChatOptions { temperature: Some(0.2), ..Default::default() }`. A struct without a default has a constructor with the same
  rule: `Message { author_name: Some(name), ..Message::user("Hello") }`.
- An enum that can grow needs a `_` arm in your `match`. The compiler tells you.
- The tests of Microsoft Agent Framework for Python and .NET are the measure. They use prepared answers and never call a real model.
- Some parts have not met the real service yet:
  [the list](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/development.md#never-proven-for-real).
- The code compiles for Windows, but the tests have not run there yet.

## Crates of others

Some types of other crates are in the interface. Use them from here, then your program needs no second version:

- `agent_framework::core::serde_json` (version 1) and `agent_framework::core::schemars` (1). `#[derive(JsonSchema)]` still needs `schemars`
  in your `Cargo.toml`.
- `agent_framework::transport::http` (1) and `agent_framework::transport::bytes` (1).
- `agent_framework::transport::reqwest` (0.13), with the feature `reqwest` and at least one client of a model or a service. The features `mcp` and
  `declarative` alone do not bring it. There it is `agent_framework::mcp::reqwest` and `agent_framework::declarative::reqwest`.
- `axum` (0.8) in each module for a server, for example `agent_framework::hosting_openai::axum`.
- The SDK or the driver of a service in the module for it, for example `agent_framework::mongodb::mongodb` (3). The README of each part names
  them with their versions.

## More

- [Get started](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/getting-started.md)
- [Examples](https://github.com/ElyzeSolutions/agent-framework-rust/tree/main/examples/src/bin)
- [The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md)

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
