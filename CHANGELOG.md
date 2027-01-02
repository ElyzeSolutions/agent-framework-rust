# Changelog

## Unreleased

## agent-framework-rust-mcp 0.1.1

Released on 2027-01-02. Only this package changed. `cargo update` brings it to a program that uses 0.1.0.

- MCP over HTTP: `RemoteTool::definition` and `McpServer::list_tools` have each tool and prompt as the server sent it, also members that the protocol does not know, for example `execution` or a hint of the server. Before, they were lost. For a server that runs as a child process they are still lost.
- MCP: `McpServerBuilder::protocol_version` names the version of the protocol for the start of a connection.

## 0.1.0

Released on 2027-01-01.

- First version.
- The package `agent-framework-rust` has all parts behind features, so a program needs one dependency. Without a feature it has agents, tools and sessions, and no HTTP client.
- `azure-ai-search`, `azure-storage`, `cosmos`, `qdrant` and `hosting-telegram` have the feature `reqwest`, which is on. Without it, the program brings the transport, and no TLS library is there.
- `mcp`, `declarative` and `devui` have the feature `http`, which is on. Without it they have no HTTP client: MCP servers run as child processes or over a connection of the program, and definitions and DevUI take a client from the program.
- Each crate gives on the crates of others that are in its interface, for example `agent_framework_mcp::http`, so a program needs no second version. The README of the crate names the major version of each.
- A new field in a struct with a default is not a breaking change: write `..Default::default()` at the end. A struct that a program only receives, and one without a default, is `#[non_exhaustive]` and has a constructor where a program needs one. An enum that can grow is `#[non_exhaustive]` too.
- `ErrorDetails::named` and `TraceContext::from_header` make these values from texts.
- A pattern in a policy of a shell is a text (`Pattern::exact`, or from a `&str`), and no type of the crate `regex`.
- Parts that are only for our own crates are not in the documentation and have no promise, for example the runners of edges in `workflows`.
- The feature `mcp` of the crate `security` is off. A program that uses MCP servers with labels switches it on.
- A call of a tool runs only when the provider confirmed the end of the answer: not after a filter, a guardrail, a limit, a failure or a cut stream. `confirm_answer` and `confirm_end` give the same rule to your own chat client.
- Durable workflows: a workflow on the Durable Task Scheduler goes on after a restart of the program. Each executor is a step, each agent has a conversation of its own, and an inner workflow is a run of its own. A client starts runs, reads events and outputs, and answers questions, also those of inner workflows.
- Azure Functions: durable agents as an app with a custom handler, with routes for requests over HTTP, tools for MCP, and the files for the Functions host.
- Azure Functions: durable workflows with routes for the start, the status and the answer of a person, and as a tool for MCP. With a rule for the owner, a run belongs to the caller that started it.
- Skills in code and in folders, with resources, scripts and a cache.
- Conditions for compaction: `when` and `until` say when a strategy starts and when it has done enough, and `run_when` gives a condition to any strategy.
- Filters for what a history saves and gives (`History::filter_input`, `filter_answers`, `filter_loaded`) and for what one context provider sees (`FilteredProvider`). `ProvidedAgent` puts context providers around any agent.
- Embeddings, vector stores, filters and search as a tool, with a store in memory and conformance tests for the author of a store. Answers and embeddings can be kept in the same shared cache.
- Decisions: closed questions with probabilities as answers, with a client for the Decisions API of OpenAI. The questions can come from a Rust type, and the answers become a value of it.
- Evaluations: checks of answers in the program, a trait for services that score, gates for a build, and runs of an agent with test questions.
- Settings of a client or a store from the program, a `.env` file and the environment, with secrets that no log shows.
- Long-term memory with Mem0 as a context provider, for the platform and for a server of your own.
- Policies of Microsoft Purview as a middleware for an agent and for model calls. A forbidden prompt does not reach the model, and a forbidden answer does not reach the reader.
- Clients for images, speech to text, text to speech, files and vector stores, also at OpenAI and at Azure.
- Live sessions with sound and text over one web socket, at OpenAI and at Azure. A transport of your own can open the web socket. A layer runs the tools that the model calls, while the person and the model go on.
- Several calls of one answer that a history has as several messages go out as one message to Chat Completions and Mistral, and as one turn to Gemini. These services refuse a call whose result does not follow directly.
- Tools check the limits of a Rust type, for example `#[schemars(range(min = 1))]`, before they run.
- `ChatOptions` can be saved as JSON and read again. `FileData` can be saved to a file.
- Spans and measurements for images, speech, files and live sessions (`ObservedMedia`), one span for each answer in a live session.
- Layers around a model client: a cache of answers whose scope says who shares them, a choice between several clients by a rule or by meaning, a second client when the first one fails, smaller requests, only the tools that fit the question, and images as a tool of every model.
- Documents, images, sound and videos for every model, read by Azure Content Understanding: as a text with fields and pages in the context, or in a store for search.
- Live texts of the Responses API say what they are for, where they belong and where they end. Texts and function calls that come only at the end of a stream arrive, and a stream in the background can go on after each event.
- A search in Qdrant with a threshold also gives the match that is exactly as good as the threshold, as every other store.
- Vector stores in PostgreSQL with `pgvector`, in SQL Server 2025, in Oracle AI Database 26ai, and in DuckDB behind a feature, on one shared crate for SQL databases.
- Spans, measurements and log lines for agents, model calls and tools, with the names of the GenAI conventions of OpenTelemetry. Private texts are only there when the program allows it.
- Spans for workflows: build, run, executors, edges and messages, with links from an executor to the senders of its messages, also after a restart from a checkpoint.
- A log line has the text of an error, of a model, a tool or a service only when the program allows private data. Without it, it has the kind of the error and the status, the code and the request id of the service. `telemetry::log_text` and `log_private` do the same for your own lines.
- An MCP server gets the place of each call in the trace (`traceparent`) without a setting. The span of a run with an MCP server ends with the run, not with the connection.
- The exporters take own certificates from the program or from the usual variables, the compression `deflate`, and with HTTP the user and the password of an address.
- Agents and workflows from YAML: models, tools, MCP servers and output schemas, and workflows with variables, conditions, loops, questions to a person, agents, tools, HTTP and MCP. Formulas have the syntax of PowerFx. A definition reaches only what the program registered or allowed.
- Seventeen short programs for a new user, in `examples`, each with a test that needs no key, and the page `docs/getting-started.md` that leads through them.
- Sign in to Azure with `AzureCredential`: the Azure CLI, a managed identity, a workload identity, an app with a secret, or the first one that works. It uses the official library of Microsoft.
- A builder takes a client, an agent or a provider as a value, as an `Arc` and as an `Arc<dyn ...>` with one method. A stream has its own `next`, and a question for approval its `tool_name` and `arguments`. An async function is a middleware with `from_async_fn`, and `FunctionWorkflow::builder_with_parts` gives each run its agents.
- The crate `agent-framework-rust-opentelemetry` brings them to OpenTelemetry, and `agent-framework-rust-exporters` sets up OTLP, the console and the resource from the usual variables.
- Requests to the model name the framework in `User-Agent`. Requests to Azure also say which features the process used. Two variables switch it off, the same ones as in Python.
- Amazon Bedrock: a chat client of the Converse API with streams, tools, images, reasoning and structured answers, and an embedding client of the Titan models. Requests are signed with keys of the environment, of a profile or of your own source, or use an API key. A wrong clock of the machine is corrected.
- Cohere: an embedding client for texts, images and both together, at Cohere or in Microsoft Foundry.
- NVIDIA NIM: an embedding client that splits long lists of texts.
- A client of the Chat Completions API, at OpenAI, at Azure and at other services with the same API. A dialect holds what such a service does in its own way.
- A client of the Embeddings API, at OpenAI, at Azure and at other services with the same API.
- Chat and embedding clients for Gemini (with a key, and at Vertex AI), Ollama and Mistral AI.
- TypeSafe AI: a client for typed questions, structured answers and the choice of a tool.
- Foundry Local: a client for models on this computer. The program brings the way to the service, or the feature `sdk` does.
- `execute_code` in Monty, an interpreter for a part of Python without access to the computer, and in Hyperlight, a small virtual machine. Files, network, tools, time, memory and output have rules and limits. The program brings the interpreter or the machine, or the features `pool` of Monty and `wasm` of Hyperlight do, and without one the code does not run.
- Tools, prompts, skills, sampling and questions of MCP servers over HTTP and child processes, with a sign-in for each person, limits, long tasks and tools that the model loads when it needs them. A program can list resources and templates and ask for values of an argument. The feature `mcp-oauth` signs a person in at the server itself.
- `Agent::note` and `ContextProvider::note`: a host tells an agent which messages it kept itself and which questions a person closed. The security labels of a stored conversation stay right with it, also when a run fails.
- AG-UI: an agent or a workflow for a screen, with streams of events, shared state, approvals, tools of the screen, stored conversations and surfaces of A2UI. The endpoint works with every web framework, and the feature `axum` has a route. One person never sees or stops the work of another one, and a conversation has one run at a time. A chat client for such an endpoint is there too.
- A person who approves a call sees which arguments the program sets, for example with `force_values` of an MCP server. The text is "set by the program", and the value of the model is not shown.
- A local shell for an agent, with one session or a new shell for each command, a policy, limits of the output, an approval and a hook. A stopped or dropped run ends everything that the command started.
- A local shell can get only the variables of the program that you name (`LocalShellOptions::inherit`). A command does not run when its working directory is gone.
- The same shell in a container, without network and without rights by default.
- A context provider that tells the model which shell, system and programs it has.
- `execute_code`: the model writes Python code that calls the tools of the agent. The code is checked first, and it runs in its own process with limits. This is no sandbox.
- Agents on other machines over the A2A protocol, and a server that offers an agent to others: with tasks, streams, conversations, separate callers, and a card with the skills of the agent.
- A store of A2A tasks can keep them by owner (`OwnedTaskStore`). The ready one in memory does, so a list costs only the tasks of the caller.
- With the feature `workflows` of the crate for A2A, a workflow gets a card from its types, takes its input from a message and gives its outputs as parts.
- Vector stores for Qdrant, Azure AI Search and Azure Cosmos DB over HTTP, and for MongoDB and Azure DocumentDB with the driver of MongoDB. Each one is an own crate, or a part of one, and passes the conformance tests.
- Context for an agent from an index or a knowledge base of Azure AI Search.
- Redis and Valkey: a chat history that keeps calls and results together under a limit, a memory with a search for words and meanings, and a vector store with hashes or JSON documents.
- A screen for developers on the own computer (DevUI): it runs the agents and workflows of a program or of a folder with YAML files, and shows events, traces, checkpoints, questions and approvals. With the program `devui`, a token, checks against foreign web pages, and one screen for several agent servers.
- Agent hooks of the AGENT-HOOKS-0.1 contract: hooks see what an agent does at eight points, and can refuse or change it, from code, from a document or in a session of the program. Nothing that a hook refused is saved, also with a loop and with an agent in another program.
- Graph workflows: typed executors and edges that are checked before the run, rounds with checkpoints as JSON, questions to a person, workflows in workflows, agents as executors, a workflow as an agent, workflows as one async function, and drawings with Graphviz and Mermaid. The feature `evaluation` scores the agents and the output of a workflow. Checkpoints live in memory, in files, or in Azure Cosmos DB (feature `checkpoints` of the crate `cosmos`) with a wall between persons.
- The Responses host in Microsoft Foundry takes toolboxes (`ResponsesHost::offer_toolboxes`): each answer opens them for its own caller, asks for a consent when one is needed, and ends the connections. It also binds each session to its hosted user.
- Agents as a bot of Telegram: functions for the JSON of the Bot API, a bot client that shows its token nowhere, and a server for the webhook with a secret, a rule for the chats, sessions for each person, limits, and answers that grow in the chat.
- Agents behind the chat window of OpenAI ChatKit: the JSON of threads, items and events, a converter from the items of a thread to messages, and events for the browser from the answer of an agent.
- Workflows from YAML: `formula_limits` of a `WorkflowFactory` sets the most characters and levels of a formula.
- Formulas of YAML: dates and times (`Now`, `Date`, `DateAdd`, `DateDiff`, `Weekday` and others), formats for dates and numbers in `Text`,
  and languages in `Text`, `Value` and `DateValue`. `FormulaClock` sets the clock and the time zone.
