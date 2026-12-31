# agent-framework-rust-media

The contracts for clients of images, speech, files, vector stores and live sessions, and the layers around them. The clients of OpenAI are in
`agent-framework-rust-openai`.

```rust,no_run
use agent_framework_core::types::{Content, Result};
use agent_framework_media::image::{ImageGenerator, ImageRequest};

async fn draw(generator: impl ImageGenerator) -> Result<Vec<Content>> {
    let answer = generator.generate(ImageRequest::new("A red bicycle")).await?;
    Ok(answer.contents)
}
```

## More

This is a part of [Agent Framework for Rust](https://github.com/ElyzeSolutions/agent-framework-rust). Most programs need only the package
[`agent-framework-rust`](https://crates.io/crates/agent-framework-rust) with its feature `media`.

[The differences from Microsoft Agent Framework for Python](https://github.com/ElyzeSolutions/agent-framework-rust/blob/main/docs/differences.md#images-speech-files-and-vector-stores) have their reasons in one list.

This is an independent project. Microsoft did not make, review or endorse it. The license is Apache-2.0, and `NOTICE` names the projects
that this work is based on.
