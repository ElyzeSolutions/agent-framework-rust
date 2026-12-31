# Versus

Versus compares this framework with Microsoft Agent Framework for Python on the wire. It looks from the outside: what goes to
the model, what the tools get, what the caller sees and what is stored.

```text
scenario ──> runner (Python or Rust) ──HTTP──> model server with scripted answers
                 │                                   │
                 └── updates, answer, tools,         └── requests
                     error, session                         │
                          └────────── outcome ──────────────┘
                                         │ normalize
                                         └── compare with expected/
```

- A **scenario** describes an agent, its tools, the answers of a scripted model and the turns of a conversation.
- The **model server** speaks the OpenAI Responses API, with and without a stream. It plays the script and records each request.
- The Rust **runner** in `rust/` uses the real `ChatAgent` and the real OpenAI client of this repository. At a restart it writes the
  session and the open requests as text, and builds a new agent, client and tools from the text.
- The Python **runner** uses the released packages with their real OpenAI client. `python/uv.lock` fixes all versions.
- `expected/` has the saved results of Python. Nobody writes them by hand.
- [python-surprises.md](python-surprises.md) lists results that look strange.

The area folders in `scenarios/` are `basics`, `recorded`, `history`, `approvals`, `call_ids`, `middleware`, `errors`, `stop`,
`steering`, `limits`, `compaction` and `telemetry`.