- Formulas of YAML: `AddColumns`, `DropColumns`, `ShowColumns`, `RenameColumns`, `SortByColumns`, `Summarize`, `Patch`, `Column`,
  `ColumnNames`, names for a row (`Local.orders As Order`), trigonometry, logarithms, `StdevP`, `VarP`, `Dec2Hex`, `Hex2Dec`, `UniChar`,
  `EncodeUrl`, `EncodeHTML`, `PlainText`, `IsNumeric`, `IsBlankOrError`, `Error` with `FirstError` and `AllErrors`, `GUID`, `Rand`,
  `RandBetween` and `Shuffle`. `FormulaRandom` sets the random numbers, and a restart does not choose again.
- Formulas of YAML count as the engine of Microsoft: a blank argument does not count in `Average` or `Min`, an empty text is zero in a
  calculation, `Sort` puts `é` next to `e`, and functions such as `Abs` and `Concatenate` take a table and give one.
- Hosts in Microsoft Foundry: one server can have several protocols for one agent, and refuses a second agent. `bind_hosted_user` binds a session to the first user of it, and refuses it for another one.
- `ToolChoice` has no public fields. `only` gives an error for a choice that contradicts itself, for example "exactly `delete`" with "only `read`". Every model client keeps the list of allowed tools: it sends the list where the service has a field for it, and only the allowed tools elsewhere.
- What waits for a slow reader of an A2A server has a limit in bytes (`A2AServerBuilder::waiting_bytes`). A text that the agent replaces is replaced for the caller too, and an answer that comes only at the end of a run is not lost.
