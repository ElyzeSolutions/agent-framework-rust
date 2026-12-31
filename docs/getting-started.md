# Get started

This page takes you from an empty folder to an agent that answers, and then through short programs that each show one more part.

## Your first agent

1. Make a program and add the dependencies. Each part, for example a client for another model, is a
   [feature](../crates/agent-framework-rust/README.md#features) of the one package.

   ```toml
   [dependencies]
   agent-framework-rust = { version = "0.1", features = ["openai"] }
   schemars = "1"
   serde = { version = "1", features = ["derive"] }
   tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
   ```

2. Write `src/main.rs`.

   ```rust,no_run
   use agent_framework::openai::client::OpenAiChatClient;
   use agent_framework::{AgentExt, ChatAgent, Result};

   #[tokio::main]
   async fn main() -> Result<()> {
       let agent = ChatAgent::builder(OpenAiChatClient::from_environment()?)
           .instructions("You are a friendly assistant. Keep your answers brief.")
           .build()?;
       let answer = agent.run("What is the largest city in France?").await?;
       println!("{}", answer.text());
       Ok(())
   }
   ```

3. Set `OPENAI_API_KEY` and `OPENAI_MODEL`, and start it with `cargo run`.

`AgentExt` brings the method `run`. `schemars` and `serde` make the description of a tool from a Rust type. You need them from the second
program on. Each other part of the framework is a feature, for example `workflows` or `mcp`. The
[page of the package](../crates/agent-framework-rust/README.md#features) lists them.

## Choose a model

The programs below take the model from the variable `AGENT_PROVIDER`.

| `AGENT_PROVIDER` | Variables |
| --- | --- |
| `openai` (default) | `OPENAI_API_KEY`, `OPENAI_MODEL` |
| `azure` | `AZURE_OPENAI_ENDPOINT`, `AZURE_OPENAI_MODEL` |
| `anthropic` | `ANTHROPIC_API_KEY`, `ANTHROPIC_CHAT_MODEL` |
| `ollama`, on your computer | `OLLAMA_MODEL`, and `OLLAMA_HOST` for another address |

Azure needs no key. Sign in one time with `az login`, and the program takes your identity:

```rust,no_run
use agent_framework::azure_identity::AzureCredential;
use agent_framework::openai::client::OpenAiChatClient;

# fn client() -> agent_framework::Result<OpenAiChatClient> {
OpenAiChatClient::builder().credential(AzureCredential::default_chain()?).build()
# }
```

This needs the feature `azure-identity`. In Azure the same program takes its managed identity or its workload identity. Set
`AZURE_TOKEN_CREDENTIALS` to `prod` there. With a key, use `OpenAiChatClient::from_environment()` and `AZURE_OPENAI_API_KEY`.

With Ollama you need no account. Use a model that can call tools.

In your own program, take the client of your provider directly, as in the first agent. Clients for more services are in
[`crates`](../crates).

## The programs

Start a program from the root of the repository:

```bash
cargo run -p examples --bin 01_first_agent
```

Read them in this order. Each one is complete, and most have fewer than 50 lines.

| Program | What it shows |
| --- | --- |
| [01_first_agent](../examples/src/bin/01_first_agent.rs) | A model with instructions answers a question. |
| [02_tools](../examples/src/bin/02_tools.rs) | The model calls a function of your program. |
| [03_streaming](../examples/src/bin/03_streaming.rs) | The answer arrives in parts, while the model writes it. |
| [04_sessions](../examples/src/bin/04_sessions.rs) | A conversation, also after a new start of the program. |
| [05_memory](../examples/src/bin/05_memory.rs) | A context provider learns something and tells it to the model later. |
| [06_function_workflow](../examples/src/bin/06_function_workflow.rs) | Two agents in one async function. |
| [07_graph_workflow](../examples/src/bin/07_graph_workflow.rs) | Executors and typed edges. It needs no model. |
| [08_harness](../examples/src/bin/08_harness.rs) | An agent for long tasks, with a todo list and modes. |
| [09_approval](../examples/src/bin/09_approval.rs) | A tool waits for the yes of a person. |
| [10_structured_answer](../examples/src/bin/10_structured_answer.rs) | The model fills a Rust type. |
| [11_middleware](../examples/src/bin/11_middleware.rs) | Your code around each run and each tool call. |
| [12_mcp](../examples/src/bin/12_mcp.rs) | Tools of an MCP server. |
| [13_agent_from_yaml](../examples/src/bin/13_agent_from_yaml.rs) | An agent from a YAML file. |
| [14_team](../examples/src/bin/14_team.rs) | A ready workflow for several agents. |
| [15_question_to_person](../examples/src/bin/15_question_to_person.rs) | A workflow waits for a person, with a checkpoint in a file. |
| [16_workflow_from_yaml](../examples/src/bin/16_workflow_from_yaml.rs) | A workflow from a YAML file, with a condition and formulas. |
| [17_server](../examples/src/bin/17_server.rs) | Other programs ask your agent with the Responses API. |

Each program has a test in [`examples/tests`](../examples/tests). The test uses a model with prepared answers, so it needs no network
and no key.

## What is what

- **Client** (`ChatClient`): the way to one model service.
- **Agent** (`ChatAgent`): a client with instructions, tools and context.
- **Session** (`Session`): one conversation. Without a session, an agent knows only the question of this run.
- **Context provider** (`ContextProvider`): adds something before a run, and learns from the answer.
- **Middleware**: your code around a run, a model call or a tool call. It can change, measure or refuse it.
- **Workflow** (`Workflow`, `FunctionWorkflow`): a fixed order of steps. Agents can be steps.

## If you know the framework for Python

| Python | Rust |
| --- | --- |
| `Agent(client=…, instructions=…, tools=[…])` | `ChatAgent::builder(client).instructions(…).tools(…).build()?` |
| `@tool` on a function | `Tool::new(name, description, async \|arguments: MyType\| …)` |
| `@tool(approval_mode="always_require")` | `tool.needs_approval()` |
| `await agent.run(text, session=session)` | `agent.run(text).session(&session).await?` |
| `agent.run(text, stream=True)` | `agent.run(text).stream()` |
| `agent.create_session()` | `Session::new()` |
| `options={"response_format": MyModel}`, `answer.value` | `agent.run(text).typed::<MyType>().await?`, `answer.value` |
| `async for update in stream` | `while let Some(update) = stream.next().await` |
| `AzureCliCredential()`, `DefaultAzureCredential()` | `AzureCredential::cli()`, `AzureCredential::default_chain()?` |
| `@function_middleware` on an async function | `from_async_fn(function)` in a `MiddlewareSet` |
| `@workflow` on a function | `FunctionWorkflow::builder(name, function).build()` |
| `SequentialBuilder(participants=[a, b]).build()` | `SequentialBuilder::new([a, b]).build()?` |
| `WorkflowBuilder(start_executor=a).add_edge(a, b)` | `WorkflowBuilder::new(&a).edge(&a, &b)` |
| `create_harness_agent(…)` | `HarnessBuilder::new(client)…build()?` |

[differences.md](differences.md) lists what this version does in another way on purpose.

## Before you open your agent to others

- A tool runs without a question unless it has `needs_approval()`. Use it for each tool that changes something.
- Text from a tool, a page or an MCP server can hold instructions for the model. Give an agent only the tools that it needs.
- The server of the last program is for one person on one computer. A server for several people needs a sign-in, and a rule that finds
  the owner of each request in it.
