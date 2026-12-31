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

## Names and marks for the services

- The framework calls itself `agent-framework-rust` with its version. The list of features and their numbers are the ones of Python.
- A name of a host that is not a normal part of a header is refused with a warning. Python writes it.
- The mark of the memory in files is missing, because the list of Python has no number for it.
