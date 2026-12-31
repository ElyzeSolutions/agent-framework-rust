# Differences from Microsoft Agent Framework for Python

This file lists what this version does in another way on purpose.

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

## Mem0

- `Mem0Client` writes the requests itself, so the library of Mem0 is not necessary. It does not send the usage data that the library
  sends, and it does not call the service when it is built.
- A scope can also have the id of a conversation (`run_id`).
- An id that is empty or has only spaces counts as missing. In Python it goes to the service.
- A memory without a text is left out of the prompt.
- An error and a log line have no text of a person. `Mem0Provider::with_log_text` shows it.
- `Mem0Provider::skip_failed_storage` lets a run go on when the service does not store the messages. Without it the caller gets the
  error, as in Python.
