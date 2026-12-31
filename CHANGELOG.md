# Changelog

## Unreleased

- First version, in development.
- Skills in code and in folders, with resources, scripts and a cache.
- Embeddings, vector stores, filters and search as a tool, with a store in memory and conformance tests for the author of a store.
- Evaluations: checks of answers in the program, a trait for services that score, gates for a build, and runs of an agent with test questions.
- Settings of a client or a store from the program, a `.env` file and the environment, with secrets that no log shows.
- Live texts of the Responses API say what they are for, where they belong and where they end. Texts and function calls that come only at the end of a stream arrive, and a stream in the background can go on after each event.
- Vector stores in PostgreSQL with `pgvector`, in SQL Server 2025, in Oracle AI Database 26ai, and in DuckDB behind a feature, on one shared crate for SQL databases.
- Tools, prompts, skills and sampling of MCP servers over HTTP and child processes, with a sign-in for each person, limits, long tasks and tools that the model loads when it needs them.
