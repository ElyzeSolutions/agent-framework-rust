# agent-framework-rust-transcript

The messages of one run, and what the framework knows about them: where each one comes from, and what compaction decided. Most programs meet
it only in middleware, as the list of a model call.

```rust
use agent_framework_transcript::{Origin, Transcript};
use agent_framework_types::Message;

let mut run = Transcript::new();
run.push(Message::user("Hello"), Origin::Input);
// Middleware changes the list of one call, and never the messages of the run.
let mut list = run.for_call();
list.push(Message::system("Answer in one sentence."));
assert_eq!((list.len(), run.entries().len()), (2, 1));
```

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust), which always has this part inside.

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
