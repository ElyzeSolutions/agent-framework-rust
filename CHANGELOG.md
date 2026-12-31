# Changelog

## Unreleased

- First version, in development.
- Skills in code and in folders, with resources, scripts and a cache.
- Embeddings, vector stores, filters and search as a tool, with a store in memory and conformance tests for the author of a store.
- Evaluations: checks of answers in the program, a trait for services that score, gates for a build, and runs of an agent with test questions.
- Settings of a client or a store from the program, a `.env` file and the environment, with secrets that no log shows.
- Long-term memory with Mem0 as a context provider, for the platform and for a server of your own.
- Policies of Microsoft Purview as a middleware for an agent and for model calls. A forbidden prompt does not reach the model, and a forbidden answer does not reach the reader.
- Documents, images, sound and videos for every model, read by Azure Content Understanding: as a text with fields and pages in the context, or in a store for search.
- Live texts of the Responses API say what they are for, where they belong and where they end. Texts and function calls that come only at the end of a stream arrive, and a stream in the background can go on after each event.
- Requests to the model name the framework in `User-Agent`. Requests to Azure also say which features the process used. Two variables switch it off, the same ones as in Python.
- A client of the Chat Completions API, at OpenAI, at Azure and at other services with the same API. A dialect holds what such a service does in its own way.
- A client of the Embeddings API, at OpenAI, at Azure and at other services with the same API.
- Tools, prompts, skills and sampling of MCP servers over HTTP and child processes, with a sign-in for each person, limits, long tasks and tools that the model loads when it needs them.