[clients](clients/README.md) is another check: the official Python clients talk to the servers of this framework.
[real-servers.sh](real-servers.sh) runs the ignored tests against real databases and emulators: [Tests](../docs/development.md#tests).

## Run it

Run the commands in the root of the repository. `record` needs [uv](https://docs.astral.sh/uv/). `cargo test` does not need Python.

```bash
cargo run -p versus -- record approvals/            # run Python and save the results
cargo run -p versus -- record --check               # run Python and compare with the saved results
cargo run -p versus -- compare history/ -- PROGRAM  # run another runner and compare
cargo run -p versus -- serve basics/one_tool        # only start the model server
```

```bash
cargo test -p versus-rust                           # compare this framework with the saved results
cargo run -p versus-rust -- check approvals/        # the same for some scenarios, with a table
cargo run -p versus-rust -- accept approvals/       # save the differences of today as the known ones
```

The filter is a part of the name `<area>/<name>`. Without it all scenarios run. The exit code of `versus` is 0 when all is good, 1 when a
result is different and 2 when the tool itself cannot work or when no scenario has the filter in its name.

`record` plays each scenario in two Python processes and does not save a result that changes from run to run. It does not save a
result either when the framework sends more or fewer requests than the script has, or when `must_fail` is wrong. It also checks
each event and each body that the model server generates with the types of the OpenAI client.

The types accept more than the service sends. So `cargo test` compares the generated events with the recorded streams in
`recorded/`: reasoning, text, citations, web search, code interpreter and remote tools. There is no recording of a function call,
a file search, a refusal or an image. A recorded answer (`raw`) is not checked with the types, because it is older than the
client: the types now require more fields.

A difference is one line with its place:

```text
basics/one_tool
  whole.turns[0].requests[1].body.input[2].call_id: expected "call_1_0", got "call_other"
```

## The known differences

`cargo test` plays each scenario with this framework and fails for each difference that nobody explained. There are two places:

- `rust/rules.toml` has the reasons. A `[[rule]]` is a wanted difference at one place that many scenarios have, such as the name of the
  agent in each update. A `[[scenario]]` is a scenario that is not the same. Its `group` is `wanted`, `defect` or `missing`.
- `rust/differences/<area>/<name>.txt` has the exact differences of such a scenario, one in each line. A long value is cut there and has
  a checksum.

The test also fails when a known difference goes away, when a rule explains nothing, and when a missing feature is there. So the files
always show the truth of today.

When the test fails after a change:

1. Find the cause. Is it a mistake? Correct it.
2. Is it wanted? Write the reason into `docs/differences.md`, and add the scenario to `rules.toml` when it is not there.
3. Run `accept` with the name of the scenario, and read the change of its file line by line before you commit it. `accept` does not ask
   whether a difference is good.

In `rules.toml` a `*` in `paths` stands for one name or one number, and in `scenarios` for any letters. `python` and `rust` are JSON, a
JSON text with `*`, or one of `nothing`, `a number`, `an object`, `an object with {...}`, `names` and `sorted names`.

## Time and memory

```bash
cargo run --release -p versus-rust -- speed python            # Python and this framework, needs uv
cargo run --release -p versus-rust -- speed python "2,000"    # only the lines with this text
cargo run --release -p versus-rust -- speed growth            # how the time of a run grows with the length
```

Each framework does the same work in a process of its own, with its normal OpenAI client. The model server is in the process that
measures. It answers at once, and it is not the server of the scenarios: it records nothing.

- **Processor time** is the time of all threads of the framework for one run, with its HTTP client. The model server is not in it.
- **Time** is the time of one run, less the time that the server needs to make its answers.
- **First text** is the time from the start of the run to the first text, less the time of the server.
- **Most memory** is the most memory of the process at one time. Only Linux (`VmHWM`) and macOS (`getrusage`) say it.
- Runs to warm up do not count. Each work is done three times in turns, and the one with the lowest processor time counts.

`rust/src/speed/plan.rs` has all plans, and both runners read the same plan. The measurement fails when the two frameworks send a
different number of requests. Use a quiet machine.

## The scenario format

A scenario is one JSON file in `scenarios/<area>/<name>.json`. This one is
`approvals/text_and_two_calls_over_a_restart`:

```json
{
  "why": "Hard case a. The answer has text and two parallel calls, and one needs approval. Another process continues with the decision, and then the other call runs too.",
  "agent": {
    "history": "memory",
    "tools": [
      {
        "name": "get_weather",
        "description": "Gets the weather of a city.",
        "parameters": {"type": "object", "properties": {"city": {"type": "string"}}, "required": ["city"]},
        "result": {"value": "Sunny, 21 degrees"}
      },
      {
        "name": "delete_file",
        "description": "Deletes a file.",
        "parameters": {"type": "object", "properties": {"path": {"type": "string"}}, "required": ["path"]},
        "approval": "always_require",
        "result": {"value": "Deleted"}
      }
    ]
  },
  "turns": [
    {
      "input": "Weather in Bern, and delete old.txt.",
      "model": [
        {
          "items": [
            {"text": ["I do ", "both."]},
            {"call": {"name": "get_weather", "arguments": {"city": "Bern"}}},
            {"call": {"name": "delete_file", "arguments": {"path": "old.txt"}}}
          ]
        }
      ]
    },
    {
      "restart": true,
      "approvals": [{"request": 0, "decision": "approve"}],
      "model": [{"items": [{"text": "Sunny, and the file is gone."}]}]
    },
    {"input": "Thanks.", "model": [{"items": [{"text": "Bye."}]}]}
  ]
}
```

`cargo test` checks all files. Unknown fields are an error. The types in `src/scenario.rs` and `src/answer.rs` describe every
field, and this is the overview.

### Scenario

| Field | Meaning |
| --- | --- |
| `why` | What the scenario proves. |
| `modes` | `whole` (one answer) and `stream` (live updates). The default is both. |
| `telemetry` | Also compare what the framework gives to `OpenTelemetry`: `facts` with the switch for private data off, or `private_data` with the switch on. |
| `agent` | The agent. The default is an agent without tools and without a session. |
| `workflow` | A `name` and `agents` that work one after the other. The caller uses it as an agent, in place of `agent`. |
| `turns` | The turns. Each turn is one run of the agent. |

### Agent

| Field | Meaning |
| --- | --- |
| `name`, `instructions` | As in the framework. |
| `options` | Options of each model request, for example `temperature`, `tool_choice`, `reasoning` or `response_format`. |
| `tools` | The tools, see below. |
| `mcp` | MCP servers with a `name` and `tools` (`name`, `description`, `parameters`, and a `result` or an `error` as text). The model server plays them at `/mcp/<name>`. |
| `function_invocation` | Settings of the loop, for example `max_iterations`. |
| `history` | `none`: no session. `memory`: a session with its messages in memory, and `store` = false. `service`: a session, and `store` = true. |
| `history_settings` | Settings of the history in memory, for example `skip_excluded`. |
| `history_after_each_model_call` | Save the history after each model call and not at the end of a run. |
| `compaction` | A strategy before each model call: `truncation`, `sliding_window`, `selective_tool_call`, `tool_result`, `summarization`, `token_budget`, `context_window` or `agent_triggered`, with its settings. The request for a summary takes the next answer of the script. |
| `stored_history_compaction` | Strategies for the stored history, `before` and `after` a run. |
| `standing_approvals` | The middleware for standing approvals. `auto_approve` names tools that run without a question. |
| `message_injection` | The middleware that puts queued messages into a run. |
| `middleware` | Named middlewares, from the outside to the inside: `repair_arguments`, `terminate`, `fail`, `replace_result`, `answer_for_tool`, `add_to_each_request`, `upper_case_text`, `upper_case_answer`, `answer_for_agent`, `terminate_agent`. `fail` can wait with `delay_ms`, so that the other calls of a batch have a known state. |
| `context` | Named context providers: `instructions`, `messages`, `tools`. |

### Tool

| Field | Meaning |
| --- | --- |
| `name`, `description`, `parameters` | As in the framework. `parameters` is a JSON schema. |
| `result` | What the tool does: `value` (any JSON), `contents` (contents in the JSON form of the framework) or `error` (a text). With `delay_ms` it waits first. With `steer` it also puts a user message into the queue of the session. |
| `agent` | The tool gives its work to this agent. Its requests use the next answers of the script. |
| `results` | One result for each call. The last one is repeated. |
| `approval` | `always_require` or `never_require`. |
| `max_invocations`, `max_invocation_exceptions` | Limits of the tool. |
| `host_answers` | The tool is a declaration only, and the host sends the result. |
| `hidden` | The tool is in `additional_tools`, so the model does not see it. |

### Turn

| Field | Meaning |
| --- | --- |
| `input` | A text, or a list of messages with `role` and `text` or `contents`. |
| `options` | Options for this run. |
| `mode` | Another mode for this turn. |
| `approvals` | Decisions. `request` is the number of the approval request, counted from 0 over the whole scenario. `decision` is `approve`, `refuse`, `approve_tool_always` or `approve_arguments_always`. `changed_arguments` and `forged_id` make a bad decision. |
| `host_results` | Results of the host: `call` is the `call_id`. |
| `restart` | First, the session and the open requests go through JSON into a new agent object. |
| `without_session` | The turn runs without the session. |
| `stop` | The caller goes away: `{"after_updates": 6}` or `{"when_tool_starts": "get_weather"}`. After `when_tool_starts` the next turn must be longer than the tool, so that a tool that goes on is visible. |
| `must_fail` | The kind of the error that must come. |
| `model` | The answers of the model, one for each request of this turn. |

The messages of one turn have this order: `host_results`, `approvals`, `input`.

The kinds of errors are `model_request_failed`, `content_filter`, `invalid_request`, `response_invalidated`,
`middleware_failure`, `middleware_termination`, `unknown_tool`, `invalid_value`, `timeout`, `framework` and `other`.

### Answer of the model

| Field | Meaning |
| --- | --- |
| `items` | The output items: `text`, `cited_text`, `refusal`, `reasoning`, `call` or `hosted` (an item of the API as it is). |
| `usage` | Token counts. The default is `{"input": 10, "output": 5}`. |
| `model`, `conversation`, `headers` | Other values in the answer. |
| `incomplete` | The reason why the model stopped early. |
| `failed` | The answer has the status `failed`. |
| `error_event` | The stream ends with an `error` event. Without a stream it is the status 500. |
| `http_error` | An HTTP status with an error body. |
| `raw` | Recorded `events` and a recorded `whole` body. |
| `delay_ms` | Wait before the answer. |
| `break_after_events` | Break the connection after this number of events. |
| `hold_after_events` | Send this number of events and wait until the client closes the connection. |

A text can be one string or a list of the pieces that a stream sends. Arguments can be an object or the exact text, also when it
is not good JSON.

The server gives fixed ids. Answers count from 1 over the whole scenario, and items count from 0: `resp_2`, `msg_2_0`, `rs_2_0`,
`fc_2_1` and `call_2_1`. A call can set its own `id`. All times are `1700000000`.

## The rules of the comparison

The comparison hides nothing without a rule on this list. All other values must be the same.

Rules of `normalize`:

1. A random UUID (32 hexadecimal digits, with or without hyphens) becomes `<field-N>`, also inside a longer text such as
   `af-call-<id-1>`. `field` is the name of the closest JSON field, and `N` counts the first uses. The same id has the same name
   everywhere, so a result that belongs to the wrong call is a difference.
2. The numbers in `elapsed_seconds`, `paused_at`, `start_time`, `gen_ai.response.time_to_first_chunk` and
   `agent_framework.function.invocation.duration` become `<time>`.
3. A `fingerprint` becomes `<fingerprint>` when the `messages` next to it hold a random UUID, because it is a hash of them. Other
   fingerprints are compared.

Rules for `telemetry`:

1. `spans` has each span right after its parent, with the name of its `parent`. The children of one parent are in the order of their
   start. `events` has the messages in their order, with the name of their span. `metrics` has the points since the last turn.
2. The address and the port of the model server become `<server>` and `<port>`. The sum of a metric in seconds becomes `<time>`. The
   ids of traces and spans and the times are left out.
3. An attribute that holds JSON as text becomes `{"json": ...}`. So its spaces and the order of its keys are not compared.
4. A stack trace becomes `<stacktrace>`.

A test (`versus/rust/tests/comparison/secrets.rs`) also plays all scenarios with a mark in each private text. Without the switch, no span,
measurement, event or log line of this framework may have the mark. A new field for a private text needs nothing. A new field for a name or
a kind goes into the list `OPEN` of the test.

Rules of `differences`:

1. The `type` and the `text` of an error at `turns[N].error` are not compared, because they belong to a language. The `kind` is
   compared. `record --check` compares all three.
2. The order of the keys of an object is compared in `arguments`, `parameters` and `schema` and everything inside them, because
   the model reads this JSON as text. The difference ends with `.keys()`. The order of all other keys is not compared, and the
   saved results have them sorted. JSON inside a text, such as the result of a tool, is compared as text.

What the record does not have:

1. Only the headers `accept`, `authorization` and `content-type` are recorded. The others have versions and the name of the
   machine.
2. An MCP server records only the calls of its tools. Its other requests are not recorded, and spans of the MCP SDK are left out.
   `_meta.traceparent` is `true` when it has the right form.
3. Log messages and warnings are not recorded. The place of a measurement in the limits of its metric is not recorded either.
4. `tools` is the order in which the tools start. `while_waiting` names the tools that still waited in this moment, and only
   tools with `delay_ms` are in it.
5. The time of an update is not recorded. The scenarios `stop/live_*` and `stop/while_the_model_writes` check that updates are
   live: the model holds its answer, and the caller stops after the words that it got. There is one for each layer around the
   model. An update that comes late, but before the caller needs it, is not a difference. A layer in a combination that has no
   scenario is not checked.

## Add a scenario

1. Write `scenarios/<area>/<name>.json`. Say in `why` what it proves.
2. Run `cargo run -p versus -- record <area>/<name>`.
3. Read `expected/<area>/<name>.json`. Is it what the documents and the tests of Microsoft say? If not, keep it and add the
   reason to [python-surprises.md](python-surprises.md).
4. Run `cargo test -p versus`.

## Write a runner

`versus::Runner` is the interface. A runner in Rust implements it and calls `versus::play`. `tests/versus/replay.rs` has a small
example, and `rust/src/lib.rs` is the runner of this framework.

A runner in another process reads one JSON object per line from stdin and writes one per line to stdout:

```text
{"run": {"scenario": {...}, "mode": "stream", "url": "http://127.0.0.1:4000"}}   ──>
<──   {"turns": [{"updates": [...], "response": {...}, "tools": [...], "session": {...}}]}
```

- It answers `{"failed": "the reason"}` when the runner itself does not work. An error of the framework is a part of the turn:
  `"error": {"kind": "...", "type": "...", "text": "..."}`.
- Before each turn it sends `POST <url>/versus/turn/<number>`, with 0 for the first turn. The model API is below `<url>/v1`.
- It uses the API key `test-key`, the model `test-model` and, for summaries, the model `test-summary-model`. It switches off the
  retries of the HTTP client.
- Token budgets of compaction count one token for four characters.
- `src/outcome.rs` describes the fields of a turn. All values have the JSON form of the framework (`to_dict` in Python).
- It writes the `outcome` of the tools down at the end of the scenario, not at the end of the turn. A call starts as `running`
  and gets `cancelled` only when the framework really cancels it.
- It keeps the order of the keys of the scenario. This package switches the feature `preserve_order` of `serde_json` on, and Cargo
  then does the same for all crates of one build. So a runner inside this package cannot show that the framework sorts keys
  without this feature. A runner that is a program of its own build can.
- A scenario has 60 seconds for each mode.

`compare` starts the program again after a failure and goes on with the next scenario. This command proves that a runner and the
saved results agree:

```bash
cargo run -p versus -- compare -- uv run --locked --directory versus/python python -m versus_python
```
