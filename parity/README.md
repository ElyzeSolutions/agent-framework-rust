# Parity

This folder compares our tests with the tests of Microsoft Agent Framework. Each test of Microsoft gets a Rust test, or a written
reason why it does not apply. A test for .NET can also name the test for Python that says the same. The tool shows what is missing.

```bash
cargo run -p parity -- check     # find mistakes: wrong names, reasons without a test, ignored tests without a reason, private log lines and spans
cargo run -p parity -- report    # show each file: total, out of scope, excluded, written, by hand, conditional, open
```

Both commands only read files. They do not build or run our tests.

## Port a test

1. Look for the test in `catalog/`. Each line is one test function: `tests/core/test_types.py::TestX::test_y`.
2. Write the Rust test under the name that the rule below gives.
3. If the test has no meaning in Rust, add it to `exclusions/python/<file>.toml` with a reason.
4. Run `check`.

## The name rule

A Rust test belongs to a Python test when both of these are true:

- Its test target has the name of the Python package, with `_` for `-`. `crates/<any>/tests/core/main.rs` gives the target `core`.
- Its path is `<file>::<class>::<function>`. Folders above the file are not a part of the path.

The class and the function are in snake case. The function name rarely changes, because Python uses snake case too.

| Test of Microsoft | Rust target | Rust path |
| --- | --- | --- |
| `core`: `tests/core/test_tools.py::test_tool_decorator` | `core` | `test_tools::test_tool_decorator` |
| `core`: `tests/core/test_mcp_skills.py::TestMCPSkill::test_x` | `core` | `test_mcp_skills::test_mcp_skill::test_x` |
| `azure-cosmos`: `tests/test_cosmos_history_provider.py::TestX::test_y` | `azure_cosmos` | `test_cosmos_history_provider::test_x::test_y` |
| .NET: `AgentTests.cs::AgentTests::RunAsync_WithNull_Throws` | `dotnet` | `agent_tests::run_async_with_null_throws` |
| .NET, a class in a class: `A.cs::Outer::Inner::Works` | `dotnet` | `outer::inner::works` |

Snake case starts a new word before a capital letter that follows a small letter, and before the last capital letter of a group:
`OpenAIChat` becomes `open_ai_chat`, `TestMCPSkill` becomes `test_mcp_skill`, `A2AExecutor` becomes `a2a_executor`. Digits belong
to the word before them.

A large file can have topic modules between the file and the class or the test: `test_types::media::test_x`.
A module can be a file or a `mod` block. One Python test with parameters is one Rust test that goes through all values. The tool
reads the source, so it does not see a test that a macro writes. It accepts `#[test]` and forms such as `#[tokio::test]`.

Two tests of Microsoft with the same Rust name are an error. A Rust test that does not come from Microsoft lives in a target with
another name. The tool does not look at it.

An ignored test needs a reason: `#[ignore = "reason"]`. It counts as open, because it proves nothing. When somebody ran it with what it
needs, for example a database, and it passed, it counts as `by hand`. This is a number of its own with the date of the run, because the
test is not a part of each check. "Tests by hand" below shows how to save the result.

A test below `#[cfg(...)]`, or with `#[cfg_attr(..., ignore = "reason")]`, counts as conditional: the source does not show if it
runs. With `--results` it counts as written when it ran, and with a file in `results/` as `by hand`. `#[cfg(test)]` is no condition.

## The files

| File | Content |
| --- | --- |
| `sources.toml` | The versions of Microsoft's projects, the packages that we compare, and names that only look like tests |
| `catalog/` | The lists of their tests. The tool writes them. Do not edit them. |
| `scope.toml` | The Python files that belong to version 1, and those that do not, with a reason |
| `exclusions/python/<file>.toml` | Python tests in the scope that have no meaning in Rust |
| `dotnet/<project>.toml` | One answer for each .NET test |
| `results/<date>.txt` | The results of tests with real servers on this day. `versus/real-servers.sh` writes them |

A test in `exclusions/` and `dotnet/` starts with the name of its Python package:

```toml
[[exclude]]
reason = "Pickle is a Python format."
tests = ["core/tests/core/test_types.py::test_content_pickle_discards_nested_annotation_raw_representation"]
```

Each .NET test gets one of three answers:

```toml
# 1. Behavior that only .NET covers. It needs a Rust test in the target `dotnet`.
new = ["AgentTests.cs::AgentTests::Method_Works"]

# 2. The Python test with the same behavior. That test must have a Rust test, so it cannot be excluded.
[same]
"AgentTests.cs::AgentTests::Name_IsKept" = "core/tests/core/test_agents.py::test_name"

# 3. It does not apply. `files` stands for all tests of a file.
[[skip]]
reason = "Embeddings are not in version 1."
files = ["EmbeddingTests.cs"]
tests = ["AgentTests.cs::AgentTests::Method_WithNull_Throws"]
```

## Log lines and spans

`check` also reads the log lines of all crates: `trace!`, `debug!`, `info!`, `warn!`, `error!` and `event!` below `crates/*/src`. The text
of an error can repeat what a person, a model, a tool or a service wrote, so a line has it only when the program allows private data.
Write one of these:

