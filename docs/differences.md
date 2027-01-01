# Differences from Microsoft Agent Framework for Python

This file lists what this version does in another way on purpose.

## Contents and messages

- When the parts of two reasonings come in turns, each signature goes to its own reasoning. Python makes a separate content of it.
- An approval request that uses the call id of a finished call again belongs to its own result. In Python a compaction can separate them.
- `Debug` shows no text of an exception, no header value, no query of an address and no value of an open field.

## Tools and options

- An `Option` in the type of the arguments is a value that the model can leave out. Python and .NET ask for each argument without a
  default, also for an optional type. `#[schemars(required)]` does the same: then the name must be there, also with `null`.
- The limits of a Rust type (`#[schemars(range(...))]`, `#[schemars(length(...))]`) are in the schema, and a call outside of them is
  refused, as with Pydantic. A pattern is only in the schema. A schema that the program writes itself is checked as in Python: its
  names, types and fixed values, but not its limits.
- A tool whose schema is not a JSON object is an error when a run takes the tool. In Python it is an error when the tool is made.
- `ChatOptions::to_json` and `from_json` save the options, as in .NET. The tools are not in the JSON. A name that is not known is an
  error, so that a mistake in a file is seen. In Python the options are a plain dictionary.
- A tool choice cannot contradict itself. "Exactly this function" with a list of allowed tools that does not have it is an error when the
  choice is made or read. Python takes it, and each client decides which of the two counts.
- A list of allowed tools holds for every model client. A service with a field for the list gets the list, and each other service gets only
  the allowed tools. Python drops the list for Anthropic, Bedrock and OpenAI Chat Completions, so the model can call every tool. A tool that
  the service runs is in the list with its name, the label of its server, or its type, for example `web_search`.
- A required call is an error before something is sent, when the list allows none of the tools of the request.
- After a required call, the model decides again, and the list of the tools that it may use stays. Python forgets the whole choice, so
  the next answer can call a tool that the program did not allow. Without a list, no choice goes to the service, as in Python and .NET.

## Calls at the end of an answer

A model writes a call of a tool before its provider knows how the answer ends. So each chat client confirms the calls at the end.

- A call for this program runs only when the finish reason is `tool_calls` or `stop`. After a limit, a filter, a guardrail, a refusal, a
  failure or a reason that the client does not know, the answer is an error of the kind `ResponseInvalidated`. The tool loop then goes
  back to the state before the request. Python has this rule only for Anthropic, and runs the call at the other providers.
- A stream that stops without a reason and without the last mark of the service (`[DONE]`) was cut, and it is the same error. With the
  mark and without a reason, the call runs. Tests of Python ask for this at Mistral and at Chat Completions.
- When a service gives several choices, each one needs its own good end.
- An answer without a call for this program stays an answer, whatever its reason is.
- Ollama keeps an answer that reached a limit, because a test of Python asks for the answer and its reason. Its calls are then only
  there for information (`informational_only`), also in the updates, and nobody runs them.
- A call in an answer of the Responses API that still runs in the background is only there for information. The complete answer brings
  it again.
- An AG-UI server confirms a call with the end of the run (`RUN_FINISHED`). When an answer has several runs, the run of the call
  counts, and each later run must end too. An end with the `runId` of another run is no end. Python refuses a call only after `RUN_ERROR`, and runs it when the stream was cut.
- When an answer of an AG-UI server has several runs, their messages and calls stay apart also when the server uses an id again. The open
  questions, the result and the finish reason are those of the last run. Python keeps the old ones.

## AG-UI

- Messages of a client with the role `system` or `developer` are left out, with a warning in the log. A person who writes to the agent
  must not give it instructions. `AgUiOptions::trust_client_instructions(true)` keeps them. Python always gives them to the model.
- When an approved call did not start and its question opens again, the changes of the person are gone. The next yes is for the arguments
  that the screen shows. Python keeps the changed arguments.
- A state of the client reaches the session only under a name that belongs to the program. Python protects fewer names.
- With `ConversationKeeper::Service` the client never gets the id of the conversation at the service. It gets an id of the server.
- An answer that is longer than 256 MiB ends in the client with an error. `max_answer` changes the limit. Python has none.

### Runs, approvals and snapshots

- Two tools with one name are an error, also when one is of the server and one of the client. In Python the one of the server wins.
- A question about a call shows "set by the program" for an argument of `ToolSpec::forced_arguments`, also in a workflow. The person can
  change the other arguments, one by one or all with `editedArgs`. An answer that has such an argument is refused. The events
  `TOOL_CALL_ARGS` go out before the question, and they have the value that the model wrote. The server never uses this value.
- When an agent inside a workflow asks about a call, the person can say yes or no, and cannot change the arguments: the agent runs only the
  call in its record. Python offers the change, takes it, and runs the first arguments. An executor of the program can ask with arguments
  that the person can change, but not about a call that it got from an agent: such a call has an id of the framework.
- Known limit: a change inside a workflow is not possible yet. The plan: `OwnState` gets a function that changes the arguments of an open
  question. The workflow writes them into the record of the agent inside, also in a nested workflow and after a checkpoint. AG-UI calls it
  after its check, for a workflow and for a workflow as an agent.
- A decision with `tool_approval` (yes to later calls too) counts in a workflow only when a person sends it. One in the question itself does
  not count.
- AG-UI runs no tools itself. An approved call goes back into the run of the agent, with its middleware. A call beside it that needed no
  approval waits too, because the run stops at the question.
- An approval ends only a call that this run opened. A result goes to the newest call of its id that has none. In Python an id that comes
  back in a later turn can get the result of the old one.
- A question is saved before the client sees it, and the snapshot before `MESSAGES_SNAPSHOT` goes out. A person can answer at once.
- In the result of an MCP tool that a client sends, only texts and media with an address count for the model. A file of the model service, a
  property, or another part is left out, because the client can make it up. Parts from the store stay as they are.
- Approvals of a session that nobody uses are forgotten after 7 days.
- A yes that waits for the other answers ends with the time of its question, as in Python. The next request gets one error, and the one
  after it works again. In Python each request fails until the record is gone.
- A client can send a result for a call that still waits. The run does not get it, but the security labels count it, because the stored
  conversation has it.
- The endpoint tells every agent around `SecureAgent` which messages come from its store (`Agent::note`). An agent that wraps another one
  must pass this on, and an agent with own context providers gives it to them. Python looks for the context providers of the agent, and does not find them behind a wrapper.
- The state for the model keeps letters that are not ASCII. Python writes them as `\u....`.
- A partial text of a predicted state can have escaped quotes. Python cuts the text at the first one.
- An error in the stream has the kind of the error (`ErrorKind`) as its code, and no text of a provider.

### Endpoint

- The function for the scope and the layers of the program are in place of the dependencies of FastAPI.
- A body above 32 MiB is a 413, and a body that is not JSON by its content type is a 415. Python has no limits.
- A detached run whose reader takes nothing for 60 seconds goes on without the reader. Python waits.
- One scope can have a quarter of the detached runs (`max_detached_per_scope`). One more is a 429. In Python one person can take all places.
- `MemorySnapshots` is full: the scope with the most threads loses its oldest one. Python drops the oldest one of all people.
  All snapshots together have at most 1 GiB (`total_bytes`), and there the scope with the most bytes loses one. Python counts no bytes.
  A snapshot that is larger alone is not saved, and the one before stays.
- The last event of a run comes when the thread is free again, so the next request gets no 409.
- When a person stops one call and allows another one of the same answer, the model reads "rejected by user" for the first one.
- Arguments of a client for a call that never started are dropped, with a warning in the log.
- The client refuses a `resume` value with a wrong form before it sends it.
- A thread has one run at a time also without `detached`. The next request waits up to one minute for the run before it, and then it gets
  a `RUN_ERROR` with the code `THREAD_BUSY`. In Python both runs read the same conversation, and the later one writes over the other.

### Client

- The client sends `threadId` and `runId` in camel case, as the protocol says. Python sends snake case.
- When a stream breaks after a call for a tool of the client, the answer is an error and nobody runs the tool.
- An event that is not JSON is left out. The log has its length and not its text.

### Workflows

- `RUN_ERROR` is the last event. In Python more events can follow.
- A second request for a workflow that still runs gets `WORKFLOW_BUSY`. In Python both runs meet in one workflow.
- After a run that a client cut or that failed, the messages inside the workflow are gone, and its open questions come again with the next
  request. In Python the next run takes the old messages too.
- When the client only cancels questions, the outputs and the new questions of the workflow are shown. Python drops them.
- A workflow can also be served as an agent. When the client cancels its question, a question that comes up after that is taken back too,
  because nobody sees it. In Python it stays open, and the next message of the person fails.
- A shared workflow also serves only the first scope when no executor is an agent executor, but one starts agents itself, keeps the
  conversation of a team or comes from a definition. The same is true for a function as an agent. Python binds only agent executors, so
  another person could go on with the state of the first one.
- An executor cannot send `RUN_STARTED` or `RUN_FINISHED`.
- The workflow of a thread is forgotten after 7 days without use, and the oldest goes when a scope has more than 1,000. When
  all 1,000 work at the same time, a new thread gets `WORKFLOW_BUSY`. All scopes together have at most 10,000. A live workflow has no size
  that can be measured, so this limit is a number of threads. Python keeps all.
- The reason of an error is in the log only when the workflow has `sensitive_data(true)`. The client gets the code and a general text.
- A client that brings an own checkpoint cannot throw away an open question of another thread in a shared workflow. It gets
  `WORKFLOW_RESUME_NOT_FOUND`.
- An instruction (`system`) in an answer to a question is refused. In a record with messages, a message of the model and a call or a
  result of a tool are refused too, because the person cannot have written them. The field `function_results` of an answer to an agent of
  a definition is allowed: the workflow asked for these results.

### Surfaces (A2UI)

- The program names the model that designs a surface. Python takes the client of the agent.
- `generate_a2ui` is a normal tool of the run. It waits for the tools before it. Python has an own loop for it, and a second one for agents
  that do not run their tools. An agent that leaves its calls to the caller makes no surfaces in Rust.
- When a tool ends the run, or when an exact limit is reached, the call for the surface gets a result that says so. In Python it stays
  without a result, and the next request to the model has an open call.
- The catalog that the program names always wins over the one of the client.
- When the model for the surface fails, the model of the agent and the client read only that it failed. Python gives them the error text.
- More than one result in one tool message is read. Python reads the first one, so it can miss the surface that must change.
- The check reports at most 20 circles.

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
- A number or a yes/no in the place of the arguments of a script is an error that names the kind of the value. Python takes `0` and `false`
  as no arguments.
- Values of the program are in the context of a call. They are never mixed with the arguments of the model.

**Provider**

- `SkillsProvider::from_source` has no hidden cache, as in Python. A shared list could show the skills of one person to another one. .NET
  always adds a cache.
- `CachingSkillsSource` has a limit for all keys together: 128 MiB and 10,000 entries (a list or a skill), see `SkillsCacheLimits`. The
  longest unused list goes first. Python and .NET have no limit.
- `CachingSkillsSource` without a key keeps nothing for a source whose skills belong to the person who asks (`SkillsSource::is_personal`),
  for example the skills of an MCP server with `Credentials`. In Python and .NET all persons then share the list of the first one.
- The model gets the text of a failed script when the tool loop allows it for all tools (`shows_errors_to_model`). .NET has one more setting
  for skills.
- The template of the prompt is checked when the provider is built, not in the first run.
- The text of an error is not in the log, because it can hold private data.
- The rules that approve tools of skills do not approve a tool of a server with the same name.

**Only in this version**

- `PreloadSkills` puts the text of a skill into a run before the first call of the model.
- `SkillsProvider::require_skill` makes a tool wait for its skill.
- `LoadedSkillsLimit` hides the oldest texts of skills above a number of tokens.
- `SkillsProvider::without_scripts` leaves out the tool that runs scripts.

## Histories

- A history refuses a message that nobody could read again, for example one with more than 120 lists inside each other. Then it saves no
  message of this save. Python saves it, and later the complete conversation is unreadable.
- When the model reads none of the histories and each model call is saved, the run keeps its own calls in memory until its end, also without
  a session. Python adds a history in memory to the agent, and only for a run with a session.
- A session whose service id is not a text or an object is not saved as a file, because nobody could read the file again.
- A history that hides the messages of a compaction also knows its visible part when a caller sends it back. Python saves it again.
- A save can work although the run hears of an error, for example when the answer of the database gets lost. The next run then finds the
  calls of this run in the history by their framework ids, and does not save or send them a second time. Python has them two times, and a
  service refuses this conversation.
- After a run, the session forgets the results of its tools when each history that the model reads has saved. A store that is only written
  counts only when the model reads none. In Python the first history that saves the input is enough: when the save of an audit works and
  the one of the history fails, the next run knows neither the question nor the results, and the tools can run again. Here the next run
  brings them again, and an audit that had them already gets them a second time.
- When one history has the questions and another one has the answers, and the save of the question fails, the next run has the question,
  the call and its result one time each. Python looks for them only at the end of the histories, so the model gets the call and its
  result two times when the answer is behind them.
- When the caller sends the same message again after such an error, and the history has the complete run already, the message is a new
  question.
- In a vector history, an empty id of a message counts as no id. In Python all messages with an empty id are one record, so only the last
  one stays.
- Several messages of one save with the same id are all kept in a vector history. Python keeps the last one.
- A save puts its messages behind all others of a vector history, also when a clock does not go or is behind. In Python two saves in one
  tick of the clock can change places.
- A history can have filters, as in .NET: for the messages that the model gets from it, for the input and for the answers that it saves
  (`filter_loaded`, `filter_input`, `filter_answers`). Python has only a switch for the input and one for the answers.
- After an unclear answer, the history in Azure Cosmos DB compares all messages of the batch and not only the first one.
- Azure Cosmos DB keeps numbers with 53 bits and writes `1.0` as `1`. The history has the exact text of such numbers of a message in the
  field `exact_numbers`, so they come back as they were. In Python they change. Python can read these documents.

## Todo lists and files of the harness

