# agent-framework-rust-security

Security labels: they say whether somebody outside can have written a text, and who may read it. A tool call that does not fit them is
refused.

Labels are about calls of tools. They do not stop a strange text from changing what the model answers, and they do not check the answer
itself. Results of tools that nobody trusts are hidden from the model only while the conversation is still trusted, and the program can
switch this off. So decide also who gets the answers of an agent that reads private data.

```rust
use agent_framework_security::{Confidentiality, Integrity, Label, combine};

let page = Label::new(Integrity::Untrusted, Confidentiality::Public);
let salary = Label::new(Integrity::Trusted, Confidentiality::Private);
// What comes from both has the stricter side of each.
let both = combine([&page, &salary]);
assert_eq!(both, Label::new(Integrity::Untrusted, Confidentiality::Private));
```

## Features

- `mcp`: labels for the tools, the prompts and the skills of MCP servers. It brings the client for MCP.

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust) with its feature `security`.

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md#security-labels) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
