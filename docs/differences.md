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

## Gemini client

- An option that Gemini does not have is an error of the client with the name of the option, for example `user` or `logit_bias`. In Python
  the error comes from the library of Google.
- An answer that Google cuts and that the client continues is joined without a space. Python can put a space into a word.
- Images and files in an answer become contents of the framework. Python drops them.
- The result of a tool that a program sends again goes as an object, as Google asks for it. Python sends a JSON text.
- Calls and results without a name or an id belong together in their order.
- A schema in `response_schema` that repeats itself without end, or that has more than 10,000 parts, is an error.
- The sign-in at Google Cloud is a part of the crate. It knows a service account, the login of a person and the metadata server. For
  each other kind it says so, and a program gives its own `BearerToken`.
- `{"type": "text"}` as a response format asks for a text. Python asks for JSON.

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
- A call without an id gets one. In Python two such calls have the same empty id, and also the same result.
- An answer of the model with only a thought does not go back, because Mistral refuses a message without a text and without a call.
- An error for a wrong field names the field, and not the value, because it can be a word of a person.
- An error inside of a stream ends the call with this error. Python says that the answer has a wrong form.
- `{"type": "text"}` as a response format asks for a text. Python sends it as a schema.