- A todo list with a blank title is an error before the old list is replaced. Python saves it and cannot load it again.
- Spaces at the ends of a file name stay, as in .NET. Python takes them away, so ` report.txt` in a list leads to `report.txt`.
- A name on the disk that a path cannot reach, for example one with a `\` on Unix, is not in a list and not in a search. In Python its path
  leads to another file.
- A file is opened folder by folder, and no step follows a link, so nobody can exchange a folder in the middle of a call. On Windows the
  folders on the way stay open for that. Only an empty folder can become a junction there while it is open. Python checks the path and
  then opens it.

## Mem0

- `Mem0Client` writes the requests itself, so the library of Mem0 is not necessary. It does not send the usage data that the library
  sends, and it does not call the service when it is built.
- A scope can also have the id of a conversation (`run_id`).
- An id that is empty or has only spaces counts as missing. In Python it goes to the service.
- A memory without a text is left out of the prompt.
- An error and a log line have no text of a person. `Mem0Provider::with_log_text` shows it.
- `Mem0Provider::skip_failed_storage` lets a run go on when the service does not store the messages. Without it the caller gets the
  error, as in Python.

## Purview

- One `PurviewProcessor` makes the middleware for the agent and the one for model calls. Both share one client, one cache and one line of
  work in the background. In Python each middleware has its own.
- Attach the middleware first. The first middleware is always the outermost one here, so it checks what all others made of an answer.
  In Python the last one has the final word on a stream, and the first one on a whole answer.
- An answer of the service that is not JSON is no permission: the run fails. Python reads it as an answer without a rule, so the text gets
  through. An answer without a body to a request that nobody waits for is fine.
- Scopes that cannot be read are not kept. Python keeps them for hours as "no policy".
- A failed check of an answer comes to the reader through the stream, also when the caller reads only the whole answer.
- An error and a log line have the status of the service, but not its text, because the service can repeat what a person wrote.
- The name of a file is checked too, and a file with a small mistake in its base64 is still read.
- The work in the background has limits (`waiting_jobs`, `running_jobs`), as in .NET. `PurviewProcessor::shut_down` waits for the rest, so
  no record is lost at the end of a program.
- A value that is larger than the whole cache is not kept. In Python it stays and removes all others.
- An id of a conversation that a header cannot have gets a new id for the request.
- A credential that cannot choose a tenant is an error when a check asks for one. In Python a function that gives a token, and some
  credentials, leave the tenant out without a word, so the token can be of another tenant. `OneTenant` names the tenant of such a
  credential.

## Sign-in to Azure

- Python programs give a client a credential of `azure-identity`. `AzureCredential` does the same work with the official library for Rust.
- `AzureCredential::default_chain` knows an app with a secret, a workload identity, a managed identity, the Azure CLI and the Azure
  Developer CLI. The chain of Python knows more, for example Visual Studio Code and PowerShell. The library for Rust does not have them.
- An app with a certificate is an error with a reason. The other ways of the library work with `AzureCredential::from_library`.
- `AZURE_TOKEN_CREDENTIALS` with a value that nobody knows is an error, and the chain does not start.

## Azure Content Understanding

**Requests**

- `ContentUnderstandingClient` writes the requests itself, so the library of the service is not necessary. The credential goes only to the
  endpoint of the program, also when the service names another address for a result.
- The state of a session keeps the id of an analysis. Python keeps a token of its library, which only Python can read. An analysis that
  Python started and that is not ready fails here with a reason, and the person can send the file again.
- `content_range` also works for a file inside of the message. Python uses it only for an address.
- A short failure while the client waits for a result does not end the analysis.

**A run**

- Several files are read at the same time (up to 4), so their waiting times do not add up.
- The state changes at the end of all work. After a run that somebody stopped, the person can send the same file again. Two runs of one
  session at once keep the files of both.
- After a failure, the name of a file is free again. Python refuses the same name for the rest of the session.
- A media type can have parameters, capital letters or an older name (`audio/x-wav`). A file name also comes from the content itself.
- A name has no hidden letters, for example letters that change the direction of the text.
- An error shows the code and the message of the service, but never the query of an address, because it can be the key of a file. The log
  has no name of a file and no message.
- `list_documents` sorts the files by name.

**Store for search**

- When the time ends after the upload of a file, a later run waits for the index and does not upload the file again.
- A file that the store cannot index is an error. Python says that the model can search in it.
- The model learns when a late file is in the store, and when a late upload failed.
- A file without text is not in the store. The model gets its fields and learns that there is no text. Python tells it to ask again in a
  moment.
- `ContentUnderstandingProvider::close` tries each file. Python stops at the first one that fails.

**Text for the model**

- The form is the one of `to_llm_input` in `azure-ai-contentunderstanding` 1.2.0b3. A text that YAML would read in another way gets quotes
  in more cases, for example one that ends with a colon.

## OpenAI Responses client

**Live texts**

- A text that comes only with the event at its end is shown. Python drops it from the stream.
- The end of each text says `Done`. When the final text is not what the reader has, it comes complete and with `MergeMode::Replace`.
- Two tests of Python send the event at the end alone: `test_streaming_completed_text_preserves_annotations_without_replaying_text` and
  `test_streaming_completed_text_without_annotations_emits_no_content`. Here they send the text first and then its end, and still prove that
  nothing is shown twice.

**Allowed tools**

- The list names a tool of the service by its type, and an MCP server by its label. Python writes each name as a function.
- An empty list goes out as the choice `none`.

**Parts that come only at the end**

- Reasoning that comes only with the end of its item is shown, and so are arguments of a call that were not complete before. Python drops
  both from a stream.
- A stream that has only its last event, for example the one of an old answer, gives the items of this event. In Python the answer is empty.
- The citation `doc_3` is the fourth document of Azure AI Search, also when a document before it has no address. Python counts only the
  documents with an address, so a citation can get the address of another one.

## Names and marks for the services

- The framework calls itself `agent-framework-rust` with its version. The list of features and their numbers are the ones of Python.
- A name of a host that is not a normal part of a header is refused with a warning. Python writes it.
- The mark of the memory in files is missing, because the list of Python has no number for it.

## Streams of a service

- A line or an event of more than 256 MiB ends the stream with an error, for each client that reads with `LineReader` or `EventReader`. A
  service that sends one without an end could fill the memory. Python leaves this to the library of each service.

## Amazon Bedrock

**Connection**

- Requests are signed by the crate `agent-framework-rust-aws` and not by an SDK. Keys come from the program, from a `Session`, from the
  environment, from the files of a profile, or from your own `CredentialSource`. The client starts no single sign-on, takes no role and does
  not ask for the identity of a machine. The error for such a profile says so.
- Half a key in the usual variables is an error, and the profile is not used then. So a mistake does not change who sends the request.
- When the clock of the machine is wrong by some minutes, the service refuses the signature. The client then takes the time of the service
  and sends the request one more time.
- An API key in `AWS_BEARER_TOKEN_BEDROCK` or from the program goes out as a bearer token.
- The chat client also reads `AWS_REGION` and `AWS_DEFAULT_REGION`, as the embedding client does. A region with other letters than a region
  can have is an error, because it is a part of the name of the host.
- The client sends each request one time. Retries are a job of the transport. The Python SDK repeats a request itself.
- A refused login has its own kind of error, `ChatClientInvalidAuth`. The status, the code and the text of the service are in the
  `ServiceError` behind each error.

**Requests**

- Each field of the Converse API can stand in `ChatOptions::extra`. It wins over the field of the client.
- When a program allows only some tools, the service gets only these. When it allows none, the request is the one for the choice `none`.
- A tool result with a number, a boolean or a text goes out as text, also inside of a list. The service refuses it as JSON.
- Empty texts and empty tool descriptions are left out. The service refuses them.
- A conversation with tool calls works without tools. When the program gives no tools, the request names the ones of the history. With the
  tool choice `none` the calls and results go out as text. The service refuses both cases as Python sends them.
- Neighboring messages of one role become one message, and results find all calls before them. In Python this is so only for results.
- An id of a call that Bedrock refuses, for example of another provider, is replaced by a stable one in the call and in its result.
  No other open call has the new id.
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
- `NvidiaSettings` saves the model and the address, never the key.
- The NVIDIA client checks all inputs before the first request. In Python an input that is no text can fail after some requests.

## OpenAI Chat Completions client

**Requests**

- The result of a tool is always a message with the role `tool`. Python gives it the role of the message in which it came, and the service
  refuses that.
- What the model says between a call and its result goes out in the message of the call: more calls, and texts. The service refuses a call
  whose result does not follow directly, and Python sends several messages. A history with one message for each call gives such messages,
  for example the one of the Responses host in Foundry.
- A call without arguments has the arguments `{}`. Python sends null, and the service refuses it.
- Reasoning is never on the result of a tool. It goes to a message of the model.
- Reasoning of another service, which is no JSON, is not sent. In Python the request fails.
- A file of the service goes out by its id. Python leaves it out.
- A continuation token and a conversation without any message for the model are errors before something is sent.
- The option `instruction_role` does not exist. Python keeps it and never uses it in this client.
- A strict schema with an object that is open on purpose is an error before something is sent, as in the Responses client. The service
  refuses such a schema.
- A stream with the option `n` above 1 is an error before something is sent. Python mixes the answers.
- OpenAI gets all tools and the list of the allowed ones in the field `allowed_tools`, so the prompt cache stays valid. The address decides:
  `api.openai.com` or a region of it. Azure and each other service get only the allowed tools.

**Answers**

- A stream without the event at its end and without a reason for the end is an error. Python gives the part that came as a complete answer.
- The final answer of a stream has all pieces of `reasoning_details`. Python keeps only the last one, and the next request is then not
  complete.
- One answer has one id, also when a service sends another one in each piece.
- When a service gives each call the number 0, a new id with a name starts a new call.
- An error in a body with a status of success is an error.
- A whole answer with one choice has the id of the answer as the id of its message. Python has it only in a stream.
- `logprobs` and `system_fingerprint` are absent when the service sends none. In Python they are there as null.
- A call of a tool that is no function (for example `custom`) is a content of an unknown type, with the call in `openai.tool_call`. In a
  stream it comes one time, when it is complete. The next request sends it back, so the program can answer it with a result. Python drops
  the call, and the answer looks empty.

**Only in this version**

- `CompletionDialect` holds what another service does in its own way. `ReasoningField` is ready for services that send the reasoning of the
  model as a text, for example in the field `reasoning_content`.

## OpenAI Embeddings client

- An answer that does not have one vector for each text is an error. Python gives what came, so a vector can belong to another text.
- A refusal has a kind for embedding clients, for example `IntegrationInvalidAuth`. Python gives the exception of the OpenAI library.
- Both forms of a vector (`base64` and numbers) are read, whatever the request asked for.
- A text for `base64` that has a wrong letter is an error. Python drops the letter and reads the rest.

## MCP servers

**Connections and persons**

- Each person has a connection and lists of their own, so persons do not wait for each other. Python has one connection and makes it new
  when the person changes.
- `McpToolset::close` also ends the work of runs that still connect, so nothing connects after it.
- A call whose connection ended while it was open is not repeated: the server can have done the work already, for example a payment.
  Python repeats it. A request that never went out is repeated one time, as in Python.
- A redirect to another origin is an error. Python follows it without the headers of the person.
- An ended sign-in is `McpError::SignInNeeded` in the causes of the error. A run without a sign-in sends nothing.
- When a server refuses a token (HTTP status 401, or 403 with `insufficient_scope`), `Credentials::headers_after` can give a new one, and the
  same request goes out again. The refusal names the missing rights. The headers must name the person (`CallHeaders::of`). Python leaves this
  to the HTTP client of the program.
- With the feature `oauth`, `oauth::SignIn` has the complete sign-in: it finds the authorization server, registers the program, shows the
  page through the program and keeps the tokens in its store. Python gives a program the provider of the MCP SDK (`OAuthClientProvider`) for
  its HTTP client. These rules are stricter than there:
  - A server without `S256` in its metadata gets no sign-in, and no address is guessed when the metadata are missing.
  - An address of a server in the internet must have `https` and no private number. The program can name the servers that it trusts.
  - Each person has an own sign-in in the store. One refresh or page of a person is open at a time.
  - A token that the server refuses is refreshed first. A page opens only when this does not help, or when a right is missing.
  - A right that the server did not give is not asked for again.
- A JSON value of the program goes to a tool only when the program allows its name with `McpServerBuilder::forward_values` or
  `extra_arguments`. In Python a server gets each value whose name it writes into its schema, for example a token for another server.
- `McpServerBuilder::force_values` is for values that decide rights, for example a tenant. The value of the program replaces the one of the
  model, and without one the call is an error. With `forward_values` the model wins, as in Python. A person who approves the call sees the
  text "set by the program" for it. `McpServerBuilder::force_value` gives one value that is the same in each call.
- When a model call for a server fails (sampling), the server gets only the fixed text "Failed to get chat message content." Python adds the
  text of the error, which can have an address or an account. The program gets the cause with `Sampling::on_failure`, and in the error of
  its own call when the server asked in place of a result.
- The arguments of a command that starts a server are in no error, log line, `Debug` text or target, because one of them can be a key. The
  texts have the program and the number of its arguments. Python shows the whole command line in the error of a failed start.
- `ServerCommand::inherit_environment` gives a child process all variables of the program. Without it, the process gets only the usual
  ones, as in Python.
- The token of the person is taken out of the text of an error when a server repeats it there. Python gives the text to the model as it is.
- The values of the headers are taken out of the log lines of a server. A line has a limit, and a server can write 600 lines in a minute.

**Lists and results**

- An answer of a server has a limit of 16 MiB, and all pages of a list together have the same one.
- All pages of a list together have two minutes (`McpServerBuilder::discovery_timeout`), then the error is `McpError::DiscoveryTimedOut` and
  the old list stays. Python has a limit only for each request. The time for the connection does not count.
- `max_result_chars` limits the text for the model of a result, a prompt and an error.
- The list of tools that the model loaded is in the session under a key of the framework (`_mcp.loaded.<server>`), so a screen cannot
  write it.
- A tool that says that it failed gives its text, and the program finds the whole result as a detail of the error (`FailedResult`). The
  detail is in no `Debug` text. In Python the error has it as `inner_exception`.
- The copy of a result has what the server sent. The MCP SDK of Python adds the field `resultType`.
- Each call asks the server for its progress (`progressToken`), because the MCP SDK of Rust does it always.
- The complete result for the program is a property of the function result, not a mark on its contents. After a pause for an approval, its
  limit for the run starts new. In Python the used part is stored in the session.
- A wrong setting is an error when the server is built, not at the first use.
- An image that goes back to a server in an answer of the model is Base64, as the protocol says. Python sends the `data:` address.
- A server can ask the person something (elicitation) when the program sets `McpServerBuilder::elicitation`; without it the answer is "decline".
  The question names the server. The answer to a form is checked against its schema before it goes out. An address needs
  `Elicitation::with_addresses`: Python tells each server with a callback that the program takes both kinds. An address without `https`
  (except this computer) or with a name or a password in it is declined, and nothing opens an address. One connection has 25 questions.
- A server with a protocol before 2026-07-28 asks while its call is open. The time limit of the call stands until the answer is there. In
  Python it runs on. The question has no values of a run then, because that protocol does not say which call it is for.
- The reader of a run hears how far a tool of a server is (`ToolContext::progress`). Python does not ask the server for it. A notice with a
  smaller number than before does not count, and only the newest one is kept. A notice does not give the call more time.
- The result of a tool with an `outputSchema` must match it, as in Python. The error names the place and the rule, and not the value. A
  schema with more than 1,000 references is not checked, because a small schema can take all time or memory.
- A call that the server runs as a task ends after one hour (`TaskOptions::max_time`) with `McpError::TaskTimedOut`, and the server gets a
  cancel. .NET waits as long as the server says "working".
- A result has at most 10,000 contents for the model. When the copies of its `_meta` would need more than 16 MiB, only the first content
  has it.

**Skills of a server**

- `McpSkillsSource` reads the skills index, as Python. `McpSkillCatalog` uses the list of the protocol, as .NET. The program chooses one.
- The cache of a catalog is shared, but each file is read with the sign-in of the run that found the skill.
- An answer that does not say who may see it counts as private when persons sign in. In .NET it is public.
- All pages of `skills/list` together have the limit of one answer. A file keeps at most 64 KiB of `_meta`.
- The cache of a catalog has a limit for all skills and all keys together: 128 MiB and 10,000 entries (`CatalogCache`). What nobody used for
  the longest time goes first. .NET has limits only for each skill and for the number of keys. When a file left the cache and the server
  changed it, a run that has the old list gets an error in place of the old text.
- A ZIP file can use only the methods "stored" and "deflated".
- Numbers in the metadata of a skill have 64 bits. .NET keeps each digit.
- The settings of a server for the skills extension must be a JSON object. .NET also takes other values.
- A connection that the program closes also ends when nobody waits for `close` any more.
- `ChatAgent::open` does not connect a server with credentials. Only a run says who asks, so the first run of each person connects.
  `ChatAgent::tools` does not show the tools of such a server.

**Only in this version**

- `McpToolset` gives an agent the tools of many servers. One that is down, slow or without a sign-in does not stop the others.

## Security labels

The crate `security` is the FIDES feature of Python. .NET does not have it. Labels, hidden contents and entries of the log have the same JSON.

**Stricter than Python**

- A call that no tracker saw is refused. Python lets it pass with a warning.
- Only the tool gets a hidden content. In Python the middleware between the policy and the tool can read it too.
- The text of an error of an untrusted tool, or of a tool with hidden arguments, is replaced before the model can get it. The first error is
  the cause of the new one. The text of a trusted error counts as read, also when a middleware around the tracker tries the call again.
- A conversation that the service keeps goes on only while the session has its label. Python can make a lost label again from a local history.
- Work that the service did with its own tools makes the conversation untrusted and private. The default labels for the tools of the program
  do not change that.
- A label on a message that a chat middleware adds counts. Without a label, such a message changes nothing, as in Python.
- `SecureAgent` on an agent that has no place for its middleware is an error: a workflow, the A2A agent and the Copilot agent. Python runs a
  workflow without the protection.
- The policy decides about a tool that the caller runs before the caller gets the call: it blocks the call or asks a person, as for each other
  tool. Python gives such a call to the caller without a check.
- A summary that `CompactionProvider` writes into the stored history has the label of the messages that it takes the place of. Python knows these
  messages only for a summary of the loaded context, so a stored summary counts as the text of a stranger in the next run. A summary from
  another session still does.
- An answer that a gate gives in the place of a tool gets the label of a result of this tool. Python has no gates.
- A result with two trackers, or a tracker and a policy with two different states, is an error.
- Only the model of the own tracker reads hidden contents. Python has one more for the whole process.

**Other ways to the same end**

- The place of the provider in the list does not matter: it reads the messages when all providers are ready. In Python it must be the last one
  when it has a labeler.
- The session keeps a hash of each content that its label covers, about 80 bytes. Python marks the messages. So a history from another place
  counts as untrusted, and a host that kept it itself calls `SecureAgent::remember`.
- A reference as a whole object in an argument is plain JSON. The text forms count.
- The labels of an MCP server are a setting, `McpLabels::protect`. They hold for tools, prompts and skills, and for calls of the program. Python
  has an own class around the server.
- A server can name persons only on top of the ones of the program, also when a tool of the program asks it. When this tool makes a new content
  from the answer, it must give its own context to the inner call: Rust has no variable of the running task that could find it.
- The descriptions of the skills of a server are in the instructions without a label, as in Python.
- An agent that is a tool and shares the session never gets the labels of the outer agent, and cannot change them. With a `SecureAgent` of its
  own it starts trusted, also in an untrusted conversation. The policy of the outer agent decides if the model may call it there.

## Approvals in the tool loop

- An answer always runs the call that the session recorded, and only after the framework id of the call fits. This check cannot be
  turned off.
- An answer together with a tool result or a text is checked against the record of the session in a strict order. Python looks at the
  messages too, and can take the result of an older call with the same call id.
- An approved call of a tool that no longer exists gets an error result. When this tool is in a batch, all calls of the batch get a
  result.
- When a resumed run stops or its reader goes away, each call still gets a result. Python loses the call of the approval that is used up.
- With a conversation at the service, results beside a new request wait in the session until all calls have a result. Python gives them
  only to the caller, and then the service refuses each later request.
- A text beside an answer to a part of the requests is kept, and goes to the service once, behind the results.
- A message with a result of the caller and a text becomes two messages, so that the result is directly behind its call.
- A result that belongs to no call does not go to the model.
- A call that was hidden from the caller and needs an approval asks again.
- An id that the caller wrote is short and without line ends in the log.
- A call that waits for the caller a second time, because its tool changed, is once in the request. Python sends it two times.
- A call whose arguments the client could not read does not run, and nobody is asked about it: it gets an error result, and the model can
  call again. Python runs the tool with the raw text as an argument.
- A call to one of the `host_tools` meets its gates and its approval also when the request has no tools, as in .NET. Python gives such a call
  back without a question, and with one other tool in the request it asks. Only a call that no list knows goes back as it is.

## Calls, results and the observer

**Two things that look equal**

- A result closes the call that its framework id names. Python looks only at the `call_id`, so with two calls under one `call_id` it can
  run the finished one again. The compaction, the history filter for approvals, the skills, the handoffs and the clients of the
  providers use the framework id too. Without it they follow the `call_id`, and the oldest open call comes first.
- Two open calls with one `call_id` go to a service with two ids, and each result with the id of its own call. Python sends the same id two
  times, and the service cannot tell which result is which. A conversation that the service stored keeps its ids.
- A result that a middleware or a tool gives with the end of the run gets the ids of its own call. Python keeps the ids that it has, so it
  can become the second result of another call.
- Arguments behind complete arguments are a second call, also when the name, the `call_id` and the arguments are equal. Python makes
  one call of both. A finished call that a service says again stays one call: its part has `MergeMode::Replace` or the same framework
  id, or it repeats arguments that came in several parts.
- A result about an unknown tool has the framework id of its call. Python leaves the id out.
- After a failed run, a result or a decision goes away only when the session has the result of the same call. Python also drops the one
  of another call with the same `call_id`.
- Each message that waits beside a partial answer takes the place of one equal message, so two equal ones
  stay two. Python does not keep them.
- A request that only gives results has no result that came from the service itself.
- A call of a history that has no result is in no request, for example a call that waits for an approval when the person asks something
  else. With a save after each model call, Python sends it, and the service refuses the request. The history keeps the call, and the
  model sees it again when it has its result. A result of a history without its call is in no request either. Python sends it, for
  example beside a batch that waits for the program, and a service refuses a result without a call. A result that the caller gives now
  stays, also without a framework id.
- With a save after each model call, each request of a run has the order of the first one: a result stands directly behind its call, also
  when the person approved the call after another question.
- Compaction can hide a call in the history while it waits for a person. When its result comes, the model sees the call again. In Python a
  history with `skip_excluded` then gives the result without its call.
- When the time limit passes while middleware or compaction works, the call that waits becomes the last one: it has no tools and no
  deadline. A transport starts no request after the deadline, so without this rule the run would end without an answer.

**When the observer stops the run**

- The run takes an answer over before the observer hears of its end. So a stop there never sends results a second time.
- The calls of an answer that a service or a history has are in the session before the first tool starts. After a stop, a drop or a
  crash, the next run says that these calls did not run.
- Each start that the observer heard of has an end, also when the observer stops the run at the start.

**Options of a request**

- A change of the options in chat middleware holds for all later requests of the run, as in Python. In Python this is not so when
  middleware sets a new map of options. Here there is no difference between the two. A tool that middleware adds can run, and a tool
  that it removes cannot.

## Late messages and progress

- A late message stays in the session until an answer carries it, a history has it, or the run ends well. After a drop or an error the
  next run sends it. Python loses it. When the service refuses the request as wrong or as not allowed, only the error has the message.

**Only in this version**

- `ToolSpec::forced_arguments` names the arguments that the program sets. An approval request carries the names, and `Content::shown_call`
  gives the call for a screen, with "set by the program" in place of the value of the model. The AG-UI and Responses servers show this one.
  The call in the session and in the request stays the one of the model. The functions of a program that decide about the tools of Claude
  Code and GitHub Copilot get an `ApprovalQuestion` with this call and the names. `PermissionQuestion` has the names too, with
  `shown_input` and `shown_request`. The question of the workflow action `InvokeMcpTool` gets the names from
  `McpToolHandler::forced_arguments`. Without an answer, its `note` says that the program can change the arguments.
- `ToolContext::progress` shows the reader how far a tool is. The model and the session never get it.
- A `ToolGate` looks at each new call before a person is asked, before the caller gets it and before it runs. It can refuse or answer the
  call. It cannot approve one. `SkillsProvider::require_skill` uses it.

## Approvals of the harness

- The first answer to a request counts. "Always" makes a rule only together with this answer.
- An answer for a request that still waits in the queue, and that the caller did not see, has no effect. Python uses it, and also makes the
  rule of an "always".
- The scope "always" of an approval comes only from the caller. When the service of the model writes it into its request, it is removed.
  In Python a plain yes copies it, and then it is a yes for all later calls.
- A call that runs at the provider never matches a rule for a tool of the program, also when the provider does not name its server.
- Two requests with one id are an error before the caller sees one of them.
- A request goes out of the queue only when the caller gets it. When a run stops before it used the answers, they stay in the session.
- What a person writes beside an answer, or in the place of one, waits in the session while another request is open: text, files and whole
  messages. The model gets it one time, behind the results and in the written order. Python loses it.
- When the input has the calls too, because the program sends the whole conversation each time, the answers stand directly behind the
  calls. Python puts them before the conversation, and a service refuses a result before its call.
- A second run of a session that has an active run is an error. It cannot take the answers of the first one.
- The tokens of the answer are the ones of all automatic runs, also when the run is not streamed. Python gives only the last ones.
- The history has each approval request that the model caused, also one that a rule approved or that waits in the queue. Python leaves
  these out of the history when the run is not streamed.

## Loop of the harness

- The conditions that are ready give the next input themselves: the judge what is missing, the marker its word, the todo list its open items. In Python the program must give a second function with the same settings, and without it the model hears only "continue".
- A loop can have several conditions. They are asked in order, and the first one that wants a round wins (.NET).
- The loop also ends when the answer waits for a call of the host or for a consent. Python looks only for approvals and would run the agent again with an open call.
- The caller sees only what the loop wrote. Python also shows the first input again in each round of a fresh context, and an input that is used again.
- In a stream, a message of the loop comes with the first part of its round and has a message id and the response id of this round (.NET).
- A round without a note does not send the last note again. Python does, and the model reads an old note as a new one.
- A fresh context takes the session back directly before the next round. When the time is over in between, the session keeps the round that ended. Late messages of a person
  stay, and so do approvals: Python gives a standing approval back that the person took away during the loop.
- A fresh context waits for no other run: when another run works with the session, the loop fails and changes nothing.
- A verdict in JSON counts also when the client of the judge ignores the asked form. Python reads only the words `VERDICT: DONE` then.
- The time limit has no effect inside of a round that is not streamed, as in Python. A reader that comes back too late gets the error of the time limit.
- A condition cannot change the answer. It gives properties for it with `Decision::with_property`.
- The turn of a loop inside of a loop ends one time, at the end of the outer one.
- `count_all_rounds` gives the tokens of all rounds also when the answer has only the last one (.NET). Without it, the count is the one of Python.
- A budget with a negative number, two kinds of prices or a price without a default cannot be written. The types refuse it.
- The condition for background agents looks if a task really runs, as in .NET. Python believes the entry in the session, and after a
  restart it would go on without end. With a fresh context the running tasks stay in the session.

## Background agents

- A task that asks for an approval or another answer of a person has failed, and the error says which tool. Python gives the text of such an
  answer, which is mostly empty, so nobody knows why.
- A release writes into the session how each task ended (.NET). In Python the tasks are "lost" after it, also the ones with an answer.
- A second release waits for the first one (.NET). When the caller of a release goes away, the release comes to its end.
- A task that does not stop in time is aborted. In Python and .NET it works on without an owner.
- The tasks also stop when nobody has the provider any more. A program that builds its agents for each request keeps the tasks in a
  `BackgroundTasks` of its own.
- When another agent with the same session, but without the task, wrote "lost" into the session, the agent with the task corrects it.
- A panic of an agent is a failed task.
- The program can limit how many tasks run at the same time, give each task limits of its own, and give the values of the run to the tasks.
  Without that, a task gets only its text, as in Python.
- The span of a task has a link to the call that started it. In Python it is a child of it, also when the call ended long before.

## Agent of the harness

- **One provider for skills.** Python makes one provider for `skills_provider` and a second one for `skills_paths`. Both have the same
  tools, so the model sees each name two times, and services refuse that. Rust joins the skills in one provider. Of two skills with the same
  name, the first one stays.
- **Settings of the agent come through the usual builder.** Python repeats the options of the agent in `create_harness_agent`. In Rust
  `HarnessBuilder::agent` gives the `ChatAgentBuilder`, so each option of an agent works there. Its tools, providers and middleware stand
  behind the ones of the harness.
- **The shell is a tool and a provider.** Python takes an executor and makes both from it. `HarnessBuilder::shell` takes the finished tool,
  with its approval rule, and the provider that tells the model about the system.
- **No warnings about parts that can change.** Python warns at the first use of some parts. Rust has no such stage.
- **The mark for the telemetry comes at the run.** Python sets it when the program makes the agent. In Rust, as in .NET, an agent that never
  runs marks nothing.
- **Skills only from places that the program names.** .NET also looks into the working directory. Python and Rust do not, because a file
  that somebody puts there could give orders to the model.
- **The search on the web is on when the service has one.** This is as in Python. The model can then send words of the conversation to the
  search service. `without_web_search` switches it off.

## Vector stores in SQL databases

**All stores**

- A number of a filter is compared exactly. A column of whole numbers can be asked for `> 2.5`, and a float for a big integer. Python
  rounds the number or gives an error.
- When a call has a record two times, the last one is written, and the key comes back two times. Python writes both.
- The records of a call are written in the order of their keys. So two calls with the same records do not wait for each other forever.
- Records with the same distance or the same place in an order come in the order of their keys.
- An error has the number of the server, and its text only when it cannot quote a record.
- A caller that stops closes its connection, and the server takes the open changes back. A delete has a transaction for this, too.

**PostgreSQL**

- `sslmode=require` checks the certificate of the server.
- NUL in a text, and a number that is too big for a `halfvec`, are errors before the statement is sent.
- A filter for the items of a list works for texts, numbers, flags and JSON. For dates, times, UUIDs and decimals it is an error, because
  JSON does not know when two of them are equal.
- Two callers can create the same table at the same time.

**SQL Server**

- The driver is pure Rust and needs no ODBC. It signs in with a name and a password, or with a token of Microsoft Entra that the program
  gives. `Authentication=...` in the address is an error.
- One statement changes a record or inserts it. Python asks first and then writes.
- A statement ends after 30 seconds without a sign of the server, if the program chooses no other limit.
- A program can use the store with its own database connection.

**DuckDB**

- The library of DuckDB is a feature that is off. The program chooses if it compiles the library or links one that is there. It can also
  give its own driver.
- When a caller stops in the middle of a write or a delete, nothing of it stays. Python finishes it. A `COMMIT` that is on its way comes to
  its end.
- When a rollback fails, the connection closes, and the next call opens a new one. A database in memory is gone then, and each call says so.
- A vector has numbers of 32 bits without another choice. Python takes 64 bits.
- The database that a program gives has its own transactions. Python writes into an open transaction of the program.

**Oracle**

- The driver is the one of Oracle for Rust. It has only beta versions until now. It needs no client library, so the store has no feature.
- The builder has a method for each option that the store uses. A program that needs another option of the driver opens the connections
  itself.
- Connections open when an operation needs them, so `ORACLE_MIN` and the other settings for a pool of the driver mean nothing.
  `ORACLE_MAX` is the limit.
- `ORACLE_ACCESS_TOKEN` does not count when the program gives a password. In Python the driver gets both.
- When two callers make the same new record at the same time, the second write starts again and replaces the record. In Python it is an
  error.
- Texts are compared byte by byte, also when the database has another setting. So a write to the key `a` never changes the record `A`.
- A text that is no UUID in a filter on a field of UUIDs is an error. In Python no record is equal to it.
- A filter like `> 2.5` on a column of whole numbers is an error, as in Python. The other stores here can answer it.
- The error of the server has its number. Its text is there only for kinds that cannot have a value of a record in it.

## Anthropic client

**Contents and answers**

- A block of an unknown type stays in its place as an unknown content, and the next request sends it back. Python leaves it out.
- A tool of the program can have `code_execution` in its name, for example `audit_code_execution`. Python takes its call for code of the
  sandbox, and nobody runs the tool. A `tool_use` with the name `code_execution_tool` still means the sandbox, as a test of Python asks,
  but only when the program has no tool with this name.
- The code that the sandbox of the service runs is also in a streamed answer. It comes when its block ends, and it is JSON. Python
  drops it from a stream, and writes it in the form of a Python dictionary in a whole answer.
- The arguments of a tool of an MCP server are in the final answer of a stream. Python drops them.
- When the service pauses an answer that has a part of an unknown type, the caller gets the paused answer. The client cannot send back
  all that the service wrote.
- An error of the editor in the sandbox shows its text, or its code when there is no text.
- A message without any content that the service can read is left out. Python sends an empty message, and the service refuses it.
- A stream that is cut is an error, also when it has only text. Python gives the part that came as a complete answer. A stream without its
  last event is complete when the service said why the answer ended.
- An error inside of a stream has the kind that its type names, for example for a wrong key.

**Requests**

- One client serves the Claude API, Microsoft Foundry, Amazon Bedrock and Google Vertex AI. Python has a class for each.
- At Bedrock and Vertex AI, the beta feature of the MCP connector is only in a request with an MCP server. These platforms refuse beta
  features that they do not know.
- All nested objects of the schema of an answer are closed. Python closes only the outer one, and the service refuses the request. An
  inner object that is open on purpose is an error that names the place.
- A schema of an answer that has only a reference at its root gets the fields of this definition there. Python writes the rule for other
  fields next to the reference, and then no answer fits. A reference at the root that is not in the schema is an error.
- When there are more than four marks for the prompt cache, the last cache points of the messages count.
- When a tool is hidden until the model searches for it, the client adds the search of the service.
- When a program allows only some tools, the service gets only these. When it allows none, all tools go out with the choice `none`, because
  the service refuses calls in the history of a request without tools.
- An empty list of allowed tools for an MCP server means no tool, and the service gets it. Python leaves the list out, and then the model
  can use all tools of the server.
- Options that the service does not have give a warning.
- Without credentials for Amazon or Google, the first request fails. The client does not start the login of another program.
- At Bedrock, the signature, the files of a profile and the correction of a wrong clock are the ones of the Bedrock client.
- An empty token of a credential is an error before the request. The clients of OpenAI and Azure do the same.

## Gemini client

- An option that Gemini does not have is an error of the client with the name of the option, for example `user` or `logit_bias`. In Python
  the error comes from the library of Google.
- When a program allows none of the functions, the mode is `NONE`. Python sends an empty list, and for Google an empty list is no limit. A
  tool that Google runs goes out only when the list has it, because the list of Google is only for functions.
- An answer that Google cuts and that the client continues is joined without a space. Python can put a space into a word.
- Images and files in an answer become contents of the framework. Python drops them.
- The result of a tool that a program sends again goes as an object, as Google asks for it. Python sends a JSON text.
- Calls and results without a name or an id belong together in their order.
- Calls in several messages of the model in a row go out as one turn, because Gemini wants the results of a turn directly behind it. Python
  sends the messages as they are.
- A schema in `response_schema` that repeats itself without end, that has more than 10,000 parts, or that names a place outside of it, is an
  error.
- Counts that come after the reason for the end are shown one time, in a last update.
- A region of Vertex AI has only letters, digits and `-`. It is a part of the address, so another sign could send the token to another
  server.
- The sign-in at Google Cloud is a part of the crate. It knows a service account, the login of a person and the metadata server. For
  each other kind it says so, and a program gives its own `BearerToken`.
- `{"type": "text"}` as a response format asks for a text. Python asks for JSON.
- `AGENT_FRAMEWORK_USER_AGENT_DISABLED` turns off the name of the product here too. Python reads it for other clients, but not for this one.
- A continuation token that comes again in the same answer is an error, also when other tokens were between, because the client would ask
  without end. An answer with more than 1,000 further pieces is an error too. After a broken connection the client still asks for the same
  piece again, at most three times.
- A stream without an event is an error: it is the page of a gateway and no answer.

## Ollama client

- An option that Ollama does not have is an error of the client with the name of the option. An option of the model that the client does not
  know goes into the map `options`.
- A server that is silent for ten minutes ends the request. Python waits without an end. `timeout` changes it.
- An address with a name and a password is an error. A program gives them as a header, so they are in no log.
- A developer message goes as a system message. Python refuses it.
- The log says which content of a user message Ollama does not get, for example the address of an image.
- An embedding answer with another number of vectors than inputs is an error, because nobody knows which vector belongs to which text.

## Mistral client

- An option that Mistral does not have is an error with the name of the option.
- Mistral cannot choose between some of the tools. When a program allows only some, the service gets only these. Python writes a line into the
  log, and the model can call all tools.
- With the option `n`, only the first answer is read, also when each event of the stream has another answer. Python mixes them.
- Calls in several messages of the model in a row go out as one message, with the texts between them. Mistral refuses a call whose result does
  not follow directly, and Python sends the messages as they are.
- A call without an id gets one. In Python two such calls have the same empty id, and also the same result.
- An answer of the model with only a thought does not go back, because Mistral refuses a message without a text and without a call.
- An error for a wrong field names the field, and not the value, because it can be a word of a person.
- An error inside of a stream ends the call with this error. Python says that the answer has a wrong form.
- `{"type": "text"}` as a response format asks for a text. Python sends it as a schema.
- `AGENT_FRAMEWORK_USER_AGENT_DISABLED` turns off the name of the product here too. Python reads it for other clients, but not for this one.
- A gateway can answer a streamed request with one JSON body. The client reads it. A stream without an event is an error, not an empty answer.

## Layers around a model client

These layers come from Microsoft.Extensions.AI for .NET. Python does not have them.

**Cache of answers**

- The program must say who shares an answer (`CacheScope`). .NET keeps answers for all callers, and a program must write its own key to
  separate them. A request for which the scope has no value does not use the cache.
- An answer that was cut at the limit of tokens, that the model or a filter refused, or that asks a person for something is not kept. .NET
  keeps an answer with the end `length`.
- A request of a conversation that the service keeps never uses the cache, and the rule of the program is not asked for it.
- When the store fails, the model answers. In .NET the request fails.

**Several clients**

- A request that the caller stopped does not start at the next client.
- A request with a tool that the service runs, for example a search, goes to the next client only when the error says that the service did
  not work on it. Else the tool could run two times. `FailoverClient::repeat_service_tools` allows it. .NET always asks the next client.
- Each client that is asked gets the values of the run too, also extra headers, as in .NET.
- A choice by meaning looks only at the last message of the person, as in .NET. So does the choice of tools: .NET embeds the whole
  conversation again for each request.
- The tools that the program names, and the ones that run at the service, stay in the request.

**Images as a tool of every model**

- The client runs the image functions itself and asks the model again. .NET needs a second client inside of it that runs functions.
- The model sees the images of the person, and reads the name of each image. .NET hides all images by default, so a question about a photo
  gets no answer. The program can choose.
- The name of an image comes from its bytes, so it stays the same in each request. .NET makes a new name for each request.
- One request makes at most ten image calls. The program can change this.
- When the service keeps the conversation and the run has other tools, the model makes one call at a time. The service wants the results of
  all calls of an answer at once, but the image functions run here and the other tools run in the run.
- A list of allowed tools can have `image_generation`. It then allows the image functions. The list stays after the first and after the last
  image.
- When an image fails, the model reads that it failed, and the log has only the kind of the error.
- The values of the run, for example headers, do not go to the image service.

## Decisions

Decisions are closed questions with probabilities as answers. They come from Microsoft.Extensions.AI for .NET 11.1. Python does not have
them.

**Questions and answers**

- A question that makes no sense is an error when the program makes the request. .NET checks a question when it is made.
- An answer has no raw value of the service. An embedding has none either.

**A value of a Rust type**

- `DecisionDefinition` names each field by its name in JSON, and the questions come from the JSON schema of the type. .NET takes a function
  that points to a property.
- A field for a probability or for a place on a scale must be a number with a fraction.
- An answer that nobody gave is an error with the ids of the questions and the whole answer as details.
- The tool of a definition gives only the value. A program that also wants the whole answer writes a tool of its own.

**OpenAI**

- An answer without its probability, or a scale without a score, is an error. .NET takes 0, and a program would act on it.
- An answer without a `confidence` has none. .NET gives 0.
- Only options that the service has go into the request (`prompt_cache_key`, `prompt_cache_options`, `safety_identifier`). A
  `DecisionDialect` adds others.
- A refusal of the service has a kind for clients without a chat, for example `IntegrationInvalidAuth`.

## Images, speech, files and vector stores

These clients come from Microsoft.Extensions.AI for .NET. Python has only the image generation as a hosted tool of the service.

**All clients**

- The options of one service are open JSON (`extra`), and they win over the other options. .NET takes an options object of the service's
  own library.
- A file has a name and a media type. When the program gives no media type, the first bytes say it.
- `logged()` writes private data only with the level `trace` and the switch for private data of the telemetry. In .NET the level is enough.

**Speech**

- The parts of a text or a sound have the kind `updating`, and only a whole one has the kind `updated`. .NET also calls the parts of a text
  `TextUpdated`.
- A stream that the service cut is an error, as for a chat model.
- When the last event of a text has more than its parts, the reader gets the rest, or the whole text with `MergeMode::Replace`. .NET drops it.
- The models `tts-1` and `tts-1-hd` give only a whole sound. A reader of a stream gets it as one update, as in .NET.

**Files**

- One client works with the Files API and with the containers of the code interpreter. .NET has one client for each and one for both.
- The purpose of a file has the name of the service, for example `user_data`. .NET shows the name of a C# constant.
- An answer that says that a file was not deleted gives `false`.
- The name of a downloaded file comes from the service, so only its last part counts, and a download never replaces a file.
- A download into memory has a limit that the program names.
- A list whose service names a page again ends with an error.

**Files of this computer**

- `FileData::read` and `FileData::save` load and save a file, as `DataContent` does in .NET. A name from somebody else never leads out of
  the folder, and a save that is stopped leaves no file behind.

## Live sessions

Python has no live sessions. The contract follows .NET; these parts are different:

- A session is connected when the program gets it. .NET can hand out a session that is not connected yet.
- The options of a session change when the program sends new ones and when the service confirms them. .NET waits for the
  confirmation, so a tool that the program just sent is unknown for a moment.
- When a program allows only some tools, the session gets only these. The choice must come together with the tools, because the client
  cannot take away what the session already has. .NET has no such list.
- One reader at a time. A second one gets an error, and a later one goes on where the first one stopped. In .NET two readers take
  messages from each other.
- The end of the connection in order ends the stream. A broken connection is an error, so the program knows that the answer is cut.
- The web socket belongs to the transport of the program. So the proxy, the certificates, the sign-in and the headers of a run are
  the same as for each other request, and a test needs no network. A transport without web sockets says so.
- The text of an event that is no JSON is in no error, because it can be private.
- The older names of the events are read too, because other services with the same API still send them.

**Traces of images, speech, files and live sessions** (`ObservedMedia`)

- The names are the ones of .NET. The kind of a span is `internal`, as in Python; only a request about files has `client`.
- The open options of a request are one attribute with JSON, only with private data, and without headers and query. .NET makes an
  attribute of each one.
- In a live session the span of an answer starts when the answer starts. In .NET each span has no length, and its times count from the
  start of the reader.
- Each answer has only its own words, one time each. .NET repeats all messages since the start of the reader in each span, and the parts
  of a text and then the whole text. In a long talk this grows with the square of the messages.
- The sound of the model is only named. One answer has several MB.
- A session that does not open has a span with the error. .NET tells nothing.
- The tokens of sound and of text are only on the span. In .NET they are also in the measurement of the tokens, so a sum over it counts
  them two times.

**Tools in live sessions** (`RealtimeToolClient`)

- The reader gets the next messages while a tool works, so the sound does not stop. .NET reads nothing until the tool ends.
- The model gets one request for its answer, when all tools are done and its running answer is over. .NET sends one after each item, and
  the service refuses a request while the model still speaks.
- At a limit of calls or of failures the model gets one answer without tools, as in a run of an agent. .NET leaves the calls without a
  result at the first limit, and ends the reader with the error at the second one.
- The limits begin again when the person says something, and not with a new reader. In .NET they count for the whole reader.
- A tool that needs an approval never runs here: the reader ends, and the program decides. The .NET layer runs it.
- A tool that asks for a person shows its question in a message of its own.

## TypeSafe client

- The client talks to the service itself, so no library of TypeSafe is needed. A request that failed is not sent again: this is the work of
  the transport, as for all clients here. The library for Python tries two more times.
- A run that asks for a stream ends with the error before a tool that a person approved runs. Python has the same rule, but only in the class
  of this client. Here a client says it with `ClientInfo::has_no_streams`.
- The client gives one call of a tool for each turn when the model may choose. `tool_calls` changes the number. Python changes the settings
  of the loop for it, and here a client does not know the loop.
- `{"$ref": …}` that points to itself is a schema that does not fit. Python follows it until its stack ends.
- The word for no tool is an answer only when the model may choose. Python also takes it when a tool must run.
- A constant that does not have the type beside it is a schema that does not fit.
- A list of constants in `oneOf` counts as an enum, and `"type": ["string", "null"]` as a type that can be empty. Schemas of Rust types have
  these forms.
- An error names the wrong field and not its value.
- An address with a name and a password, or with a query, is an error when the client is made.

## Foundry Local client

- `build` finds the service and the model and is async. In Python the constructor blocks its thread for the time of a download.
- The client talks to a `LocalService`. The feature `sdk` brings the one that uses the SDK of Microsoft for Rust. It is off by default,
  because the SDK needs a native library at run time. Without it and without a service of the program, the client is not made.
- The settings of the manager belong to the program: `open_service` makes the manager. The parameters of Python for it do not exist here.
- Only one client of a process prepares a model at a time. Dropping the future does not stop native work: it comes to its end, and only
  then the next client starts.
- When a client cannot be made, a web service that it started stops again, also after an error at the last step.
- `do_sample` and `early_stopping` are errors before something is sent. The service ignores them, and Python sends them.
- `max_completion_tokens` in `extra_body` becomes `max_tokens`, which is the name that this service knows.
- The connection closes when the last clone of the client goes away. There is no `close`.

## Code in Monty

- The interpreter is behind the trait `MontyRuntime`, and the program gives it. Python always starts its own library. Without an interpreter
  the answer is an error, and the code does not run.
- The feature `pool` brings the interpreter in processes of the program `monty` 1.7. It is off by default, because the program must be
  installed. The path is given, and nothing is searched for. Each run has a new process. A module that Monty does not have cannot be
  imported there.
- The usual limits also have 256 MiB of memory, 30 seconds of sleep, 1000 calls of tools and 65536 letters of the last value. Python limits
  only the time and the number of questions. The state of a run shows the limits that really hold.
- When the interpreter does not keep its time, the run ends from this side 10 seconds later.
- The model sees some reasons also without `detailed_errors`: a wrong type, the end of the time, a missing interpreter and an unknown name.
  These texts have only the code and the limits. A text that can hold data of the program stays hidden, as in Python.
- The declarations for the check of the types come from the schema of a tool, so each tool gives back `Any`. A name that is not a plain ASCII
  name in Python is left out, and the code uses `call_tool` or `**kwargs` for it. A type that refers to itself ends as `Any`.
- `remove_tool` and `remove_file_mount` say whether something was there. Python raises an error.
- A mount is a `FileMount`. The short forms of Python with a text or a tuple do not exist.
- A written file is opened folder by folder without links, so nobody can put a link in its place. Python opens the path and looks again.
- A mount with more than 200 000 entries or 64 levels is read up to there, and the result says that files are missing.
- Two parts of a program that use the same folder do not wait for each other. All runs of one provider do.
- The old name for the limit of time does not exist.

## Code in Hyperlight

- The feature `wasm` brings `WasmRuntime`, which starts real virtual machines. It is off by default: [hyperlight.md](hyperlight.md) says what
  the build needs. The program gives the path of the guest, and Python finds it in an installed package. JavaScript in the sandbox does not
  exist here.
- A sandbox that does not stop, or does not get ready, keeps nobody: 2 seconds after the end of the time the caller gets its answer, and
  the runs in the queue go to a new sandbox. Python waits until the sandbox ends.
- A sandbox that cannot go back to its saved state is replaced, and the run does not fail. Python gives an error for that run.
- The virtual machine is behind the trait `SandboxRuntime`, and the program gives it. Python loads its own library. Without a runtime there is
  no provider, and when the machine does not start, the answer is an error. The code never runs in another way.
- The sandboxes are in the group `Sandboxes`, which the program can share, limit and close. Python keeps one sandbox for each different
  setting for ever. Here 4 stay, and the one that nobody used for the longest time ends.
- A sandbox knows only the names of the tools. The tools run in the task that called `execute_code`. So a replaced tool, or another rule for the
  texts of errors, needs no new sandbox, and each run calls its own tools. Python starts a new sandbox for these.
- When the caller goes away or the time is over, a tool that still runs is dropped at once. In Python a tool runs in the thread of the
  sandbox, and the caller waits until the tool ends.
- A run whose sandbox ended before it began moves to a new sandbox. Python gives it an error.
- A failure is a result with the content `error`. Python raises an exception for a sandbox that does not start or breaks, and the loop makes a
  text from it. The model sees that the time is over, that Hyperlight is not available and that the sandboxes are closed also without
  `detailed_errors`. Other reasons can hold data of the program, so they stay hidden, as in Python.
- When the files of a run cannot be removed, the model reads nothing about it, because its result is complete. The next run gets a new sandbox.
  Python adds an error to the result.
- There are more limits: 1000 calls of tools, 65536 printed letters for each output, and 256 MiB, 200 000 entries and 64 levels for the files
  that the code can read. The program can also set the memory for the data and for the calls inside of each other, as in .NET. The state of a
  run shows the limits.
- A run waits for files that appear late only when the runtime asks for it. Python always waits up to a second when there is no file.
- A path of a file that is too long for the system does not stop the clearing of the output: each folder first moves to the top. Python
  has a limit for the depth and then needs a new sandbox.
- A mount and a rule for the network are the types `FileMount` and `AllowedDomain`. The short forms of Python with a text or a tuple do not
  exist. A rule with a password in the address, a host with strange letters and a method with other signs than letters are errors, because
  the model reads these names. The error does not repeat the text.
- When a file is mounted into a mounted folder, the file wins in any order of the options. In Python the last one wins.
- `remove_tool`, `remove_file_mount` and `remove_allowed_domain` say whether something was there. Python raises an error.

## Copilot Studio agent

- The token comes from the program: a text, a function that gives it for each request, or a `SignIn` of the program. Python signs the
  person in with the library MSAL one time, and an agent that lives longer than the token stops working. There is no such library of
  Microsoft for Rust. The order is the same: first a saved sign-in, then the person.
- A saved sign-in counts only when there is no doubt: it is the only one, or the only one with the name of `username`. Else the person must
  sign in. Python takes the first one, also when it is another person.
- One answer can have 32 MiB and 50,000 activities. `StreamLimits` changes both. Python reads without an end.
- The right that a sign-in asks for belongs to the chosen cloud. Python asks for the public cloud also when the agent is in another
  one.
- A line of an answer can have 2 MiB. Python gives the number 1 MiB to its HTTP library, and this library stops at two times the number.
- The token goes only to an address with `https`, and each id is one part of the path. Python writes ids from a saved session into the
  address as they are.
- The client sends each request to the address of the settings. The newest client for Python first asks the service for the address.
- An answer has the id of the agent, its time and the finish reason `stop`, as in .NET. In a stream the last part of the text has the
  finish reason, so each part waits for the next one.
- A part of the text that has only spaces stays when a word came before it. .NET drops it, and then two words are one. Spaces before the
  first word are left out, as in .NET.
- A second run of a session that is still busy is an error. In Python two first runs start two conversations.
- The agent takes no context providers. Python takes them and never calls them. Middleware of a run works; Python does not call it.

## Claude agent

- There is no official library for Rust, so the crate has a small client for the messages between the library for Python and the Claude
  Code program. It has no saved sessions of its own, no rewind of files and no own Claude Code program.
- A call that a person must allow ends the run with an approval request when the caller has a session. The answer goes into the next
  run, and only the call that waited runs, one time. Python can only decide at once with a function, and it refuses the call without
  one. A question of Claude Code itself becomes an approval request in the same way. For it, Claude makes the call a second time.
- An approval request has an id of its own, because Claude Code can use the id of a call again. An answer is for this one call: the same
  conversation, the same id, the same tool and the same arguments. Two answers that contradict each other are an error.
- A program that ends without a result is an error, also when it ends well. Python takes the part of the answer that came as the whole.
- When the caller sends a new message and no answer, the call that waited is over. Claude Code cannot go on before it.
- Claude Code gets the usual variables, the ones for a proxy, and the ones that start with `ANTHROPIC_` or `CLAUDE_`. Python gives it
  all variables, also the secrets of the program. `inherit_environment` does the same.
- Without `setting_sources`, Claude Code reads only the settings of the user. The ones of the folder can start programs, and a folder can
  come from another party. Python leaves the choice to its library. With `skills`, the folder counts too.
- A stop, a dropped stream and an error end the program and the commands in its group. In Python the program can live on for a time.
- After a run that stopped in the middle, a program of the caller starts again with the same conversation. In Python the next run reads
  the rest of the old answer.
- With a program of the caller, the model and the permission mode of a run end with this run. The next one has the ones of the settings
  again, and without a mode in the settings it has `default`. In Python the next run keeps them, also when it is for another person.
- The tools of a run count, and Python ignores them. A tool with a name that has other signs than letters, numbers, `_` and `-` is an
  error, because the name stands in a list of rules.
- `session_id` and `continue_conversation` are not there: the session of the framework says which conversation goes on.
- A sandbox does not go together with a file of settings. Python reads the file and changes the paths in it.
- The value for the schema of an answer is in the additional properties. `structured_output` reads it.
- A run of a session that is still busy is an error. The agent has no `start` and `stop`: each run has its own program.
- An error without a text shows the list of errors of Claude Code. Python says "Unknown error".

## GitHub Copilot agent

- The crate uses version 2 of the official library, as .NET does. It works with the Copilot program from 1.0.113 on. The library that
  Python uses is older and takes 1.0.85. A session approval for `extension-permission-access` does not exist any more. The kinds
  `extension-launch` and `extension-env-access` took its place.
- A question of Copilot ends the run with an approval request when the caller has a session and no function answers it. The answer goes
  into the next run, and Copilot goes on with the same call. Python can only decide at once with a function, and it refuses without
  one.
- Without a function for permissions, a tool with `needs_approval` runs only after a yes for this call, also when Copilot does not ask,
  and a tool without it runs at once. Python refuses both. With such a function, Copilot asks it, as in Python.
  A yes is for one call: when Copilot calls the tool without a question or with other arguments, the tool asks the function again, also after
  an answer "for the session". In Python the tool runs then.
- When the caller sends a new message and no answer, Copilot gets a no for the calls that waited.
- An approval request has an id of its own, because Copilot can use its ids again. An answer is for this one question. For a tool of the
  framework it allows one call with the same id, the same tool and the same arguments. When Copilot does not tell the id of the call, the
  tool and the arguments decide. Two answers that contradict each other are an error.
- A function for permissions that fails, or that panics, means no for this one question.
- An answer "for the session" gets a scope only when Copilot named it completely. With a command or a tool that has no name, it is an
  answer for one time.
- The Copilot program gets the usual variables and the ones that start with `COPILOT_`, `GH_` or `GITHUB_`. Python gives it all
  variables, also the secrets of the program. `inherit_environment` does the same.
- A message of the program can have 64 MiB. A longer one ends the program. Python has no limit.
- A stop, a dropped stream and an error stop the work of Copilot in this conversation, and then the conversation closes. The next run of
  the session waits for that. In Python Copilot can work on. The program itself goes on for the other runs, and it ends with the last
  copy of the agent.
- After a crash the next run starts a new program and goes on with the conversation. In Python the agent keeps the client of the
  program that ended.
- All runs of one session go one after the other, also the ones of two agents, and also the first one. A run inside of a tool of the
  same conversation is an error. In Python it waits until the time of the outer run is over, and a stream waits
  for ever.
- `CopilotOptions` is a value of the run. An unknown name in `options.extra` is an error. Python gives it to the library.
- The end of the time for an answer is an error of the kind `TimedOut`, with the number of seconds.
- `provider` also switches the models of GitHub off, because version 2 can have both.
- A message that Copilot sends without its parts is also in the stream, and so is the rest of a message that came only in part. Python
  leaves it out. When the parts say something else, the message takes their place (`MergeMode::Replace`).
- An update has its time. The token counts also have `cost` and `duration`. A tool that failed without a text says "Tool execution
  failed". Arguments that are no object stand below the name `value`. All of this is as in .NET.
- A tool of the service, for example the search of a chat service, is left out with a warning.
- An error of a context provider after the answer ends a stream with this error. Python writes it into the log.
- The span of a run has the instructions of the system message when sensitive data is on.

## Agent hooks

The crate `agent-hooks` uses the library of the contract, version `0.1.0-beta.3`, and gives a program exactly this version. The contract
is not finished, and a new version can change it.

- The hooks must be the first middleware of an agent, and an agent has one set of them. A middleware before them can change what they
  allowed. Python keeps the last word for the hooks in some of these cases.
- A stop of the run does not wait for the hook that thinks at this moment. `agent_shutdown` says `cancelled`, and only the hooks of
  this last event still have their time. A run that its caller drops
  says it too, from a task of its own.
- The time limit counts for the resolver of an approval too. When a person does not answer in time, it is a no,
  and the run ends.
- A change can add at most 1 MiB to a value, and a reason or a message of a hook goes to the model and into an error with at most 1024
  bytes. Python has no limit. A larger change ends the run.
- The error of a run that the hooks stopped has the token counts and nothing of the answer. Python gives the exception of the contract
  itself. Here `blocked` finds it in the error of the run.
- A tool that failed gives its hooks the name of the error, for example `ToolExecution`, `InvalidArguments` or `Panic`. Python gives the
  name of the class.
- The result of a tool is what the model reads: a text, or the parts of the result. Python shows the object of the program.
- A tool that waits for a person has no events until the answer is there. Then the hooks see the call, also after a restart, and they
  can still say no.
- When the model uses the id of a call two times in one answer and a hook changes the calls, only one of them stays.
- A document can name only what the program registered. As in Python, it never loads code.
- When a hook changes the answer of a loop with several rounds, and the history is saved at the end of a run, the last round saves all
  allowed messages, and the rounds before it save only their questions. So the history has no text that the hook took away.
- With a history that is saved after each model call, the last text of a run is saved only after `output` allowed it, and in the changed
  form. Python saves it after `post_model_call`. An answer with calls for tools does not wait, because the tools start after its save.
  A text after which the run goes on does not wait either, because the next model call needs it: before a message that arrives late,
  and between the rounds of a loop. `post_model_call` is the hook for these.
- With a history that is saved at the end of a run, the rounds of a loop wait for `output`, and the next round still reads them: a run
  behind the same check gets the stored history and then the rounds that wait. A run outside of the check does not see them. After a no
  nobody finds their texts, also not in the notes that a loop wrote about them; only what the tools did stays for the next try. In
  Python the rounds wait too, but the next round does not read them.
- An agent whose work happens in another program or on another machine has only the events of the run, as in Python. Here its run writes
  a warning, because the hooks for models and tools never see its calls.
- What the hooks refused is in no history and in no context provider of the framework, also for these agents. A conversation that a
  service or another program keeps can still have it.

## Agent, session and stream

`versus` compares each of these points with Python. `versus/rust/rules.toml` names the scenarios.

**Programs that a tool starts**

- On Windows, a path that ends with a dot names no program, as in .NET. Windows drops the dot, and then another file can start. Python
  accepts the path.
- On Windows, the programs of Claude Code and GitHub Copilot are found only as an `.exe`. Python also finds the script `.cmd` that npm
  makes. Windows runs such a script with `cmd`, which reads some letters of an argument as a command. The path of the program can be given.
- On Windows, a stop ends such a program and all that it started at once, because there is no signal that asks it to end. They are in
  one job, so nothing stays when the first program has ended already.

**Answers and updates**

- An answer and its updates always name their agent, as in .NET. Python names it only in a few cases.
- A run always has an answer. When middleware ends the run without one, the answer is empty. Python gives `None`.
- An A2A, Claude, Copilot or Copilot Studio agent leaves the chat middleware, the tool middleware and the gates of a run out, as in Python,
  because its model and its tools run in another place. Here each such run writes one warning with the agent and the kinds of middleware.
- Each update says which part of the answer it belongs to, and names the model that wrote it. A token to continue a stream also has the
  number of the last event, so a reader can go on after a broken connection.
- The last update with the record of the tools has the schema that the program wrote. In Python the client changes that schema.
- When the loop writes the text at its limit, the finish reason is `tool_calls` in both modes. In Python a stream says `stop`.
- An update without properties, an answer without token counts and a session entry without data write no empty object.
- The list of the tools of a remote server stays in the answer, in the history and in the next request. Python leaves it out.

**Context providers**

- `FilteredProvider` gives one provider another list of messages, as the filters of .NET do. In .NET a filter gets all messages in one list.
  Here it gets the turn, which keeps the history, the messages of other providers and the input apart.
- `ProvidedAgent` puts providers around any agent, also around a workflow, as in .NET. The messages of the providers go before the ones of the
  caller, as for every agent here. .NET puts them behind.
- `ProvidedAgent` refuses a history, and it leaves calls and results of tools and decisions about approvals out of the messages of a
  provider. The agent inside cannot see that they do not come from the caller, so an old decision would count again.
- A provider also hears of a run that failed or that somebody stopped (`ContextProvider::run_failed`), as in .NET. Python calls no provider
  then. A history gets no such call: it has nothing to save.
- Where a message comes from is a part of the run (`Origin`). In .NET a property of the message says it, and the caller can set it.
- The answer and the updates of an agent can become the ones of a model (`From`), as in .NET.

**One run with other parts, and several models**

- `RunClient` and `RunHistory` are values of a run: another model client, and another history. Python has neither. .NET has the
  client as `ChatClientFactory`, and the history as an open property of the run. The model name that the agent took from its own client
  does not go to the other one. A history that is only written stays, and a client that keeps an unknown handle in the session is refused.
- `SessionRoutes` lets each session choose its model, as `RoutePersistingRoutingChatClient` of .NET. A route cannot change to another
  service while a service keeps the conversation. When only some of the services keep conversations by default, the option
  `store` must be `false`: with one answer for all of them, some conversations would be lost. .NET checks neither.
- `AgentClient` makes a model client of an agent, as `AsIChatClient` of .NET. An answer that has no text for a reader of a stream still sends
  an update with the id of the conversation.

**Tools**

- When a tool has reached its limit of calls or of failures, the model reads this reason. In Python it reads only "Function failed", and
  can call the tool again.
- An argument that the schema does not name is refused only when the schema of the program says so. In Python the first request to the
  service changes the schema, and the same call is refused from then on.
- When middleware stops the run while a tool works, the result says that nobody knows whether the tool had an effect. Python says that
  the tool was stopped before it had a result.
- The keys of a schema are sorted at all levels. Python puts `additionalProperties` behind them.

**A caller that goes away, and failed runs**

- A run that its caller left saves no history: no half text, and no call without a result, which the service would refuse in each later
  turn. Finished results, and a note for each tool that was stopped, wait in the session. The next run sends them, and the same
  question again is not doubled. In Python the history has the half text or nothing, depending on the moment.
- When no tool had started, the session has nothing of this run, also not the question.
- A run that asks a person or the host something is different: a reader often goes away as soon as it sees the question. The session
  has the whole conversation then, and the next run saves it. In Python and in .NET the history loses the question of the person, and
  the model gets the result of the approved call without its call, which a service refuses.
- An approved call that no message of the conversation has comes back from the record of the session, for example when a history forgot
  it. The model and the history get it before its result.
- A host that sends its result a second time, for example after a broken connection, changes nothing. In Python the model gets two
  results for one call. A program that sends the whole conversation itself decides this itself.
- `run.typed::<T>()` asks for an answer in the form of a Rust type and reads it, as `RunAsync<T>` in .NET. It reads the text of the
  answer.
- `ChatAgentBuilder::save_stopped_runs`, or the value `SaveStoppedRuns` for one run, keeps the question and the half answer. Python does
  not have it. It is off, unless the program asks for it. .NET has it as `PersistPartialMessagesOnCancellation`, and the mark on the
  messages has the same name. These points differ from .NET:
  - It also works when the reader drops the stream, and for a run without a stream (then only the question and the finished rounds
    exist). After a drop, the session has the messages, and the next run writes them to the history.
  - An open call stays, and gets a result that says if its tool had started. .NET removes the call, so the model does not know that a
    tool can have had an effect.
  - A call without the end of its arguments, a reasoning without its signature, and an empty message go away. A service refuses them.
  - When the save fails, the next run saves the messages.
  - When a middleware refused the answer or tried again, nothing of that answer stays. With a closed `SaveGate`, only the question
    stays. Without a gate, the session gets the text of the model as it came, also when a middleware had not shown it yet.
  - A stop while an agent middleware works before the run keeps nothing, because nobody has allowed the question yet.
- What a failed run left goes to the service as history does: without the item ids of the older answer.

**History**

- The history has each message as it was when it was saved. Python keeps the same object in memory, so a later change also changes the
  history: the text of agent middleware, the name of the author, or an approval request. With a store outside of the process, Python
  does not have these changes either.
- A message that the person writes during a run is in the answer and in the history, at the place where the model got it. Python shows the
  answer to a question that is not in the history.
- A call of an earlier run without a result does not go to the model: a person or the host did not answer, and the next message was
  something else. Python hides it only when the history has the approval request. A history that saves after each model call does not
  have it, and the service then refuses each later request. The history keeps the call, so a late answer still works.
- The counters of a run wait in the session also when a batch has an approval and a call of the host. Python loses them.

**An agent as a tool that shares the session**

- The inner agent gets the user of a hosted agent (`keys::HOSTED_USER`) to read, but not the handle of the machine. What it writes there
  does not go back.
- The inner agent gets the values of the program, and nothing that the framework or the outer agent keeps in the session. A key that
  starts with `_` belongs to the framework. Python shares each key that is not in its list, for example late messages.
- The conversation of the outer agent is private too. With Python, both agents use the key `in_memory`: the inner agent reads the outer
  conversation, and writes its own one into it. With one save for each model call, its messages come between a call and its result, and
  the service refuses the next request. To let an inner agent remember its earlier calls, give it a history with its own id, for example
  `SessionHistory::with_id("expert")`.

**Compaction**

- The answer has only what the model and the tools said. The history also has the marks, the ids and the summaries of compaction, with a
  stream and without one, so the next run leaves out the same messages. Python writes them into the answer and into the history, but
  only without a stream. A group or a summary that also has messages from before the run stays out of the history.
- The id that compaction gives to a message has a random part. In Python the messages of two runs get the same ids.
- A summary replaces its messages for good. In Python they come back when the summary also has the message of the person, and the next
  summary costs one more request.
- The counter of tokens of a run goes before the counter of its strategy, as in Python. An agent that has a counter and no strategy counts
  nothing, because nobody reads the numbers. `reduced` of the clients crate counts them for a client without an agent.
- `ContextWindowCompactionStrategy` also counts the instructions and the tools of a request. Python counts only the messages, so the request
  can be larger than the window.
- The conditions of .NET are a part of this version: a `Trigger` looks at the tokens, the messages, the turns, the groups or the tool calls that
  the model still sees. `run_when` runs any strategy only when a condition is true, and `when` and `until` give a strategy for groups its
  start and its end.
- An end that is already true hides nothing. .NET always hides one group.
- With only one group besides the instructions, `run_when` still asks the condition and starts the strategy. .NET then does nothing.
- Several messages of the user in a row are one turn. .NET counts a turn for each one.
- A part of a kind that has no rule of its own, for example the call of a tool of the service, has the size of its JSON. .NET counts it as 0.
- The short text for hidden tool results is the one of Python. The program can set its own text with `with_text`.

## A2A protocol

The types and the connections are the ones of the Rust SDK of the A2A project, for version 1.0 of the protocol.

**Agent on another machine**

- An answer always has the role of the assistant, also the text of a state and a question. Python takes the role that the other agent
  wrote, so its text can look like words of the user in the next run.
- A session has one run at a time, as with the other agents. A second run is refused before it sends anything. In Python the older run
  can end later and write its old task over the question of the newer one.
- When a task ends without a result, the last message of its history is the answer only when the agent wrote it. Python can give the
  caller its own question back.
- A task that failed, was canceled or was rejected gives the reason that the other agent wrote, one time, also next to a part of the
  result. Python loses it when the answer is a whole task.
- A task that waits for a login shows the text of the other agent. Python shows it only when the whole task comes in a stream.
- An address in a card must use `https`, unless the program allows `http`. The program can also name the allowed hosts. This rule comes
  from the .NET version.
- The ready HTTP client follows no redirects and keeps no cookies, so no key reaches another host.
- An error shows no user and no query of an address.
- A context provider that brings middleware is an error, because the other agent runs the model and the tools. Python does not use the
  middleware and says nothing.
- A run that is not a stream uses the call for a whole answer. When an agent refuses a stream, it gets the message one more time as a
  whole call.
- The session has the ids of the task before the reader sees the item. A reader that stops can go on later.

**Agent for others**

- An agent that keeps the state of its conversation itself, for example a workflow as an agent, is an error: all callers would share it. In
  Python they do.
- An agent that has such an agent as a tool, in a wrapper, behind a context provider or as one of its model clients is an error too.
- A cancel stops only the runs of the caller, also when two callers have a task with the same id.
- Each message of the agent is an artifact of the task, also when the agent does not stream. Python writes status messages, and a server
  that does not keep the history of states loses them.
- When the agent fails, the caller gets a general text, and the log has the reason. Python sends the text of the error. The program can
  switch this on.
- The agent gets the whole message with its files. Python passes on only the text.
- The program can keep callers apart. Then each one sees only its own tasks and conversations. The idea comes from the .NET version.
  The pages of a list are made of the tasks of the caller alone. In .NET an empty page with a mark for the next one tells that others
  have tasks. The ready store and each `OwnedTaskStore` read only the tasks of the caller for a list, so its costs do not depend on the
  tasks of the others. For another store and a list without a conversation, all pages of the store are read.
- Runs in one conversation with a session store wait for each other, so no run deletes the messages of the other one.
- A run that the caller cancels, or that nobody reads any more in the mode without tasks, stops the agent. Its session is still saved.
- When the agent replaces a text that it gave before, the artifact goes out again as a whole, without `append`, so the caller and the
  stored task have only the new text. Python adds the new text behind the old one.
- A slow reader gets the whole answer, and so does a caller who waits for an answer with many messages. The SDK alone gives an error
  after 32 events that nobody took.
- What waits for one reader has a limit, 8 MiB without a setting. A reader that is further behind holds the agent for up to 5 seconds. When
  it still reads nothing, its stream ends with an error. The task goes on, and the reader can get it or subscribe to it again.
- An agent can give its answer only at its end, also after updates that have only metadata or counts. The answer is not lost.
- The ready store keeps at most 1000 tasks that ended. They and the tasks that wait for the caller have at most 1 GiB together
  (`MemoryTaskStore::with_byte_limit`). Tasks that ended go first, then the ones that wait for the longest time. A task that works has no
  limit, because it ends or waits soon. Python keeps all.

**Conversions for a server of your own**

- The skills of a card are only the ones that the program names. Python takes them from the providers of the agent.
- A schema with references is followed to find the types of an input.
- The types of a workflow have names and no JSON schema. A text has the mode `text`, a list of numbers has `application/octet-stream`
  and `application/json`, and each other type has `application/json`.
- A workflow that ends with the answer of an agent has the output mode `text`. Python finds no mode for it.
- A workflow that starts with messages of the framework gets no input mode, and a part never becomes such a message. A caller from
  outside could else write a message of the system or the result of a tool.
- An answer of an agent inside of another output, for example in a list, goes out without its `continuation_token` and its
  `_operation_state`. With the token a caller could go on with the work at the provider. Python shows them.
- The modes for the conversion come from the card, so there is no conversion with modes that nobody knows yet. In Python this is an error
  at run time.

## Vector stores

- An error of a service has its code, not its words, because the words can repeat values of a record. A program can read them in the
  cause of the error.
- A store takes a client or a connection of the program and never closes it. The last user of a connection closes it.
- A batch that fails in the middle says how many records are written.
- Results are complete before the program gets the first one.
- A definition, an option or a name that the service would refuse is an error before a request.

## Qdrant

- The keys are whole numbers with a sign, so the biggest key is smaller than in Python.
- Only the HTTP interface is used. There is no store in a local folder.
- Fields with a time or a UUID can have an index, and a list has the index of its items.
- A list in the order of the keys is possible. Each other order is an error.
- A match that is exactly as good as the threshold of a search counts, as in the other stores. Qdrant itself leaves it out, and in Python too.

## Azure AI Search

- The program chooses the version of the API. A feature of a preview needs a version of a preview, and the check comes before a request.
- The parts of an index have the names of the REST interface.
- A threshold for a search has a kind and a value.
- **Context from an index.** The identity of a person goes with a search in an index too, not only with a knowledge base. A knowledge
  source with a hostile name is an error. Empty texts are left out. Runs that start together make a knowledge base one time.

## Azure Cosmos DB as a vector store

- A data field without an index is not in the index of the container. A filter or an order needs an indexed field.
- A filter on a time, a duration, a decimal, bytes or a UUID is an error. Python answers that nothing fits.
- A row without a score is left out, and a wrong score is an error.
- A container that is not there is an error, a record that is not there is not.
- The service keeps whole numbers only up to 2^53, and a `VectorHistory` stores the time in nanoseconds. So it cannot use this store: it
  is an error at the start or at the first save, and nothing is stored. In Python it is the same. Use `CosmosHistory`.

## MongoDB

- The key of the type `ObjectId` is a text of 24 letters in the records, so each record type can have it.
- `ends_with` means the real end of a text. In Python it also fits before a line break at the end.
- A time keeps milliseconds and needs a zone.
- A filter with an object is an error, because the server compares the order of the names too.
- All indexes of a collection are made first, and then the store waits for them.
- One write or deletion is tried again after a lost connection or a new primary server.
- `null` for an option is the same as no option.

## Azure DocumentDB

- The same rules as for MongoDB: one more try after a lost connection, times with milliseconds, no objects in a filter.
- The connection always uses TLS. A connection string that switches it off is an error.
- A test of a list does not mix the list and its items. In Python a list with a null in it is null, and `contains` does not find it.
- A list can have an order. In Python it is an error. Without an order it has the order of the keys, so that the pages fit together.
- A key of another type in the collection is an error of the answer.

## Redis

**All parts**

- A program gives a `RedisConnection` to each part. It closes when nobody uses it any more. Unknown options in the address are an error.
- An error has the code of the server. The words of the server are only in its source, because they can repeat a part of the command. When
  the connection does not open, the words are in no place: that command has the password.
- Redis Search needs database 0 and the protocol RESP2. Another connection is refused at the start.

**History**

- A session always has an id. The list `<prefix>:default` of old Python versions has no use.
- An entry that is no message is left out with a warning, as in .NET. In Python it stops the load.
- After a lost answer the save first looks if the messages are there. So no message is there two times. When others changed the list in the
  meantime and the list does not show it, the save is an error that says so.
- A `clear` is sent one time. When its answer is lost and there are messages, it is an error: they can be new ones.
- `max_loaded` and `count` come from .NET.

**Vector store**

- The values of a filter go next to the query as parameters. Python writes them into the query, and there texts such as `tea.` or `it's`
  find nothing.
