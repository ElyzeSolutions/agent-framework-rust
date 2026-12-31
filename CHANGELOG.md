# Changelog

## Unreleased

- First version, in development.
- Skills in code and in folders, with resources, scripts and a cache.
- Embeddings, vector stores, filters and search as a tool, with a store in memory and conformance tests for the author of a store.
- Evaluations: checks of answers in the program, a trait for services that score, gates for a build, and runs of an agent with test questions.
- Settings of a client or a store from the program, a `.env` file and the environment, with secrets that no log shows.
- Long-term memory with Mem0 as a context provider, for the platform and for a server of your own.
- Policies of Microsoft Purview as a middleware for an agent and for model calls. A forbidden prompt does not reach the model, and a forbidden answer does not reach the reader.
- Layers around a model client: a cache of answers whose scope says who shares them, a choice between several clients by a rule or by meaning, a second client when the first one fails, smaller requests, and only the tools that fit the question.
- Documents, images, sound and videos for every model, read by Azure Content Understanding: as a text with fields and pages in the context, or in a store for search.
- Live texts of the Responses API say what they are for, where they belong and where they end. Texts and function calls that come only at the end of a stream arrive, and a stream in the background can go on after each event.
- Tools, prompts, skills and sampling of MCP servers over HTTP and child processes, with a sign-in for each person, limits, long tasks and tools that the model loads when it needs them.
