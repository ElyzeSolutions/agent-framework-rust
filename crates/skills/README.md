# agent-framework-rust-skills

Skills: knowledge for one kind of task, in code or in folders with a `SKILL.md`. The model loads the text of a skill only when a task needs
it.

```rust,no_run
use agent_framework_core::types::Result;
use agent_framework_skills::{InlineSkill, SkillFrontmatter, SkillsProvider};

/// `ChatAgent::builder(client).provider(skills()?)`
fn skills() -> Result<SkillsProvider> {
    let about = SkillFrontmatter::new("expenses", "How to file an expense report.")?;
    let expenses = InlineSkill::new(about, "Ask for the receipt first. Then ask for the amount.");
    Ok(SkillsProvider::new([expenses]))
}
```

`CachingSkillsSource` keeps one list for all callers. When a filter or a source depends on the person, set `with_key`. Without it, one
person can get the skills of another one.

## Features

- `files`: skills in folders. On by default.
- `schema`: the schema of the arguments of a script from a Rust type. On by default.

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust) with its feature `skills`.

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md#skills) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