- A filter with a text that the index cannot hold finds nothing. In Python it is an error.
- Dates, times, durations, decimals and UUIDs can be stored, but not indexed.
- A field without a type is JSON. In Python it is a text.
- To delete a collection that is not there is no error.
- A write or a delete is sent one time. When its answer is lost, it is an error that says so, because a second time could take away what
  somebody else wrote. A delete is no error when nothing is there any more.
- A search finds the records first and reads them after that, as in Python. A record that changes between the two steps comes with its new
  values and its old distance.

**Memory**

- The words of a question are cut at the same signs as in the index, so `green-tea` is found as `green` and `tea`.
- The program cannot add its own filter in the language of the server.
- All messages of a run are stored in one step, or none.
- An index that fits is used as it is. After an error the next run looks at the index again, so a deleted index comes back.
- An empty name for the application, the agent or the user is an error. `overwrite_index` works one time.
- A prefix with two colons at its end, such as `notes::`, is the start of each key, as it is in the index. The index never finds a memory
  with the key `notes:<id>` that another version wrote with this prefix. To find it, rename the key to `notes::<id>`.

## Local shell and shell in a container

- Local Python code of the model needs an approval for each run. In .NET only the approvals of its tools count, and a program gets this rule
  with `CodeActApproval::FromTools`.
