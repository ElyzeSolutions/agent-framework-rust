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

## Approvals of the harness

- The first answer to a request counts. "Always" makes a rule only together with this answer.
- An answer for a request that still waits in the queue, and that the caller did not see, has no effect. Python uses it, and also makes the
  rule of an "always".
- The scope "always" of an approval comes only from the caller. When the service of the model writes it into its request, it is removed.
  In Python a plain yes copies it, and then it is a yes for all later calls.
- A call that runs at the provider never matches a rule for a tool of the program, also when the provider does not name its server.
- Two requests with one id are an error before the caller sees one of them.
- A request goes out of the queue only when the caller gets it. When a run stops before it used the answers, they stay in the session.
- A second run of a session that has an active run is an error. It cannot take the answers of the first one.
- The tokens of the answer are the ones of all automatic runs, also when the run is not streamed. Python gives only the last ones.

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
