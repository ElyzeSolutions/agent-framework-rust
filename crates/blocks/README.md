# agent-framework-rust-blocks

Cuts streamed Markdown into blocks, decides when they go out, and keeps the state of an answer. It has no clock and no network, and a
program can use it without an agent.

```rust
use agent_framework_blocks::{Answer, Cutter, End, Kind, Rules};

let mut cutter = Cutter::new(Rules::new());
let mut answer = Answer::new();
answer.apply(cutter.push("# Plan\n\nFirst we "));
answer.apply(cutter.push("read.\n\nThen"));
answer.apply(cutter.finish(End::Complete));

let kinds: Vec<Kind> = answer.blocks().map(|block| block.kind).collect();
assert_eq!(kinds, [Kind::Heading, Kind::Paragraph, Kind::Paragraph]);
```

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust) with its feature `blocks`.

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