- A persistent shell counts as a memory of its agent, because its folder and its variables stay. So a server for several people refuses
  the agent.
- The log does not show a folder that the model chose.
- Variables and functions of PowerShell stay for the next command of a persistent shell, as in other shells. In Python only the environment
  and the folder stay.
- The description of a persistent shell with a `workdir` says that each command starts there, unless `keep_directory` is set. Python says
  that a `cd` stays, also when it does not.
- A pattern of a policy is a text. `Pattern::exact` keeps large and small letters apart, as a compiled pattern does in Python. Settings such as
  `(?i)` stand in the text.
- When the working directory of a persistent shell is gone, a command does not run and has the exit code 1. Python runs it in the
  directory where the shell is, with the exit code 0, so a command that deletes files can hit another folder.
- `LocalShellOptions::inherit` names the variables that the local shell gets from the program. Without a list it gets all of them, as in
  Python.
- The log names the working directory of a command in `zsh` too. Python names the one of the last command, or none.
- A run that is dropped takes its container with it, also while the processes of a shell that ended are cleaned up. The next command gets
  a new container.

## Telemetry

**What a span says**

- `error.type` is the kind of the error, for example `TimedOut`. Rust has no name of a class.
- The status and the event `exception` have the text of an error only when the program allows private data. There is no stack trace and no
  `exception.escaped`. The layer of `tracing` adds the `level` and the `target` of the event.
