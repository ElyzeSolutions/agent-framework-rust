# Changelog

## Unreleased

- First version, in development.
- A call of a tool runs only when the provider confirmed the end of the answer: not after a filter, a guardrail, a limit, a failure or a cut stream. `confirm_answer` and `confirm_end` give the same rule to your own chat client.
- Skills in code and in folders, with resources, scripts and a cache.
- Embeddings, vector stores, filters and search as a tool, with a store in memory and conformance tests for the author of a store.
- Evaluations: checks of answers in the program, a trait for services that score, gates for a build, and runs of an agent with test questions.
- Settings of a client or a store from the program, a `.env` file and the environment, with secrets that no log shows.
- Long-term memory with Mem0 as a context provider, for the platform and for a server of your own.
- Policies of Microsoft Purview as a middleware for an agent and for model calls. A forbidden prompt does not reach the model, and a forbidden answer does not reach the reader.
- Documents, images, sound and videos for every model, read by Azure Content Understanding: as a text with fields and pages in the context, or in a store for search.
- Live texts of the Responses API say what they are for, where they belong and where they end. Texts and function calls that come only at the end of a stream arrive, and a stream in the background can go on after each event.
- Vector stores in PostgreSQL with `pgvector`, in SQL Server 2025, in Oracle AI Database 26ai, and in DuckDB behind a feature, on one shared crate for SQL databases.
- Spans, measurements and log lines for agents, model calls and tools, with the names of the GenAI conventions of OpenTelemetry. Private texts are only there when the program allows it.
- Spans for workflows: build, run, executors, edges and messages, with links from an executor to the senders of its messages, also after a restart from a checkpoint.
- Agents and workflows from YAML: models, tools, MCP servers and output schemas, and workflows with variables, conditions, loops, questions to a person, agents, tools, HTTP and MCP. Formulas have the syntax of PowerFx. A definition reaches only what the program registered or allowed.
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
- Tools, prompts, skills and sampling of MCP servers over HTTP and child processes, with a sign-in for each person, limits, long tasks and tools that the model loads when it needs them.
- A local shell for an agent, with one session or a new shell for each command, a policy, limits of the output, an approval and a hook. A stopped or dropped run ends everything that the command started.
- A local shell can get only the variables of the program that you name (`LocalShellOptions::inherit`). A command does not run when its working directory is gone.
- The same shell in a container, without network and without rights by default.
- A context provider that tells the model which shell, system and programs it has.
- `execute_code`: the model writes Python code that calls the tools of the agent. The code is checked first, and it runs in its own process with limits. This is no sandbox.
- Agents on other machines over the A2A protocol, and a server that offers an agent to others: with tasks, streams, conversations, separate callers, and a card with the skills of the agent.
- Vector stores for Qdrant, Azure AI Search and Azure Cosmos DB over HTTP, and for MongoDB and Azure DocumentDB with the driver of MongoDB. Each one is an own crate, or a part of one, and passes the conformance tests.
- Context for an agent from an index or a knowledge base of Azure AI Search.
- Redis and Valkey: a chat history that keeps calls and results together under a limit, a memory with a search for words and meanings, and a vector store with hashes or JSON documents.
- Graph workflows: typed executors and edges that are checked before the run, rounds with checkpoints as JSON, questions to a person, workflows in workflows, agents as executors, a workflow as an agent, workflows as one async function, and drawings with Graphviz and Mermaid. The feature `evaluation` scores the agents and the output of a workflow. Checkpoints live in memory, in files, or in Azure Cosmos DB (feature `checkpoints` of the crate `cosmos`) with a wall between persons.