```rust
use agent_framework_core::telemetry::{Telemetry, log_private, log_text};

// The kind of the error, and the status, the code and the request id of a service. The text follows when the switch is on.
warn!(error = %log_text(&error), "the session was not saved");
// A text that is no error: `<hidden>` when the switch is off.
debug!(answer = %log_private(&answer), "the service said more");
// A run can have its own switches. Use them where the values of the run are at hand.
warn!(error = %Telemetry::of(&turn.values).log_text(&error), "the search failed");
// Safe in a log: `left` is a number of tokens.
info!(left, "the request is smaller now");
```

A value needs nothing when its own name shows that it is a fact, for example `count`, `status`, `kind`, `tool`, `run_id`, `is_new` or
`items.len()`. The lists are in `src/log_lines/value.rs`. Everything else is a problem until a comment says why it is safe. The comment
names the word, and it stands above the line or inside of it.

The values of a span follow the same rule: `info_span!` and its sisters, and each `span.record(name, value)`. A comment there can start with
`// Safe in a span:`. A value that can be private goes on a span only below a question for the switch, and the comment says so.

An attribute `#[instrument]` needs `skip_all`, and it has neither `err` nor `ret`: they write arguments, errors and results.

## Agents around agents

Most functions of the trait `Agent` have a default. A type that wraps an agent and forgets one hides the answer of the inner agent, and the
compiler says nothing. So `check` finds each `impl Agent` below `crates/*/src` that holds an agent or calls the same function of something
else, and names every function of the trait that is not there. A new function of the trait counts at once.

`check` sees only that the function is there. `agent_framework_testkit::check_passes_on` proves that it gives the answer of the inner agent:
call it in a test of each type that can wrap any agent.

## The report

```bash
cargo run -p parity -- report --list        # each test that needs work
cargo run -p parity -- report --markdown    # a summary
cargo run -p parity -- report --json        # for programs

cargo test --no-fail-fast > results.txt 2>&1
cargo run -p parity -- report --results results.txt    # adds passed, failed and did not run
```

Save both outputs of `cargo test`, because the names of the test targets are in the second one.

`--complete` fails while a test is open, has no answer, failed or did not run, and while `check` finds a problem. It needs
`--results`, because only results prove that a test ran.

### Tests by hand

[`versus/real-servers.sh`](../versus/real-servers.sh) starts the servers in containers, one after the other, runs the tests against them
and writes `results/<date>.txt`. It needs Docker.

```bash
versus/real-servers.sh                 # each server
versus/real-servers.sh redis qdrant    # only these
```

A server that needs an account is not in it. To save the result of such a test, copy the lines `Running tests/<target>/main.rs` and
`test ... ok` or `test ... FAILED` into the file by hand. Leave out the folder in brackets, addresses and passwords.

The report reads these files each time, and the newest result of a test counts. A failure there keeps the test open. The files say
nothing about a test that is a part of each check. Nothing notices that the code is not the same any more, so run a test again when you
change what it covers.

The numbers are not reliable while `check` finds a problem. The report says so on standard error, in Markdown and in JSON.

## Take a new version of Microsoft

```bash
cargo run -p parity -- news
```

It asks the repositories in `sources.toml` for their newest version and shows in Markdown which tests are new or gone, and which
packages are new. It fails when there is news. The workflow `Upstream` does this each week and writes one issue.

1. Set `tag` and `revision` in `sources.toml`, and write a new package into `packages` or into a comment.
2. Update the lists, as below.
3. Run `check`. It shows each answer in `exclusions/` and `dotnet/` that has no test any more.
4. Run `report --list` and port the open tests.
5. Change the revision in `NOTICE`.

A project without versions has a branch as its `tag`. `revision` always decides what we compare with.

## Update the lists

```bash
cargo run -p parity -- fetch      # shallow clones in .cache/upstream
cargo run -p parity -- catalog
```

To use a clone that you have, add `--source <name>=<folder>` with a name of `sources.toml`, once for each clone. The tool accepts
only the revision in `sources.toml`, without changes in the folders of the packages. `catalog --check` changes nothing and fails
when a list is not up to date. A package without tests is an error.

For Python the tool follows pytest:

- It reads the files `test_*.py` and `*_test.py` below `tests/`.
- It takes functions that start with `test`, at the top level or in a class that starts with `Test` and has no constructor.
- It takes the methods of a `unittest.TestCase`, and tests from a base class in the same file.
- A function inside another function is a helper. `@pytest.fixture` makes no test.

For .NET it takes the methods with `[Fact]`, `[Theory]` or an attribute that ends with one of these words, also in `#if` parts.
A test in a base class counts once.

The tool stops when it cannot tell if a name is a test: a Python class with a base class from another file, a name such as
`test_x` from an assignment or an import, or an attribute such as `[FactIfConfigured]`. When the name is no test, add it to
`not_tests` in `sources.toml` with a reason. When it is one, teach the tool the new form.

Some forms are not visible in the source. The tool does not see tests that `conftest.py`, `import *` or `setattr` adds or removes,
or a class inside a base class. A decorator can also turn a function into something else, as `@executor` does. The tool lists that
function until `not_tests` names it.