- A question for a person and an early end of a loop are no errors of the tool.
- The arguments of a call without arguments are `{}`. Python writes `None`.
- `server.address` is the host. The address has no user, no password and no path. A client that knows only its host gives no `server.port`.
- A list of texts, for example the reasons of the end, is a text with JSON, because `tracing` has no lists.
  Python writes the stop texts as a list and the reasons as JSON. .NET writes both as lists since version 11.1.
- The settings of a request are also on the span `chat`, as in .NET. Python has them only on the span of the agent. The span `chat`
  also has `openai.api.type`, `gen_ai.request.stream` and `gen_ai.response.time_to_first_chunk`.
- The tool definitions have the tools of the run too. The work of a compaction is not inside the span `chat`.
- A stream that the program drops counts as closed early: the span has what is known, and the time is measured without an error.
- The sum of a run has the tokens of its last request too, when the run ends early.

**What a program does**

- A log line has the text of an error only when the switch for private data is on. Without it, the line has the kind of the error, and
  the status, the code and the request id of a service, for example `ChatClient (status 429, code rate_limit_exceeded)`. Python writes
  the text in most places, and the text can repeat a message of a person or a result of a tool. `LoopConfig::logs_private_data` and
  `McpServerBuilder::traces_sensitive_data` allow it for one loop and one server.
- A wrong value of a switch in the environment of the process counts as off, with a warning. It does not stop the program.
- An embedding client tells nothing by itself. The program puts an `ObservedEmbeddingClient` around it.
- `observes_requests` in the settings of the tool loop switches off the spans of the requests, for a client with spans of its own.
  It comes from .NET.
- `LoggedClient` and `LoggedAgent` come from .NET. They write private data only when the program allows it, also on the level "trace".
- The time until the first part of a stream and between two parts is measured, as in .NET.
- An MCP connection belongs to all runs, so the text of an error while it opens or loads its lists follows the switch of the process. The
  text of a failed call follows the switch of its run.

**Workflows**

- One run has one span. .NET also has a span for the session around it.
- `error.type` is the kind of the Rust error. The text of an error follows the switch for private data.
- A blank name of a workflow and a blank id of a conversation are left out, as in .NET.
- The build of a workflow counts as a used feature only when it works, as in .NET. Python counts it before the checks.
- A message carries the trace context of its sender, also in a checkpoint. It has the id of the span inside, so there is no second
  list with ids. Python stores both.
- Links between spans need a place that knows the numbers of a trace, for example the crate `agent-framework-rust-opentelemetry`.
- A message that a task of an executor sends belongs to the span of the executor.
- A run that is stopped or dropped is no error on its span.
- The texts of errors in the events of a run follow the telemetry switch, until the program decides with `sensitive_data`.
- `message.type` is `standard` or `response`, and the types of messages have their own names, not the ones of Python classes.
  `message.payload_type` is the type of the content. Python writes the type of the envelope, which is always the same.
- `hide_span` leaves out one kind of span. It comes from .NET.

**Exporters**

- The set-up gives a layer for `tracing`. The program adds it to its subscriber, because a process has only one.
- `OTEL_EXPORTER_OTLP_TIMEOUT` counts milliseconds, as the specification says. Python counts seconds.
- The values in `OTEL_EXPORTER_OTLP_HEADERS` and `OTEL_RESOURCE_ATTRIBUTES` can have escaped letters such as `%20`, as the specification
  says. Python sends `%20` as it is.
- A wrong protocol, compression, time, address or certificate is an error at the start.
- The extension of VS Code gets no headers. Python sends it the ones of the environment.
- No request follows a redirect, so a header with a key stays with its service.
- With HTTP, the log lines of the OpenTelemetry library have only the scheme, the host and the port of the address. The rest can hold a key.
- The program can also give own certificates as texts (`otlp_certificate`, `otlp_identity`). The files of `OTEL_EXPORTER_OTLP_CERTIFICATE`,
  `OTEL_EXPORTER_OTLP_CLIENT_CERTIFICATE` and `OTEL_EXPORTER_OTLP_CLIENT_KEY` are read one time, at the start.
- What the program says about headers and compression wins over the variables of the process, also when it says "none".

## Workflows

**Checkpoints and state**

- A checkpoint is JSON without code and without names of classes. It names the types of messages in words that the program chose. Python
  stores other values as pickle with a list of allowed classes. A checkpoint of Python that has pickle in it is refused.
- A value that the program stores under a name of the runner cannot damage a checkpoint.
- A workflow with a name refuses a checkpoint of a workflow with another name, also when both graphs are equal. Python compares only the
  graphs. A workflow without a name takes each checkpoint of an equal graph, as in Python.
- The order of the sources of a join, and the order of the targets of a selection, belong to the signature of the graph.
- A checkpoint that cannot be read is always the same kind of error, and it has the reason.
- A checkpoint writes down the order in which the sources sent their messages (`_message_sources` in its facts), because the order decides
  what a join gets. Python trusts the order of the names in the JSON object, which a database or another program can change. An older
  checkpoint without this list gives the sources in the order of their names.
- A checkpoint in the middle of a run says which messages at a join come from earlier runs that ended well (`_settled_messages`). When the
  restored run fails, these messages stay and the others go, as without a restore. In Python all of them stay.
- A restore that fails changes nothing: the state, the messages, the joins, the open requests and the states of the executors are as
  before. In Python the state, and the executors that came before the failure, are already new. To go back, a workflow that worked before
  calls `on_save` one more time before the restore. Two things cannot go back: an executor with `on_restore` that cannot save its state
  or whose workflow never worked before (the error names it), and a restore that is dropped in the middle.
- When a file is deleted, the deletion waits for the writes to the same file that came before.
- A checkpoint with a value that is too deep for the reader (more than 127 lists and objects inside of each other) is refused when it is
  saved. The checkpoint before it stays the last good one.
- A saved checkpoint file is on the disk when the save is done, so a power failure does not take it away. Python leaves the time to the
  system. When the disk does not confirm the name of the file, the save is an error, and the same checkpoint can be saved again. A file
  system that cannot confirm the names in a folder gives no error, and the newest files can be missing there after a power failure.
- A time that does not exist, such as 30 February, is older than each real time.
- `Debug` shows the types of values, not the values. Python writes the data of an event into its text.

**Requests and answers**

- When one answer of several is wrong, none of them is used, and no request is taken back. A wrong answer of a sub-workflow is refused
  before anything runs.
- One run cannot answer a request and take it back.
- A second question with the ID of an open one is an error, and the first question stays open. In Python the second one takes its place,
  so an answer to the first question counts for the second one.
- An answer reaches a sub-workflow only when its question is still the open one, not another question with the same ID.
- The error of a sub-workflow that fails keeps its kind in the outer workflow. Python makes a new general error with the text.

**Graph**

- A condition for one type is false for a value of another type. In Python the function gets the value and can fail.
- `Condition::takes`, `Condition::refuses`, `Selection::all_when` and `Executor::aggregate` come from .NET. So do the texts at edges.
- `Context::halt` comes from .NET (`RequestHaltAsync`): the run ends after its round, and an event `halted` says who ended it. In Rust the
  messages, the open requests and the half-full joins of the ended run go away, so the next run starts clean. In .NET they stay.
- A run that fails or is dropped in a round leaves no message in a join, also not from its good rounds. What a good run left there stays.
  In Python a later run gets a list with a message of the failed one. After a failed run of a checkpoint that had messages in flight, the
  joins are empty; the checkpoint still has them. What a workflow inside of an executor finished stays, as the memory of an executor does.
- `Context::get_or_set_state` comes from .NET (`ReadOrInitStateAsync`).

**Agents in a workflow**

- The answer of a workflow names the model that wrote it. Without a stream it also says why the model stopped. Python leaves both out.
- There is one set of values for the agents of a run. The part that is JSON is in the checkpoints. Values of the program
  (`WorkflowRun::value`) never are. Python has separate values for tools and for clients.
- A new message without values clears the values of the run before.
- The mark that holds back results of tools next to a call for a computer goes away with the run, also when the run is dropped.
- An answer is always the word of the agent. An agent on another machine can write a message with the role of the system or of a user. In
  Python the other agents get it with this role. This is the same in a durable workflow and for `InvokeAzureAgent`.

**A workflow as an agent**

- Only the new input answers open requests. Python also reads old messages of the session.
- Only the session that got a question can answer it, also after a restore from a checkpoint. In Python each caller of the agent can. The
  ID of the session is in the facts of the checkpoint (`session_id`). A run without a session counts as a caller of its own.
- The outputs of a restored run reach the caller. A restore without input shows the open requests again.
- A whole answer has the id of the agent, the finish reason, the token to continue and the properties, as a stream has.
- When the first executor does not take text, a text that is JSON is read as its type.
- An output `null` gives no message.
- Middleware for one run is refused, because no single agent gets it.
- The agent names the session keys of all agents inside: their providers, histories, approvals and the handles of their service. So a screen
  cannot write them.
- A workflow can say who remembers the conversation of a session (`WorkflowBuilder::conversation`). In Python each run gets the whole
  history, and the agents also remember it themselves, so from the second question on they see a message several times and the input
  grows twice. A workflow of the program does the same here, until it says something else. The ready teams never do it, see
  **All teams**.
- In a stream, the reader gets the answer of an agent that sends no updates. In Python the reader sees nothing of it.

**Workflow functions**

- A step has a name and a version that the program gives. Python finds a step by its code, so a small change of the code loses the
  progress. Two different steps with the same name are an error.
- A function can ask several questions at the same time. Answers of earlier runs stay known.
- An answer counts only for a question that was asked. Python also takes an answer next to it that nobody asked for, so a person
  could agree before the question exists. An answer that was given does not change, but the same one can come again.
- Each question of a run needs an ID of its own, and an answer does not count when the question has changed since. Python compares only
  the ID.
- The results of steps inside of a step belong to it. A later call with the same input runs, also after a restart. In Python it gets the
  result from the inside.
- Events reach the reader while the function works.
- Work outside of a step stops at a pause. What must happen one time belongs into a step.
- A checkpoint that cannot be saved is an error, because a step with an effect could run again.
- The function as an agent uses its context providers. Python only stores them.

**Drawing**

