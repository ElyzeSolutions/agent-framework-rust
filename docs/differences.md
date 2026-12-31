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

## Vector stores in SQL databases

**All stores**

- A number of a filter is compared exactly. A column of whole numbers can be asked for `> 2.5`, and a float for a big integer. Python
  rounds the number or gives an error.
- When a call has a record two times, the last one is written, and the key comes back two times. Python writes both.
- The records of a call are written in the order of their keys. So two calls with the same records do not wait for each other forever.
- Records with the same distance or the same place in an order come in the order of their keys.
- An error has the number of the server, and its text only when it cannot quote a record.
- A caller that stops closes its connection, and the server takes the open changes back.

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
- When a caller stops in the middle of a write, nothing of the write stays. Python finishes it.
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
