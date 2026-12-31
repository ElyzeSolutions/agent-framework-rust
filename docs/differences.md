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

## MCP servers

**Connections and persons**

- Each person has a connection and lists of their own, so persons do not wait for each other. Python has one connection and makes it new
  when the person changes.
- A call whose connection ended while it was open is not repeated: the server can have done the work already, for example a payment.
  Python repeats it. A request that never went out is repeated one time, as in Python.
- A redirect to another origin is an error. Python follows it without the headers of the person.
- An ended sign-in is `McpError::SignInNeeded` in the causes of the error. A run without a sign-in sends nothing.
- `ServerCommand::inherit_environment` gives a child process all variables of the program. Without it, the process gets only the usual
  ones, as in Python.
- The values of the headers are taken out of the log lines of a server, and a line has a limit.

**Lists and results**

- An answer of a server has a limit of 16 MiB, and all pages of a list together have the same one.
- `max_result_chars` limits the text for the model of a result, a prompt and an error.
- The complete result for the program is a property of the function result, not a mark on its contents. After a pause for an approval, its
  limit for the run starts new. In Python the used part is stored in the session.
- A wrong setting is an error when the server is built, not at the first use.
- An image that goes back to a server in an answer of the model is Base64, as the protocol says. Python sends the `data:` address.
- A server that asks a person to fill a form gets the answer "decline".

**Skills of a server**

- `McpSkillsSource` reads the skills index, as Python. `McpSkillCatalog` uses the list of the protocol, as .NET. The program chooses one.
- The cache of a catalog is shared, but each file is read with the sign-in of the run that found the skill.
- An answer that does not say who may see it counts as private when persons sign in. In .NET it is public.
- A ZIP file can use only the methods "stored" and "deflated".
- Numbers in the metadata of a skill have 64 bits. .NET keeps each digit.
- The settings of a server for the skills extension must be a JSON object. .NET also takes other values.
- `ChatAgent::open` does not connect a server with credentials. Only a run says who asks, so the first run of each person connects.
  `ChatAgent::tools` does not show the tools of such a server.

**Only in this version**

- `McpToolset` gives an agent the tools of many servers. One that is down, slow or without a sign-in does not stop the others.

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

## Anthropic client

**Contents and answers**

- A block of an unknown type stays in its place as an unknown content, and the next request sends it back. Python leaves it out.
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
- When there are more than four marks for the prompt cache, the last cache points of the messages count.
- When a tool is hidden until the model searches for it, the client adds the search of the service.
- Options that the service does not have give a warning.
- Without credentials for Amazon or Google, the first request fails. The client does not start the login of another program.

## Agent, session and stream

`versus` compares each of these points with Python. `versus/rust/rules.toml` names the scenarios.

**Answers and updates**

- An answer and its updates always name their agent, as in .NET. Python names it only in a few cases.
- A run always has an answer. When middleware ends the run without one, the answer is empty. Python gives `None`.
- Each update says which part of the answer it belongs to, and names the model that wrote it. A token to continue a stream also has the
  number of the last event, so a reader can go on after a broken connection.
- The last update with the record of the tools has the schema that the program wrote. In Python the client changes that schema.
- When the loop writes the text at its limit, the finish reason is `tool_calls` in both modes. In Python a stream says `stop`.
- An update without properties, an answer without token counts and a session entry without data write no empty object.
- The list of the tools of a remote server stays in the answer, in the history and in the next request. Python leaves it out.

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
- When no tool had started, the session has nothing of this run, also not the question. A program that wants to keep the half text has to
  save it itself.
- What a failed run left goes to the service as history does: without the item ids of the older answer.

**History**

- The history has each message as it was when it was saved. Python keeps the same object in memory, so a later change also changes the
  history: the text of agent middleware, the name of the author, or an approval request. With a store outside of the process, Python
  does not have these changes either.
- A message that the person writes during a run is in the answer and in the history, at the place where the model got it. Python shows the
  answer to a question that is not in the history.
- The counters of a run wait in the session also when a batch has an approval and a call of the host. Python loses them.

**Compaction**

- The answer and the history have only what the model and the tools said. The marks, the ids and the short texts of compaction stay inside
  of the framework. In Python they are visible without a stream, but not with one.
- A summary replaces its messages for good. In Python they come back when the summary also has the message of the person, and the next
  summary costs one more request.
- `ContextWindowCompactionStrategy` also counts the instructions and the tools of a request. Python counts only the messages, so the request
  can be larger than the window.