- Names and texts are escaped, so they cannot change the drawing. Python writes them as they are.
- Nested workflows with the same names stay apart.
- Words of Mermaid, for example `end`, get another name inside of the drawing.
- A picture needs a path and the program `dot`. There is no library for it.

**Evaluation of a workflow**

- An answer without a question of a person is scored with an empty question. Python leaves it out.
- When some runs have an output and others do not, the results are `partial` and say how many. In Python the missing ones are not seen.
- A finished run can also have an expected output.
- When a program scores only the agents, the results of the workflow have no counts. Python adds the numbers of the agents.
- A streamed answer is joined before it is scored. Python scores only its last part.
- `WorkflowEvaluation::new_for_each_run` keeps the questions apart. In Python a question can see the conversations of the ones before it.

**Checkpoints in Azure Cosmos DB**

- A storage can have an owner, a tenant and a person. Then the partition key has three levels, and each query names the owner, so an id of
  another person finds nothing. Python has only the name of the workflow: everybody who can use the storage can read each checkpoint by
  its id.
- Numbers come back as they were. Azure Cosmos DB keeps numbers with 53 bits and writes `1.0` as `1`, so the document has the exact text
  of such numbers in a second place (`exact_numbers`). In Python they change.
- A checkpoint above 2 MB, or one that nobody could read again, is refused before the first request. Python finds a large one only in the
  answer of the service.
- The name of a workflow can have a `/` or another letter that the service does not take in an id. Then the id of the document is a hash.
  Python fails.
- A save or a delete whose answer is lost is sent again.
- When two workflows have a checkpoint with the same id, `delete` is an error. Python deletes one of the two.
- `ids_after` lists the checkpoints that follow another one, as in .NET.
- The newest checkpoint is the one with the latest time, also when the times have different zones or forms. Python takes the last text.

## Agents behind a server

**Owner and session**

- Each request has an owner, and the program gives it. There is no default that shares sessions. Python leaves this to the program.
- The id of a new session comes from the owner and from the id that the caller sent. So a store or a service that knows only the id of
  the session keeps two owners apart. Python uses the id of the caller.
- `AgentState` takes an agent or a function that makes one. Python also takes an awaitable, because its types cannot tell them apart.
- Runs in one session wait for each other, so no run deletes the messages of the other one.
- The session is also saved after a run that failed or that nobody reads any more. Python saves it only after a good run.
- The store without a setting keeps the 1000 sessions that were used last. In Python it grows without end.
- A session in memory has at most 32 MiB, and a program can change it. The run that makes it larger ends well. The next one gets an error
  that says that the conversation is too long. In Python it grows without end.
- All sessions in memory have at most 1 GiB together, and a program can change it. Above it, the owner with the most bytes loses the session
  that was not used for the longest time. A session with a run stays. In Python they grow without end.
- All that a server keeps in memory has one limit for all owners. A busy owner loses the own old values, and not the ones of others.
- The answers of the Responses server, the conversations in memory and the checkpoints of workflows in memory have a limit in bytes too:
  1 GiB for each of these stores. Above it, the owner with the most bytes loses the value that was not used for the longest time. A program
  can change it for the answers (`answers_bytes`) and the conversations (`total_bytes`). Python and .NET count no bytes.
- An answer that is larger than its store alone still reaches its caller, and the server does not keep it. A conversation in memory has at
  most 32 MiB. The run that makes it larger ends well, and the next one gets the error that the conversation is too long. Checkpoints
  that are larger than their store alone go away after the turn, with a warning in the log.

**Connections and errors**

- A run stops when its caller goes away. The reader sets the pace: at most 16 events wait for a slow one.
- A stop also ends a function of the program that makes the agent. Without that, a cancelled answer waits as long as the function.
- A run gives its thread back regularly, also when its agent never waits. So a fast agent cannot block a server with one thread.
- The caller gets a general text for a failure of the agent. The log has its kind, and the reason only when the program allows private data.
- A stream that is silent for 15 seconds sends a comment, so that no proxy closes it. Clients skip comments.

**Responses API: what the caller sends**

- `ResponsesServer` keeps answers, runs them in the background and gives them again, as the server of .NET. Python has only the functions.
- A new answer never takes an id from the request. An id of another owner is not there, also for `cancel`: status 404. .NET says 400 there.
- Messages with the role `system` or `developer` are left out, with a warning in the log, also in Chat Completions and in the items of a
  conversation. A person who writes to the agent must not give it instructions. When nothing else is in the request, it is the same as a
  request without input. `AllowedOptions::trust_client_instructions(true)` keeps them, and `ConversationsServer` has a setting with the same
  name. Python and .NET always give them to the model.
- An unknown `previous_response_id` is an error. Python starts a new session, and the agent has forgotten the conversation without a word.
- `previous_response_id` together with `conversation` is an error, as in Python. .NET takes the older answer.
- `function_call`, `function_call_output`, `mcp_approval_response`, `input_audio` and a picture by its `file_id` are read. Python refuses them,
  so a caller cannot run its own functions. An unknown item is refused. .NET leaves it out.
- An option that does not reach the run gives one warning for each setting, not one for each process. `refuse_others` and `function_tools`
  come from .NET: an error in place of the warning, and only the functions of the caller.
- A function of the caller with the name of a tool of the agent is refused by the tool loop. .NET sends both to the model.

**Responses API: approvals**

- A question goes out as `mcp_approval_request` and its answer comes in as `mcp_approval_response`, as in the API of OpenAI. .NET has events of its
  own, which official clients do not know.
- An answer counts only for a question that is open in the session of the caller, and one time, also when several requests go on after the
  same older answer. The call comes from the session and never from the request.
- The answer that asked knows which of its questions are closed. When it is deleted, or when the store of the sessions dropped it, its open
  questions are closed too.
- An agent cannot ask again with the id of an open question.

**Responses API: what the caller reads**

- Each item has its events. Python has them only for messages, so the numbers of the items have gaps. The finished answer has the same items as
  the stream, with the same ids.
- A call reaches the caller only after the agent confirmed the end of its message.
- Citations stay in the answer and in the events. A citation of a page without a place in the text is left out, because the form needs one.
- The call and the result of a tool of the service are one item, also when something came between them.
- Texts of two agents are two messages.
- The server also shows pictures, sounds and files, as .NET. The functions refuse them, as Python. The server fills counts that nobody
  measured with 0, because official clients need all of them. The functions leave them out.
- The JSON of a provider is read only when a client kept it as JSON. A call or a thought never comes from there.
- An error in the answer of an agent is a text. .NET shows it as a refusal of the model.
- A failed run has the status 500 for a caller who waits, and `response.failed` in a stream, also when the agent panics.

**Responses API: background and streams**

- One owner can have 32 answers in the background, and all owners together 128. A program can change both.
- An answer in the background goes on without its caller. Any other one stops when its caller goes away. .NET lets it go on.
- `starting_after` counts the numbers of the events. Only an answer in the background can be read again as events.
- The events of an answer in the background have a limit. A reader who is too late gets no event that is wrong, and reads the finished answer.

**Conversations API**

- Python has none. As in .NET, a program can keep conversations with their items. The store of the program is behind `ConversationStore`.
- A conversation belongs to its owner. Items that somebody adds between two runs or during one reach the agent with the next one, one time,
  also when somebody deleted items in front of them.
- An answer in a conversation needs one that exists, when the server has a store.
- Who deletes an item gets the conversation, as the clients of OpenAI read it. .NET answers with `conversation.item.deleted`.

**Chat Completions API**

- Python has none. As in .NET, the server keeps nothing, and the caller sends the whole conversation.
- There is one choice with all texts of the agent. .NET makes a choice of each content, and clients read only the first one. A picture or a file has
  no place in this API, so its address or its data has a line of its own in the text.
- The calls that the agent ran itself are not shown. .NET shows them, and a client would run them again.
- The calls of an earlier answer and their results come along. .NET loses them.
- Calls for the caller come at the end of a stream, after the confirmed end.
- An approval has no form in this API, so the run fails, and the log says why.
- `data: [DONE]` comes only after a complete answer. After a failure the last event has the error.
- The counts come in a stream only for `stream_options.include_usage`.

**Agents as tools of an MCP server**

- Each call has an owner. In Python the owner is a choice, and without it everybody who knows the id of a session can go on with it.
- A mistake in the definition of a tool, also in a schema, is found when the program makes the tool. Python finds it at the first call, and
  then the tool always fails.
- A schema that points to another server is refused. The check of a call never loads anything.
- `AgentMcpServer` is a whole server with several tools. Python leaves the server to the program. Over HTTP it takes only the names of hosts and
  the web pages that the program lists, and it keeps no session of the protocol. `AgentMcpServer::of_agent` is `Agent.as_mcp_server` of
  Python, for each `Agent`.
- A client gets log messages only when it asked for them, and only from the level that it named. They have the names of the tools, not the
  arguments. In Python each client gets all of them, and a client that sets the level also changes the log of the program.
- The client of a failed run gets a fixed text. Python sends the text of the error.
- A caller that takes its call back stops the run. Over HTTP it must close the request, as the version of the protocol from 2026 says. An
  older client sends a message instead, which the server cannot give to the right call without a session. Then the run ends with the
  connection.
- A whole number can come as `3.0`, as in Python. The option of the run is the number 3.

**Workflows**

- `WorkflowState` keeps the checkpoints of each conversation, as in .NET. Python leaves them to the program.
- Each turn gets a new workflow. Python and .NET can share one, and Python warns about it. An executor keeps values between its runs, so
  a workflow with an executor of an earlier one is refused, also when it is in a workflow inside of it.
- `AgentState` refuses a workflow as an agent, as in Python, because it keeps the state of its conversation. Python also refuses a function
  that makes a new one for each request. Here this is allowed, because nothing is shared.
- The new agent for each request must really be new. When it brings a memory of an earlier one along, for example the same workflow behind
  a tool, the request is refused. The same is true for a new workflow around such an agent.
- A workflow of a server needs a name, because its checkpoints belong to the name.
- Only the newest checkpoint of a conversation stays.
- After a failed turn the conversation is as before it. A stopped turn is finished at the next turn. A tool of the lost round can run again,
  as in Python: this is a known limit, because the record of the started tools is in the session of the agent, and a checkpoint has it only
  at the end of a round. A possible correction has two steps: `workflows` gives out the record of each agent and puts it back after the
  restore, and `WorkflowState` saves it beside the checkpoint, whose format Python and .NET share.
- An input that the workflow cannot take is an error. .NET goes on without it and writes a warning.
- `WorkflowMcpTool` gets the type of the input from the program and compares it with the workflow. Python reads it from the workflow.
- Messages in a list are texts in the result of the tool. Python writes their JSON.
- .NET puts an item `executor_action` for each step of a workflow into the answer. Official clients do not know it, so here the program
  asks for it with `ResponsesSettings::steps` (feature `workflows`). The results of the steps are a choice of their own, because the
  workflow does not show them in its answer. Python has no such item.
- The text of a failed step is a general one. .NET has a setting that shows the text of the error. Here an agent or a middleware around the
  workflow can add an error content to the update of the failed step, and the caller reads its text.
- A step in the input of a request is left out, as in .NET, so a caller can send a whole answer back.

## The screen for developers (DevUI)

**Who may use it**

- A server on the own computer answers only requests with the name of this computer in `Host`, only callers of this computer, and no
  page of another site that wants to change something. Python checks `Host`, .NET checks all three. The answer to a wrong `Host` has
  the status 400 as in Python, and not 403 as in .NET.
- `::1` is an address of the own computer too. Python asks for a token there.
- The token that the server makes itself goes to the terminal and never into the log.
- `/meta` needs the token as in Python. In .NET it does not, and in .NET the files of the screen do.
- A program can put the routes into its own server. The rules of the screen apply to these routes and to no other one.

**Agents and workflows**

- A folder holds definitions in YAML and not Python modules. The kind of a flat file is known before it is loaded. A name of a file
  never leaves the folder, also not through a link.
- A definition that names the address of a service must bring its own key. The key of the environment stays with its own service. A
  definition reads only the variables that its `.env` file has or that `--env` allows.
- When the `.env` file names the address of a service, the key comes from the same file or from the definition. Without one, the
  definition does not load. `${NAME}` in the file reads only the file and what `--env` allows. So a folder of somebody else cannot send a
  key of the developer away.
- The page of an agent names its context providers, but no middleware, which has no name in Rust.
- There is no `--reload`. The button of the screen reads a changed definition again.

**Runs**

- Each run of a workflow begins fresh, or from the checkpoint that the request names. In Python a workflow keeps its state from run
  to run. A second run of the same workflow waits for the first one; in Python it fails.
- A run that failed ends with `response.failed`. Python sends `response.completed` after some errors.
- The screen can read a response again from any event, also after a lost connection: the server keeps the events of open responses
  and of the last 20 ended ones, up to 4 MiB for each. A run stops when nobody reads it.
- The name and the arguments of an approved call come from the question that the server kept. An answer counts one time, only in its
  conversation, and only when the whole request is valid. Python does this for agents. For a question of a workflow it takes what
  the screen sent, also another call. It also lets a conversation answer a question from outside of a conversation.
- An answer to a question of a workflow counts for the newest checkpoint. A developer who names an older checkpoint goes back in time
  and can answer its question again, as in Python.
- A caller gives a workflow words and files. A call or a result in its input is a text there.
- The event for the end of an executor has a place of its own in the output, and its result is always a list.
- An output with the answer of an agent is shown as its text. Python shows the object.
- An agent that gives its answer only at the end, without parts, is shown too. Python shows nothing.
- The schema for a form has each part at its place. Python sends a `$ref` for an enum, and the screen does not follow it.
- The error of an executor that failed is a text. Python sends an object, and the screen shows it as `[object Object]`.
- The start page says `"runtime": "rust"`.

**Conversations and checkpoints**

- The messages of the runs and the items that somebody added are one list, and an item has the same ID in each answer. In Python these
  are two lists, and an added item gets another ID when it is listed.
- There are limits, so a server can stay open for days: 1000 conversations, 1000 checkpoints in each, 2000 traces, 10 000 open
  questions, 1000 deployments. The oldest one goes.

**Errors**

- The developer reads the whole error on the screen, and in the mode `user` nobody does. The log has only its kind.
- An error of the service of OpenAI behind the proxy keeps its status. In Python it is always 500.

**Deployment**

- The container is built for a Rust program. A `Dockerfile` of the developer stays as it is. Python writes over it.
- The image has no `.env` (also not `.env.*`), no keys and no `.git`: the build gets a copy of the folder without them. The answer names
  the variables that the app needs, without their values. Python copies all files of the folder into the image.
- A deployment stops when the page that shows it is closed.
- Names and addresses go to `az` as arguments. No shell reads them.

**One screen for several servers**

- .NET has it as a part of Aspire, and here it is `Gather` for each program. Python does not have it.
- It needs a token by default. A server behind it gets neither this token nor the cookies of the browser, and its own rules for foreign
  pages do not reach the browser.
- A path with a `..` in it is refused. The name of a server can have a slash, and then the longest name counts.
## Orchestrations

**All teams**

- In a group chat, a Magentic team and a team with handoffs, an agent gets the answers of the others as texts, with the name of who said
  it. Calls of tools, their results and thoughts stay with the agent that made them. In Python, a Magentic team sends them to everybody.
  A sequential team passes the whole conversation on, as in Python.
- What a person answers counts as messages of a user. In Python the answer can come with the role of the system or of an agent, also from
  another machine.
- A team that works as an agent with a session shows each message to each agent one time. In Python the agents see the old messages again
  with each question.
  - A group chat, a Magentic team and a team with handoffs keep the conversation themselves, and get only the messages that they do not
    have. A new process has none, so it gets the whole history one time. A checkpoint knows how far it goes.
  - A sequential and a concurrent team get the whole history each time, and their agents forget the question before. So the first agent
    also knows the last answer of the team. The agents do not remember their own calls of tools from an earlier question. .NET keeps them,
    but there the first agent does not know the last answer.
  - Another session starts with a clean team. In Python it goes on with the conversation of the session before it.
- A builder makes each manager with a function, so two workflows of one builder never share its state. In Python they can.
- The builder refuses a wrong setting when it builds, and not in each setter.
- .NET turns the answers of other agents into messages of a user, and shows the answers of all participants as progress. Python does
  neither, and so does Rust.

**Concurrent**

- The usual aggregator writes the name of the agent on an answer that has none.
- A participant that says nothing has no part in the joined answer. Python then takes the last answer of an agent in the input.
- One participant alone is allowed.

**Group chat**

- The usual limit is 40 rounds, as in .NET. Python has no limit of its own: the chat ends with the error of the workflow after 100
  steps. `max_rounds(None)` takes the limit away.
- The count of the rounds and the order of a round robin begin again with each new input. Python goes on with the old count, so a chat
  that has reached its limit never works again.
- An agent hears what was said after its last turn, also when a later input begins. In Python it misses the end of the chat.
- Only the answer of the participant with the turn moves the chat on. Other messages are kept for all.
- After an error of its service, the agent that manages the chat gets the same input again. Only a wrong answer gets the text about
  the mistake. Python sends that text in both cases, and the input is lost.
- `"true"` and `"false"` as texts are accepted in the decision of a manager.
- An agent that manages a team cannot ask a person or the host. It is an error, because nobody could answer it.
- .NET ends the chat when a manager chooses the same agent two times. Python does not, and so does Rust.

**Magentic**

- The usual limit is 50 rounds. Python has none of its own, and ends with the error of the workflow after 100 steps.
- Three failed looks at the progress in a row end the run with the error of the manager. Python makes a new plan again and again.
- The answer about the progress must have all its fields. Python reads a missing one as an empty text. When the task is done, the next
  speaker and its instruction are not necessary.
- A new message while the team works, or while a person looks at the plan, is ignored with a warning. Python starts a second plan and
  mixes both tasks.
- An answer of a participant without the turn is kept, but it does not give the turn to a second one.
- Places in a prompt are filled in one pass. Text of a person with braces stays as it is. A brace in a prompt needs no second one.
- The signal to begin again goes only to participants with a handler for it.
- The calls of the manager for the facts and for the plan give back only text to it, without its thoughts.
- .NET asks a person about the plan by default. Python does not, and so does Rust.

**Handoff**

- After 50 handoffs without a message of a person, the team asks the person. In Python two agents can give the conversation to each other
  until the workflow ends with an error after 100 steps. `max_handoffs(None)` takes the limit away.
- The tool for a handoff ends the run of the agent itself, behind all middleware. In Python a middleware of the builder does it. The rules
  are the same: only a call that really ran moves the conversation, and only to the agent that the builder gave to this tool.
- All agents hear each new input. In Python only the first input goes to all, and a later one only to the start agent.
- What the others say while an agent waits for the answer about a tool comes with its next turn. In Python it is lost.
- A setting for an agent that is not in the team is an error. Python ignores it.
- By default the agents share only texts, as in Python. .NET shares all calls of tools without the handoffs. `shared_tool_calls` does the
  same in Rust, and `handoff_instructions` adds the instructions of .NET.
- The tools have the names of Python (`handoff_to_<name>`) and no arguments. .NET counts them, and asks for a reason.
- After an answer without a handoff, the team asks the person, as in Python. In .NET the run ends.
- The condition for the end is also looked at after a handoff, as in Python. .NET does not.
- An agent that gets the conversation back gets the result of its handoff. .NET adds a message of a user that says to go on.
- A second handoff between the same two agents replaces the first one with a warning, a target without a description gets a usual text, and
  a limit of 0 prompts asks the person at once. All three are as in Python, and .NET refuses them.

## Sessions in Azure Blob Storage

Python has no such store. The names of the containers and blobs are the ones of .NET, but the JSON of a session is the one of this
framework, so a .NET program cannot read it.

- A save replaces only the version that the session was loaded from. .NET always writes, so the last process wins and the work of the
  other one is lost. Here the second save is an error with the source `SessionChanged`, and it changes nothing.
- So a new session cannot take the place of one that is there, and a session that somebody removed does not come back. To start again
  with the same key, delete it first.
- A save whose answer was lost is no change of somebody else: each blob has the id of its last save.
- A delete removes only the version that is there when it starts. When somebody saves the session in the same moment, the delete is an error
  with the source `SessionChanged`, and the newer session stays.
- A session with a value that is too deep for the reader (more than 127 lists and objects inside of each other) is not saved.
- The container is made by the first save that finds none, and not before the first read. A store that only reads needs no right to make
  one.
- An answer 404 without the code of the service is an error. It can come from a gateway, and "no session" would start a new conversation.
- A session of more than 100 MiB is not saved.
- The prefix of the names cannot have an empty part, `.` or `..`, because the address would lead to another place.
- The line in the log about a session that was not there names no session and no agent.
- A token goes only to an address with `https`.
- There is no login with a shared access signature. A program can give its own transport to `BlobSessionStore::over`.

