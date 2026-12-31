# Differences from Microsoft Agent Framework for Python

This file lists what this version does in another way on purpose.

## Contents and messages

- When the parts of two reasonings come in turns, each signature goes to its own reasoning. Python makes a separate content of it.
- An approval request that uses the call id of a finished call again belongs to its own result. In Python a compaction can separate them.
- `Debug` shows no text of an exception, no header value, no query of an address and no value of an open field.

## OpenAI client

- An output item or a part of a message with an unknown type stays in its place as an unknown content. The next request sends the item
  back. Python leaves it out.
- A result, a citation or a search that comes two times without an id appears once.
- A request that names a conversation and a previous response is an error before it is sent, because the service refuses it. So are two
  different conversations. Python sends both or drops one of them.
- A strict schema with an object that is open on purpose is an error that names the place. Python sends it, and the service refuses it.
- A schema without a format around it closes its nested objects too. Python closes only the outer one. If an object is open on purpose,
  the strict mode is off, because nobody asked for it.

## Skills

**Files**

- Each file is opened step by step from the trusted root, and no step follows a link. Python checks the path and then opens it, so
  somebody can exchange a folder in between.
- A `SKILL.md` that is not UTF-8 skips only this skill. In Python the complete source fails.
- Only normal files are read. A pipe would stop the run.
- The skills of a folder come in the order of their paths, not in the order of the disk.
- The head of a `SKILL.md` can be nested up to 64 levels.
- On a system that is neither Unix nor Windows, no file is read.

**Skills in code**

- Two resources or two scripts of one skill cannot have the same name, also not with other upper and lower case.
- A later change of the name, the description or the compatibility is checked too.
- The arguments of a script are checked: a wrong type is an error, and an unknown name is an error unless the schema is open.
- Values of the program are in the context of a call. They are never mixed with the arguments of the model.

**Provider**

- `SkillsProvider::from_source` has no hidden cache. A shared list could show the skills of one person to another one.
- The template of the prompt is checked when the provider is built, not in the first run.
- The text of an error is not in the log, because it can hold private data.
- The rules that approve tools of skills do not approve a tool of a server with the same name.

**Only in this version**

- `PreloadSkills` puts the text of a skill into a run before the first call of the model.
- `SkillsProvider::require_skill` makes a tool wait for its skill.
- `LoadedSkillsLimit` hides the oldest texts of skills above a number of tokens.
- `SkillsProvider::without_scripts` leaves out the tool that runs scripts.

## OpenAI Responses client

**Live texts**

- A text that comes only with the event at its end is shown. Python drops it from the stream.
- The end of each text says `Done`. When the final text is not what the reader has, it comes complete and with `MergeMode::Replace`.
- Two tests of Python send the event at the end alone: `test_streaming_completed_text_preserves_annotations_without_replaying_text` and
  `test_streaming_completed_text_without_annotations_emits_no_content`. Here they send the text first and then its end, and still prove that
  nothing is shown twice.

## Amazon Bedrock

**Connection**

- Requests are signed by the crate `agent-framework-rust-aws` and not by an SDK. Keys come from the program, from a `Session`, from the
  environment, or from your own `CredentialSource`. Profile files, single sign-on and the identity of a machine are not read.
- An API key in `AWS_BEARER_TOKEN_BEDROCK` or from the program goes out as a bearer token.
- The chat client also reads `AWS_REGION` and `AWS_DEFAULT_REGION`, as the embedding client does. A region with other letters than a region
  can have is an error, because it is a part of the name of the host.
- The client sends each request one time. Retries are a job of the transport. The Python SDK repeats a request itself.
- A refused login has its own kind of error, `ChatClientInvalidAuth`. The status, the code and the text of the service are in the
  `ServiceError` behind each error.

**Requests**

- Each field of the Converse API can stand in `ChatOptions::extra`. It wins over the field of the client.
- A tool result with a number, a boolean or a text goes out as text, also inside of a list. The service refuses it as JSON.
- Empty texts and empty tool descriptions are left out. The service refuses them.
- A conversation with tool calls works without tools. When the program gives no tools, the request names the ones of the history. With the
  tool choice `none` the calls and results go out as text. The service refuses both cases as Python sends them.
- Neighboring messages of one role become one message, and results find all calls before them. In Python this is so only for results.
- An id of a call that Bedrock refuses, for example of another provider, is replaced by a stable one in the call and in its result.
- `additionalProperties: false` goes only into schemas, and not into a property or a default value that looks like one. The name of a schema
  has only letters that the service takes.
- The response format "JSON without a schema" is an error, because the service has no such form.
- A mark for the prompt cache becomes a `cachePoint`.

**Answers**

- A stream that ends before `messageStop` is an error. The detail `Interrupted` says how far it came. In Python the part looks like a
  complete answer.
- Reasoning that only the service can read comes one time, when its block is complete.
- Texts with sources (`citationsContent`) keep the text and the sources.
- The end reason `model_context_window_exceeded` counts as `length`.
- The id of the request in the logs of the service stands for the id of the answer, when the answer has none.

**Embeddings**

- Up to 16 requests run at the same time. All inputs are checked before the first one.
- Errors have the kinds of other services (`Integration…`) and not the ones of a chat client.

## Cohere and NVIDIA embeddings

- Parts that make one vector together go into `CohereEmbeddingClient::embed_combined`. A list of contents gives one vector for each.
- The client for Microsoft Foundry is the same type, made with `CohereEmbeddingClient::foundry()`. An address without HTTPS is an error when
  the client is made, and not only at the first request.
- A redirect is an error. No key and no token can go to another address.
- The statuses 408 and 429 have the kind `Integration` and not `IntegrationInvalidRequest`: the same request can work later. The clients do
  not repeat it, that is a job of the transport.
- The NVIDIA client does not use the OpenAI client. `NvidiaSettings` saves the model and the address, never the key.
- An answer of NVIDIA must have exactly one vector for each text. In Python a missing vector moves the ones behind it to the wrong texts.
