# Parity

This folder compares our tests with the tests of Microsoft Agent Framework. Each test of Microsoft gets a Rust test, or a written
reason why it does not apply. The tool shows what is missing.

```bash
cargo run -p parity -- check     # find mistakes: wrong names, reasons without a test, ignored tests without a reason
cargo run -p parity -- report    # show each file: total, out of scope, excluded, written, open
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

A module can be a file or a `mod` block. One Python test with parameters is one Rust test that goes through all values. The tool
reads the source, so it does not see a test that a macro writes. It accepts `#[test]` and forms such as `#[tokio::test]`.

Two tests of Microsoft with the same Rust name are an error. A Rust test that does not come from Microsoft lives in a target with
another name. The tool does not look at it.

An ignored test needs a reason: `#[ignore = "reason"]`. It counts as open, because it proves nothing.

## The files

| File | Content |
| --- | --- |
| `sources.toml` | The versions of Microsoft's projects, and the packages that we compare |
| `catalog/` | The lists of their tests. The tool writes them. Do not edit them. |
| `scope.toml` | The Python files that belong to version 1, and those that do not, with a reason |
| `exclusions/python/<file>.toml` | Python tests in the scope that have no meaning in Rust |
| `dotnet/<project>.toml` | One answer for each .NET test |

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

## The report

```bash
cargo run -p parity -- report --list        # each open test
cargo run -p parity -- report --markdown    # a summary
cargo run -p parity -- report --json        # for programs

cargo test --no-fail-fast > results.txt 2>&1
cargo run -p parity -- report --results results.txt    # adds passed and failed
```

Save both outputs of `cargo test`, because the names of the test targets are in the second one.

`--complete` fails while a test is open or has no answer. With `--results` it also fails when a test failed or did not run.

## Update the lists

```bash
cargo run -p parity -- fetch      # shallow clones in .cache/upstream
cargo run -p parity -- catalog
```

To use a clone that you have, add `--source <name>=<folder>` with a name of `sources.toml`, once for each clone. The tool accepts
only the revision in `sources.toml`. `catalog --check` changes nothing and fails when a list is not up to date.

For Python the tool follows pytest: files named `test_*.py`, functions that start with `test`, classes that start with `Test`. A
function inside another function is a helper. For .NET it takes the methods with `[Fact]` or `[Theory]`, also in `#if` parts. A test
in a base class counts once.