## Telegram

- Python has only functions for the JSON of Telegram. Here there is also a bot client and a server for the webhook.
- A session of the server belongs to one person in one chat, and to one topic. `telegram_session_id` is as in Python: a group has one
  session for all, so two people would read the conversation of each other.
- The server starts only with a secret for the webhook and with a rule for the chats. Updates of bots, of channels and of admins without
  a name are ignored, because nobody knows which person is behind them.
- The media type of a file comes from the sender. A text that is no media type counts as `application/octet-stream`.
- When a file has no address, the error does not name the id of the file.
- One person has at most 5 messages that run or wait, in all chats and topics of the bot. One more is ignored.
- A message changes at most once in an interval. Python changes it with each update, and Telegram then refuses the changes.
- When Telegram refuses the marks of a complete answer, the answer stays as plain text. When a photo does not arrive, the person reads
  that something failed.
- After a text was cut at the longest length, no later letter is added to it.
- A conversation that starts from new gets a new session id, so a history outside of the agent does not bring the old messages back. That
  also holds when the session store forgets the new session.

## ChatKit

- There is no package of OpenAI for Rust. The crate has the JSON of threads, items and events from `openai-chatkit` 1.6.6, and its tests
  read examples that the package wrote. A widget is JSON without a check. A type that the crate does not know stays as it is.
- The items of one conversion must be of one thread. A file that belongs to another thread is left out. Python converts both.
- The function that loads files gets the complete attachment, not only the id.
- The media type of a file comes from the browser. A text that is no media type counts as `application/octet-stream`.
- An answer that comes in one body, without updates, is shown too. In Python it gives no event.
- The time of an item has its zone. Python writes the local time of the server without a zone, and a browser in another zone shows a wrong
  time.
- The id of a message has 32 random letters, in Python 8. With 8, two messages of a large program can get the same id.
- `for_browser` removes hidden items and the metadata of files from an event. In Python the server of the ChatKit package does it.

## Microsoft Foundry

**Connection**

- No request follows a redirect, so a token never goes to another host. Python follows it and takes away the mark of the features.
- A token that still works stays in use when a new one cannot be fetched, with a warning. It is only for its own scope and tenant.
- An address with a name or a password in it is refused. An error about an address never repeats it.
- The address of a project and of its models needs `https`, because a token or a key goes there. Python also sends it over `http`.
  `allow_http_on_this_machine` allows `http` for this machine only, for a test.
- A project can come with its own transport. A header of one call wins over one of the client, and that one over one of the project.

**Requests for a consent**

- A link needs `https` and a host that a person can see. A link with a name before the host, a space, a control character or a backslash
  is left out, because it can hide the real host. Python looks only at `https` and at the host.
- The same request comes one time in a stream, also when the service sends it in two events. One that comes only with the end of its
  item is shown too.
- The log has the id of the request and never its link, because the link can hold a code for one sign-in.

**Tools of the service**

- The code interpreter keeps all fields of its container.
- The headers of an MCP server are not sent together with a connection of the project, as in Python. Here a warning says it.
- `browser_automation` is the current tool. Python has only the preview, which is `browser_automation_preview` here.
- `OpenApi` and `StructuredOutput` come from .NET.

**Agents of the project**

- A system or developer message of the program is not sent, because the instructions belong to the agent in the project. A warning says it.
- `extra_body` of the agent and of the run are put together. In Python the one of the run replaces the other one.
- The name of an agent is checked before a request.
- The handle of a hosted agent comes from the options of the run, then from the program, then from the session.
- A session has one run at a time, and the agent holds it itself. A second run is refused before the middleware of the agent runs and
  before something is sent. In Python both runs go on, and the last one that ends writes its handle.
- When the client knows the definition of the agent and the program gives some of its functions but not all, the missing ones are an error
  with their names.
- `agent_endpoint`, `published` and the identity of a user (`HostedSession`) come from .NET. `Debug` says only that there is an identity.
- A session that works for one user cannot be bound to another one, because the machine and the conversation in it belong to the first
  one. .NET writes the values into a new session only.

**Files and vector stores**

- Python has none. As in .NET, a project can keep files and make a vector store with them.
- When a file or the store is refused, or when nobody waits for the call any more, the files that it uploaded are deleted. .NET leaves
  them there when the store is refused. A store that exists already stays, and the error has its id.
- A short problem of the service during the wait is no error. The request goes out again, up to 3 times.

**Toolboxes**

- The user and the id of the call come from a `HostedRequest` in the values of a run. Python reads them from a context of the platform SDK.
- Each id of a call has a connection of its own. Python has one connection, and a request with another id waits until the others are done.
- A tool that ran without an approval does not run any more after the toolbox changed its rule, or after its list could not be loaded.
  Python does the same.
- A failure of a list or of a call is a request for a consent when each source failed for that reason, whatever the code of the error
  is. Python accepts only the code `-32006`. A source can be without a type; with a type it must be `mcp` or
  `a2a_preview`, as in Python. .NET takes each type. One link that is not allowed makes the whole failure an error.
- The pages for a consent are the two domains of Foundry. .NET allows each `https` address. A program can give its own list, also with
  `https://*.example.com`.
- An error about a consent never has the link in its text or its causes. It names the sources that failed.
- A tool that needs a consent during its call pauses the run with the request, as an approval does. The call has a
  result that says it, so the model can call the tool again after the consent.
- `ToolboxSet` opens several toolboxes for one request, as the host of .NET does. Its end gives an error when the credential fails.
- A request is not sent again after a status such as 503. .NET sends it up to three times, but a call can have done its work.
- The skills are kept for the last caller only, as in Python. A skill always reads with the sign-in of the run that found it. In Python it
  reads for the caller of now, and refuses another person.
- A prompt of a toolbox runs with the sign-in of the person who uses it. A tool of another person does not run at all.

**The Foundry server**

- One server can have several protocols, as in .NET, and all of them serve one agent. Python has one protocol for each server. Two hosts
  with different agents are refused when the server is built. .NET compares the objects. Here two agents are the same when they have the
  same id, and a function that makes the agent for a request needs the id with `with_id`.
- The same protocol a second time is an error. In .NET the second one with the same agent changes nothing.
- A host for agents refuses a workflow also when another agent is around it. .NET runs it and says with its readiness that the state is
  not safe.
- It also refuses an agent that has such an agent as a tool or behind a context provider.
- The reason of an internal error is only in the log. Python can send it to the caller in a header.
- A doubled header for the identity is an error with the status 400. The id of a request has at most 256 letters. An id of an answer has
  plain letters only.
- Outside of the service, `FoundryServer::run` takes connections only from its own machine, because the server has no sign-in. Python
  listens on all addresses. `with_address` names another address.
- A panic in a request gives the status 500. A step of the shutdown that fails or hangs does not stop the next steps.
- The routes for snapshots are only there in the service. The state store takes its address and its login one time, when it connects.
- The server sets up no export of telemetry. The program does it with the crate `opentelemetry`.
- An attachment with a host name that is not ASCII is refused, because two names can look the same.

**What the Foundry hosts keep**

- The names in the state store are the ones of Python, so Python and Rust hosts can share a project. .NET has other names: it hashes the
  keys, adds the identity of the agent, and still reads its older names. A .NET host does not find the sessions of this one.
- A stored session that is empty or damaged is an error, as in Python. .NET starts a new session, and the person loses the conversation
  without a word.
- A conversation of a workflow has one last state. .NET keeps an index, and one conversation can have several ends.
- A state of a workflow that another container has changed or deleted during the cleanup is a line for `debug` and no warning.
- `bind_hosted_user` writes the user into a new session and refuses the session for another user later. It comes from .NET. The error has
  no name of a user.

- Only a read is tried again. A repeated write could hide the change of another container.
- Checkpoints have JSON only, so there is no pickle and no list of allowed types.
- The id of a deleted answer is not free again, and a deleted answer leaves its conversation. In Python a new answer with this id in another
  conversation also shows its texts in the old one.
- The memory store has a limit, also for conversations. The file store writes an unusual id as a hash, so an id never names a place in the file system.

**The Responses host in Foundry**

- The last event comes after the save. So a caller that has read "completed" can go on at once. In Python the save can still fail then.
- An answer whose container ended goes on, or fails, at the next request of its user, not when the new container starts: only the request
  says who the user is. There is no checkpoint inside of an answer that the provider makes in the background.
- Before a run for an approval, the host saves that the question has its answer. So after a crash the same answer cannot run the tool
  again.
- A failed consent during the run is a pause too, and not an error. The log has neither the place nor the link of a consent.
- A request in the service without a user stores nothing.
- `response_id` and `agent_reference` of an input item come from the host only. Python keeps the ones of the caller.
- With `HistorySource::Host`, the normal history of an agent in the session is accepted, and the host takes it out of the session.
  Python refuses the agent.
- The events of an answer for a replay have at most 8 MiB, and the host keeps 128 answers.
- Notes that a caller writes into `metadata._internal_metadata` are not read.
- A forced argument in a question is shown as "set by the program". An agent that gives its text only at the end still reaches the caller.

**Workflows in the Responses host**

- Only the workflow and its executors must be new for each request. Agents, clients and tools can be shared.
- A checkpoint that cannot be saved makes the turn fail, because the next turn would start from an old state.
- A turn with options that are more than plain values cannot go on in another container.
- Of two servers with the same conversation, the second one gets `conversation_locked`. A request that finds a conversation without its
  last record waits one second before it blocks the conversation.
- Two open questions with the same content are told apart by their id. Two with the same id make the turn fail.
- The links for a consent are checked inside of a structured output too.
- Damaged notes of the last answer are refused before the turn takes the conversation. In Python the conversation is closed then.
- What the caller saw of a complete round stays in the answer when a later round fails.
- A structured output has the JSON form of the framework.
- A turn that saves its last round while the server ends is complete. In Python it waits for the next request.

**The Responses host in Foundry and .NET**

- `ResponsesHost::offer_toolboxes` comes from .NET. Each answer opens the toolboxes for its own caller and ends the connections when it is ready,
  also after a failure and when the server ends. Two answers for the same call have connections of their own.
  With `ResponsesHost::toolboxes`, as in Python, the agent opens its toolboxes itself and the host only ends the connections.
- The tools of a toolbox are functions of the run, so the caller gets `function_call` and `function_call_output`. .NET makes one
  `mcp_call` of them.
- A toolbox that is down, or whose link for a consent is not safe, is left out, and the log says it. .NET fails the answer for such a link.
  A link that the toolbox allows and the host does not makes the answer fail in both.
- When the service of the model keeps the conversation, it gets the results of the tools before the answer that asks for a consent ends. The
  caller does not see what the model says to them, as in Python. .NET shows it.
- A consent does not stop the other calls of the same answer of the model. They end and keep their results. .NET leaves out the calls
  after it when they run one by one.
- A request in the service without the id of its call gives an answer that failed. .NET refuses the request with the status 501.
- The host gives each session to its hosted user before the run. A session of another user does not exist for the caller. .NET
  answers with the status 403.
- The options and the instructions of a request reach the agent only through the parser of the program (`parse_input`), as in Python.
  .NET passes on some of them.
- When the session of a conversation is lost, the next turn does not see the turns before it, as in Python: only the session knows which of
  them the conversation accepted. .NET gives the model the whole history of the service.
- A connection to a toolbox also listens for messages of the server, as in Python. .NET does not.
- An answer in the background cannot get new input while it works. .NET has steering for it.
- The steps of a workflow have no item. .NET shows each one as `workflow_action`.
- An error in the messages of an agent is left out with a warning, as in Python. .NET makes the answer fail.

**The hosts for the Invocations protocol**

- A host in the service needs its state store. Without one it does not start.
- The session comes only from the address of the request and from the settings of the container. Each other id of a local caller gets a
  session of its own.
- Before a run for an approval, the host saves that the question has its answer. So after a crash the same answer cannot run the tool
  again.
- A turn that nobody reads any more, or that the end of the server stops, still saves its session.
- The caller gets a general text when a session cannot be saved. The log has the reason.
- A panic in an agent or in a workflow is a failure of the turn, as each other error.
- The place `/invocations_ws` for a WebSocket is not there.
- An agent can say everything only at its end, without an update before. A caller of a stream gets this text and the questions too. Python
  ends the stream without them.
- A number that JSON does not have, for example an endless one, is `null` in the output of a workflow. A key of a map that is a whole
  number becomes a text. Python refuses both.
- The error for an output without a JSON form names its type. Python names the place in the value.
- The frames of a workflow never have the state of an open operation at the provider (`_operation_state`), as they never have its token.

**The hosts for the A2A protocol**

- An agent can ask for an approval only in its final answer, without an update before. The task then waits for the person. In Python it is
  completed, and nobody sees the question.
- Each write of a task names the version that the host read. So only one container goes on with a task that waited, and an answer to a
  question counts one time in all of them. In Python two containers can do it at the same time.
- An owner has a store of its own, with JSON inside. A list of tasks says how many are on its page, not how many there are.
- All methods check who asks, also the ones for one task. A task of another person is not found.
- A wish for notifications is refused before the task exists. Python makes the task first.
- A request has at most 10 MiB.
- A task whose container ended in the middle stays in the state "working". A new message in its conversation starts the next task. Python
  can end such a task after a time.
- When the function of the program refuses a request with `InvalidHostedRequest`, the caller reads its text.
- A program can give a store of its own for the tasks. It has no versions, so all messages of a task must then go to the same container.
- A list of small numbers and bytes are the same type for a workflow, so it takes both forms.
- When the first executor has several types of input, the caller gets a general error, and the log says what the program must change.
- A message that does not fit the input of a workflow leaves a failed task in the list, because the A2A library makes the task first.
  The caller still gets the reason as the error of its request.
- A token of the provider never leaves the host, also when the answer of an agent is deep inside of an output. Python shows it there.

**Memory**

- The general memories stay in the prompt when the search with the input fails.
- A memory without a text adds no message.
- The state in the session starts again when the scope changes, so memories of one person never reach another one.
- Work of a run that ends after a deletion, or after a change of the scope, writes nothing into the session. A deletion that ends late does
  not touch the state of the next scope.
- The text of an error of the service is not in the log, because it can repeat what a person wrote.

**Definition of an agent (`to_prompt_agent`)**

- A function is `strict` only when the service can follow its schema exactly.
- A tool that the model finds only by a search, and a tool in a group, stay in the definition.
- A local MCP server is an error, because the service cannot reach it.
- Unknown fields of a definition from the service are kept. A definition can be published and read again, as in .NET.

**Evaluations**

- An unknown short name of an evaluator is an error when the evaluators are built. An unknown `builtin.` name is a warning.
- An empty list of evaluators means the default ones.
- A run that failed, was cancelled or took too long gives results with this status, and no error.
- A score that is missing is `NaN`, and a check without a name is `unknown`. Neither looks like a good result.
- When a page of the results cannot be read, the results have the items so far and an error text.
- A run reads at most 1000 pages of results. When there are more, the results have an error that says it.
- An evaluation without items, without questions or with a pause of zero is an error before something is sent.
- A list of evaluators that the program gives is never extended. .NET adds one for tools.
- A score or a limit without an end passes no check. Python takes an endless score as a good one.
- Whole numbers in the arguments of a call are compared exactly, also large ones.

**Embeddings**

- The models of a project are at the address of its resource and need the login of the project. A program can still use a key with the
  address of the models.
- `extra_parameters` cannot contain `input`.
- Headers are not saved with the settings, because they can hold a secret. Python saves them.
- Pictures go to `CohereEmbeddingClient::foundry()`.

## Durable agents

- An agent that keeps the state of its conversation itself, for example a workflow as an agent, is an error: all conversations would share it.
- An agent that has such an agent as a tool, in a wrapper, behind a context provider or as one of its model clients is an error too.

**The end of a conversation**

- A durable conversation has no time to live, as in Python. In .NET it ends 14 days after its last turn. So a program that wants the same
  sets `with_time_to_live(Duration::from_hours(14 * 24))`; without it each conversation stays in the scheduler for ever, until somebody
  calls `reset` or `delete`.
- The saved answer of a turn has an end, 60 seconds after the turn by default. As in Python the next turn removes it then, so in a
  conversation without a next turn it stays in the state. `with_result_cleanup(true)` removes it at its end, as .NET always does, with the
  same notes in the state. A chain of checks that .NET started goes on without the option.
- A time that an answer stays is never too long: it ends with the year 9999, as in .NET. Python loses the turn then, after the model ran.

**A turn after a restart**

- With a `Journal` a finished step of a turn never runs again. A tool that started and did not finish is not started again: the model
  gets the answer that its result is unknown. Python and .NET start the whole turn again, with all its tools. A tool that can run two
  times without harm says so with its kind.
- The entity does not compare the prepared request of a second delivery with the one of the first delivery. The id of the turn decides.
- A program that uses a journal removes old notes itself, once in an hour and beside a turn.
- The notes about a turn go away when the scheduler gives out the state that has the turn. The note of a turn that runs stays at least as
  long as the right of its worker, also with a shorter `keep`.
- With a journal, a `delete` and the end of the time to live leave a small state: the number of the conversation, and nothing of its
  content. This number is a part of the address of the notes, so a request that comes again after the delete runs as a new one and never
  finds an old answer. No clock decides it. The entity sends itself two signals. `forget_notes` removes the notes of the old conversation,
  and it comes again until the store has done it. `forget_deletion` removes the small state after two times the time of the notes, when no
  new conversation started. Without a journal the state goes at once, as in Python.
- Two workers can come to the end of one turn when a delivery gets lost, and only one answer is saved. The end of a live stream has the
  digest of its answer, and a reader gets only the end of the saved one. A stream can also stop without an end, so a program reads the
  answer after it.
- An item that `Runner` runs keeps its place until its code ends, also when the caller drops the request. `stop` waits for it.
- The live events have a number for each run of a turn. So a reader that comes back after a long time changes to the new run, and a late
  event of an older run does not count.
- `CosmosJournal` (crate `agent-framework-rust-cosmos`, feature `journal`) is the journal for workers on more than one machine. The notes
  about one turn have at most 2 MB there. A turn with more fails with a clear error.
- A turn that is running keeps one thread for its item, because the SDK calls the code of an entity directly. A worker runs 100 items at
  the same time by default, and `Runner` at most 256: with more, no thread is left for the code of the items.
- A turn whose answer has JSON that is nested too deep for the reader (127 levels) ends with a clear error, and the conversation goes on.
  Python saves it.

**The saved state**

- A number that does not fit into 64 bits is a float, and a counter with a decimal point has the precision of a float: Python counts its
  digits. A state with such a counter above 2^53 has another digest here, so its migration is refused.
- The size of a state is the length of its compact JSON in UTF-8.
- The proofs that a turn finished have a limit: 30 days and 1,000 turns, see `with_proof_limit`. In Python and .NET they stay for ever, and
  after some thousand turns they alone are larger than a state can be, so the conversation takes no more turns. The state notes the time
  of the last proof that went. A request from before that time gets the error `RequestTooOld` and does not run. A request without
  `created_at` has no time, so it runs. A proof stays for one hour at least.
- The notes about messages that came with an id have no limit, as in Python. They grow only when a caller sends such messages.
- Retention removes the oldest groups and counts the bytes of each. A call with an open question to a person protects its group.
- The numbers about retention have the names, the units and the meter of Python, and no other switch than the one of the telemetry. An
  operation with an answer always says `returned` and `unknown`: the scheduler saves the state after the answer, and the entity never
  sees that this failed. The hidden messages go at the end of the turn, so the sizes contain the new turn. Python removes them before it.
- There is no setting for the retention of one provider and no common setting for all agents of a worker. Each agent has its own rules.
- `Retention::default()` has no limit. `DurableAgent::new` sets the limit of the scheduler, because a larger state cannot be saved.
- An empty object as the saved state is a new conversation.
- Fields of a message that this version does not know stay in the state, and the details of an error that are not a text are kept as JSON.
- The time of the last eviction never goes back, also when the clock of the worker does.
- Structured details of an error are JSON text for the model.
- A saved list with one content that has no list around it is read as one content. A content with the name `unknown` that another
  program wrote stays closed: its data is there, and nobody reads it as a call or a text.
- A counter below the smallest float, such as `1e-9999`, reads as 0.
- There is one format of a state. Python has a register for formats of other programs, with their own checks and conversions.

**Conversations of an older version**

- `OldTurns` says what is known about the old turns: nothing, a proof, or that a late retry may run again. Python has two options, and
  refuses the mixtures.
- The caller of `Migration::apply` gives the time.
- `requireKnownOutcomes` in the request of the operation `migrate` is only checked to be true or false. It is not possible to go on
  without a proof there.
- An entry of a kind that this version does not know stays in the state, and its content is not checked. An unreadable time of an old
  entry is no time. A client gets `state_read_error` for a state with such an entry, as in Python.
- Old conversations go on at their own address only with `AddressVersion::V2`, so that new ones never get an old address.

**The history**

- During a turn the session of the framework holds the messages, and the state is written at the end. Python replaces the provider of the
  agent by its own one. A program that keeps the messages itself says so with `HistoryMode`, and nothing is exchanged behind its back.
- For a compaction before a run, the program registers its history before the compaction.
- A history of the program under the usual key `in_memory` goes into the conversation of the state.
- The history of the conversation is the first provider, as in version 1.29 of Python. So a compaction after a run sees the turn before
  it, and the turn that just ended comes with the next one.
- When the model fails after a tool ran, the result of the tool is in the session and not yet in the conversation. The next turn sends it
  one time and saves it then. Python writes it when the turn fails.
- An agent that does not know who keeps its conversation, such as a remote one, keeps the id of its service. Python hides the id.
- One turn is one entry for the request and one for the answer, also when the agent called tools in between.
- The reasoning of the model stays as long as a call that belongs to it is open.
- A message with an id that another message has goes to the end of the conversation.
- When the service keeps the conversation, its id is only replaced, never removed. A provider that changes the id does so for good.
- A write-only copy of the conversation in the state also has the turns that the service keeps.

**Messages that a sender gives again**

- A message counts as taken only after a model call that had it ended. After a turn that failed, the ones that no model call had can come
  again. A store of the program cannot say that it took only a part of the messages, so with such a store none of a failed turn counts.
- After a turn that failed, the messages in the conversation of the service count as taken. When middleware failed so early that the next
  turn goes on from an older answer, the ones after that answer can come again. Python counts them all, and the model never sees them.
- The name of a message does not count `hosted: false` of a call, because older senders do not write the field. A newer version of Python
  writes it, so it gives such a message another name.

**The caller**

- An agent of `DurableClient` can stream. Python refuses it. With the same `LiveChannel` in the worker and in the client, the parts come
  while the agent writes them; without one, the answer comes in one part at the end. After a gap or a restart of the turn the stream has no
  more parts, and its final answer is whole. Python has only a callback in the worker, which is `TurnListener` here.
- `RunHandle::updates` reads the live text with a cursor, so a reader can come back after a break.
- `RunHandle::stop` stops a turn on its worker through the channel, also before the turn starts. The answer has an error with the code
  `Cancelled`, and the results of finished tools stay in the conversation. Python and .NET cannot stop a turn.
- A plain `Session` gets the address of its durable conversation, so the next run goes on with it. Python takes a new conversation for each
  run without a durable session. A session of another agent is an error, as in .NET.
- A picture, a file or a decision about a call travels to the agent with the request. Python takes only the text.
- Tools, middleware, limits, a compaction and late messages belong to the worker. A caller that gives one of them gets an error, because it
  would have no effect. When tools are switched off, the choice for the model is `none`, and a call of the model is refused.
- The caller looks after 50 ms, then less often up to every 3 s, for at most 30 s. .NET has the same steps, and Python the same limit.
- The format of an answer travels as a JSON schema. A name of a Python class there is an error. The entity reads the value from the text
  of the model, and the caller gets the JSON value and reads it into its own type.
- An answer with an open question to a person is never a wrong form.
- An unreadable time of an answer gives no time.
- `EnableToolNames` of .NET is not there.
- The names of entities have small letters, because the scheduler makes them small. An agent `Writer` is the entity `dafx-writer`.

**Decisions of a person in an orchestration**

- The id of an open request has the id of its turn, `turn/content`. So a late decision cannot answer the question of another turn.
- `register_decided_runs` gives a worker a run with decisions that is ready to use, and `RemoteAgent::start_decided` starts it. The program
  that starts it can stop: another one finds the run again, sends the decision or a cancel, and reads the end. Python and .NET leave this
  orchestration to the program. After 50 turns the run goes on in a new instance, so its history has a limit.
- In the JSON of a decision, a `null` is a value: as `answer` it answers a question, and as `arguments` it says that the person saw a call
  without arguments. A program that has no value leaves the field out.
- `ask_all` asks several agents at the same time and waits for all of them, as `when_all` of Python does. There is no `when_any` for agents.

**Workflows**

- A value travels as JSON with the name of its type. Nothing is pickled, no name of a class is loaded, and histories or results that a
  Python program wrote are not read. A number that JSON cannot hold (`NaN`, infinity) is refused before it is saved.
- An executor can run twice for one message, when a worker stops in the middle. The conditions and selections of edges run again at each
  replay, so they must always give the same result and must not wait.
- The program gives a function that builds the workflow, and each step gets a new one. A step refuses a workflow that another step had,
  because an executor can keep values of another person. Python shares one workflow between all runs of a worker.
- All names of a workflow are checked before the first one goes to the worker. One inner workflow can stand at several places. Two
  different ones with the same name are an error, also when their graphs are equal, as in Python: the scheduler finds the code by the
  name. A function that builds a workflow makes a different one each time. So when two outer workflows on one worker have the same one
  inside, the second one says it with `DurableWorkflow::sharing`. In Python both have the same object.
- `WorkflowClient` always has the name of its workflow, and refuses a wrong name when it is made. In Python the name can be missing, or
  each call can give another one. An unknown run is an error for `outputs` and `stream`.
- The rules for the id of a run count for each scheduler. Python checks them only for the Durable Task Scheduler.
- The scheduler takes only events with a short and plain name. The answer to a request with another id, for example with a `/`, a space
  or more than 100 characters, goes under a name made from the hash of the id. Python sends the id itself, and the scheduler refuses it.
- Two requests with the same id in one run get different ids: the second one ends with `#2`. The events, the status and `requests` all show
  the id that `answer` needs.
- The id `sub~0~approve` always means the request `approve` of the first run inside of the executor `sub`. A client sees an own request
  whose id has a `~` with a double one, `sub~~0~~approve`. An id that begins with `dafxrq_v1_`, or that has more than 100 bytes, becomes a
  hash. `WorkflowPlace::request_id` and `names::public_request_id` give this form. In Python the own request and the one of the child have
  the same id. No published version had other ids. A run of an older development version that waits for a request with such an id cannot
  take the answer any more: end it and start it again. All other runs go on.
- The status has the open requests as a list, and events without the data of an executor. It has at most 512 KiB; older events go away, and
  a reader that missed some gets a warning with their number. The outputs of the run are always complete.
- The status is `running` as long as a step works, also when a question is open, and `waiting_for_human_input` after that.
- An input that the first executor cannot take fails the run. A result of an inner workflow in a wrong form does, too.
- An executor can read and write the shared state. It cannot save, drop, clear or replace the whole state, because the run does this after
  each round. A value that it reads is a copy.
- When an outer run fails, its waiting inner runs stay open until `terminate`.
- An open question for a permission and the result of a tool without its call never go to a model.
- There is no store for large values. The limit of the scheduler counts for each message, result and state.

**Private data**

- An error of an address, a state or an answer does not show its value. The log has the kind of an error and the id of the turn, never the
  text.
- The code of a failed turn is the kind of the error in Rust, for example `ChatClient`, not the name of a Python class.

**Workflows in the scheduler**

- `WorkflowClient::launch` and `attach` give a `WorkflowHandle`, as in .NET. `watch` shows the events, each open request one time, also of
  inner workflows, and at last the outputs or the error. Python has only the events.
- The result of a run has its outputs and not all its events, as in Python. The status keeps the last events. When a reader comes too late,
  it gets a warning with the number of lost events. .NET keeps all events in the result.
- Open requests count in the 512 KiB of the status, so events make room for them. In Python they come on top. When the requests alone are
  too large, the largest ones have `CutData` in the place of their question: its type, its size and the first 200 characters of a text.
  The run still has the whole question and takes the answer. The status shows how many requests or inner runs have no room at all, and
  they come back when others are done. `DurableWorkflow::with_status_limit` sets another limit.
- An unknown instance is an error of the stream. .NET gives an empty stream, and Python waits.
- `Context::halt` ends a durable run after its round, as in .NET, also from an inner workflow. The outputs of the round count, and an open
  request closes. An inner run that still works goes on alone, because an orchestration cannot stop another one.
- A selection that names a target two times gives it the message one time, as in a run in memory. The durable package of Python sends it two
  times, and the core of Python does not.
- The result of a step has one form. Another one, for example a plain text, is an error of the run. .NET takes it as the text of the step.

## Agents and workflows from YAML

**What a definition can reach**

- A definition names a client, an agent, a tool, a file or a value of the environment. It gets only what the program registered or allowed
  under this name. Nothing falls back to the whole environment of the process.
- `file:` of an agent works with a text of the program (`agent_file`), or with a folder that the program allows (`agent_folder`). A path
  or a link that leaves the folder is an error. Python reads each path relative to the workflow file.
- The program names the servers for HTTP and MCP actions (`to`), or allows all of them by name (`to_any_server`). Python reaches each
  server that a definition names. The addresses of redirects count, too: the own HTTP client follows none, and an MCP server can only
  redirect to itself.
- The headers `Host`, `Transfer-Encoding` and a wrong `Content-Length` of a definition are refused. An address that a parser would have
  to repair is refused.
- A document has at most 4 MiB, 64 levels and 100,000 values, a workflow 32 levels and 10,000 actions, a formula 10,000 characters and a limit of work.
  A key that comes twice in YAML is an error. `12:30` stays a text.

**Agents**

- A provider that the program did not register is an error, also when there is a default client. A model without a provider goes to the
  default client with its name.
- An unknown field gives a warning. In Python it is an error of the class.
- A connection with a key or an address that no registered provider reads is an error. An anonymous connection to an MCP server needs an
  address.
- `specify` for the approval of tools works from YAML. Numbers and booleans can be formulas.
- A tool of the definition without `bindings` finds the function of the program by its own name. It keeps the description and the schema of
  the program when the definition gives none.
- `strict` of an output schema is not in the JSON schema of the model, and `examples` only when there are some.
- `template` and `additionalInstructions` have no effect and give a warning.

**Formulas**

- There is no engine of Microsoft for Rust. This one has the syntax of PowerFx and the functions that the engine of Microsoft has in Python
  and .NET, with a few exceptions. `Trace` and `Refresh` are not there: the engine of Microsoft refuses them in a formula, too. `AsType` is
  not there: it needs a table of a connected data source. `RGBA`, `ColorValue`, `ColorFade` and `Color` are not there: a color cannot leave
  a formula in Python, and no action takes one. An unknown function is an error with its name and its place, never a wrong value.
- A name that nobody set is blank, also in the middle of a formula.
- The result of a formula with a date is a text in the form of ISO 8601: `2024-01-05`, `2024-01-05T14:30:00` or `14:30:00`. Python gives a
  `datetime`. Each function, operator and format also takes such a text as the date, so a formula after a restart gives the same value.
- `Now()` and `Today()` use the clock and the time zone of the machine, as in Python. A program sets another one with `formula_clock`.
- `DateDiff` counts the days of the calendar. The engine of Microsoft counts one day less when the clocks go forward between the dates:
  from 31 March to 1 April 2024 it gives 0 in Berlin.
- Formats, names of months and signs of numbers are the ones of .NET for English, German, French, Italian, Spanish, Portuguese and Dutch.
  Another language is an error. Microsoft writes English then. Before `AM` and `PM` there is a normal space.
- A text that is no time, such as `TimeValue("25:00")`, is an error. The engine of Microsoft makes `01:00` of it.
- `Rand`, `RandBetween`, `Shuffle` and `GUID` get their numbers from the state of the run. A step that runs again after a restart chooses the
  same values, and `formula_random` sets the source for a test. In Python and .NET each evaluation chooses again.
- The kinds of values are known only when a formula runs, because the state comes from data. So `Column` and `ColumnNames` read each record,
  `Patch` can change the kind of a field, a column can miss in some rows, and the name of a column can also be a text: `"age"`. A column that
  is in no row is an error. Only `Search` finds nothing then if the name is a text, as in Python.
- `ErrorKind.Div0` is the number 13, and `Text(ErrorKind.Div0)` is `13`. `FirstError.Message` has the text of this crate for its own errors.
  `Source`, `Observed` and `Details` are blank.
- The error of a run shows the text of `Error("No stock")`, because the author wrote it. For `Error(Local.answer)` it says only that the
  formula made the error, because the value can be private. The formula itself reads the whole text with `FirstError.Message`.
- An error in one row of `ForAll` is the error of the whole function. The engine of Microsoft keeps it in the row.
- A character counts as one, also an emoji. .NET counts two for it.
- The new values of a table and a record count for the limit of work of a formula, so a formula cannot fill the memory.
- `crates/declarative/tests/own/powerfx/` has about 2,400 formulas with the value of the engine of Microsoft, and the ones that differ.
- Numbers have 28 digits and are exact: `0.1 + 0.2` is `0.3`. They stay exact in a checkpoint.
- The message functions give records with `role` and `text`.
- A formula that cannot be read gives a warning at the build, and an error when an action gets there, as in Python.
- The program sets the most characters and levels of a formula with `formula_limits`, as in .NET. A path in a text, `{Local.name}`, counts
  too. Python has no such option. There are never more than 64 levels, and a chain such as `1 + 1 + 1` has one level: .NET
  refuses more than 500 parts.
- A field of a text (`=Local.Text.Field`) is an error.
- A formula with `: ` in it needs quotation marks in YAML, as in Python. .NET takes it without them.
- Calls of functions in a text are formulas: `{Upper(Local.name)}`. Python leaves them as they are. `{1 + 1}` stays a text.
- A list, a record or a boolean in a text is JSON. Python writes its own notation.

**Workflows**

- An unknown kind of action, a value type or an operation that does not exist, and a missing name, target, variable or index are errors
  of the build, with the id of the action. Python finds some of them only when the action runs.
- An action that nothing reaches is left out with a warning.
- A branch without actions goes on after the condition. In Python the workflow stops there.
- `Goto` can go to `If`, `ConditionGroup` and `Foreach`, too.
- `Foreach` over a text or a record gives one item.
- `SendActivity` also sends `0` and `false`.
- `disabled: true` skips an action. `ClearAllVariables` clears the scope that it names. The checks, `skipQuestionMode` and `autoSend` of a
  question work. `requireApproval` can be a formula. Python ignores these fields.
- The forms of .NET work: `EditTable` with `changeType`, `EditTableV2`, records as value types, `Topic` for `Local`, kinds in any case,
  `CancelWorkflow`, messages with typed parts, `conversationId` of a function.
- `agent.version` has no effect and gives a warning.
- An answer with an error content fails the action. Python goes on with an empty text.
- When a tool of an agent waits for a person, the workflow asks the outside. Python drops the question. Each `InvokeAzureAgent` runs its
  agent in a new session. While the question is open, the saved run has this session with the record of the question, so the approved tool
  runs one time, also after a restart.
- A tool that the host runs, for example a browser, asks the outside for the result.
- Function results and messages of an external answer reach the agent, without messages that have the role `system` or `developer`. Python
  passes on only the text.
- The state does not get the field `Agent.error`: the run fails with the error.
- A message that an action cannot read is an error. .NET leaves it out.
- The order of the fields of a record in the state is sorted after a restart.

**Warning: a workflow as an agent**

- The variables stay between the runs of one workflow, as in Python, and all sessions see them. Make one workflow for each conversation.
  .NET keeps the variables of each session apart.

**HTTP and MCP actions**

- Errors and `Debug` show an address without its password and without the values of its query.
- The error of a request says the status and never the body. .NET shows a part of the body.
- The shorter time of the client and of the action counts.
- When the headers of an MCP call changed since the question, the workflow asks the person again. .NET uses the headers of the question.
- `tools/list` gives the name, the description and both schemas of a tool. .NET also gives annotations.
- One limit counts for a body and for an event of an MCP server, 16 MiB without a setting. .NET has 4 MiB for an event.
- A dropped call ends its MCP session in the background.
- The error of a tool of the program has no name of a class in front. The log has only the names of the action and of the tool.

## Azure Functions

**The app**

- The program is a custom handler: the Functions host starts it and sends it each trigger. `write_functions` writes the `function.json`
  files before a deployment, and `host_json` makes a `host.json`. This one lets the scheduler send only the work that the app can do.
- A body of an unknown length does not arrive, because the host does not give it to a custom handler. The answer is
  "Message is required".
- When the host sends work of the scheduler without its history or state, the app asks for all of it. It never starts a conversation
  again from nothing.
- A program that stops gives its unfinished work back to the scheduler.
- An answer of an entity that nobody can read ends the call with an error.
- There is no mode for the deployment. `address_version` says which addresses new conversations get. The app goes on with the
  conversations of an older program when its agents have `with_old_sessions` or `with_old_proofs`.
- A name of an agent with a sign that has a meaning in a route or an address is an error. So are two functions that differ only in
  their case or in signs that the host does not know.

**A request to an agent**

- When the time of the caller is over, the status is 202 and not 500. The agent is still at work, and a caller that sends the request
  again would make it work twice.
- A caller can give a `correlationId`. With the same one in the same conversation it gets the first answer, and the agent does not
  run again.
- The only role of a caller is `user`. Another one is an error with the status 400.
- An id of a conversation has at most 256 characters and no control characters. A body is at most 1 MiB, else the status is 413. The
  program can change this limit.
- An error about two different ids names the places and not the ids.
- When the scheduler cannot be reached the status is 503, without the text of the error.
- A blank message in JSON is refused, as a blank text is.
- `agentResponse` is also there for answers of older states.
- An answer as plain text has the header `x-ms-correlation-id`. When the agent is still at work, the caller needs this id to ask for the
  answer. Python gives it only in JSON.
- An entity without a saved text has no answer yet. In Python this is an error.

**Whose conversation**

- `AppSettings::owner` reads who the caller is from the headers of the sign-in, over HTTP and for tools. A conversation then belongs
  to its caller, and the same id of another person is another conversation. In Python each caller with the key of the function can go
  on with each conversation whose id it knows. Without the setting it is the same here.

**Addresses and logs**

- Names and ids have an escape for each sign that has another meaning in an address.
- `host.json` can start with the mark that some editors write.
- The key of the function and the admin key are never in a log, an error or a `Debug` text.

**MCP**

- When the time is over, the error says that the agent is still at work.

**Workflows**

- `add_workflow` takes a function that builds the workflow, and the app calls it before each step. The routes are the ones of Python:
  `workflow/{name}/run`, `workflow/{name}/status/{instanceId}` and `workflow/{name}/respond/{instanceId}/{requestId}`.
- With `AppSettings::owner` a run belongs to the caller that started it. Every other caller gets the status 404, for the status and for
  an answer, as for a run that does not exist. The id of a run then has a mark of its caller at its end, so two callers can use the same
  `runId`. When another person must decide, write a route of your own with `AppHandler::workflow_client`. In Python each caller with
  the key of the function sees and answers each run whose id it knows.
- The same `runId` a second time gives the status 409 and starts nothing. A `runId` cannot start with `dafxsw_`: a workflow inside of
  another one has such an id. It cannot be `.` or `..`, because a client takes these parts out of an address.
- The input is JSON or a text. A text like `NaN` or `{"a": Infinity}` is refused, as in Python.
- An answer to a question that the run did not ask yet waits for the question, as in Python. .NET refuses it. An answer
  after the end has the status 409, as in Python. .NET has 400.
- An answer to an id in the form of a random one has the status 404 until its question is open. In Python such an answer can take the
  place of the answer of an agent, because the host tells the run both in the same way.
- The status and the answer to a question are always JSON. Only the start gives a text to a caller that wants one.
- A status shows no events, because the host ends a run whose status has more than 16 KiB in UTF-16. When the open questions are larger,
  the status keeps their ids and cuts their data (`CutData`), so a caller can still answer. In Python the run fails. An approval in the
  status says which arguments the program sets, and does not show what the model wrote there.
- `host_json` has `"versionMatchStrategy": "None"`. Without it the host never gives the app a run that has a version.
- The agents of a workflow have no route and no tool, and `health` does not name them. `AppSettings::workflow_agents` and
  `WorkflowOptions::configure` have their durable settings.
- A workflow is a tool of the MCP server only with `WorkflowOptions::mcp_tool`. When the time is over, for example because a person must
  decide, the tool says that the run goes on, with its id.
- An app can have more than one version of a workflow, and new runs have the last one. An app with new addresses goes on with the runs of
  an older program with `WorkflowOptions::old_runs`.
- An agent, a workflow and a step cannot have the same name for the host, for example an agent and a workflow `orders`. This is an error
  when the app starts, and the app stays as it was.
- A wrong answer for an agent takes no step of its own (`dafx__hitl-...`): the run itself looks at it.
