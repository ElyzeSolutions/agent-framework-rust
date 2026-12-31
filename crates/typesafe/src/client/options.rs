//! Options that would do nothing are an error, because nobody would see the mistake.

use agent_framework_core::types::Result;
use agent_framework_core::{ChatOptions, ToolRunner};

use crate::errors::wrong_request;

pub(super) fn check(options: &ChatOptions) -> Result<()> {
    // Without `..`, so that nobody forgets a new field.
    let ChatOptions {
        model: _,
        instructions: _,
        tools,
        tool_choice,
        allow_multiple_tool_calls,
        response_format: _,
        temperature,
        top_p,
        max_tokens,
        stop,
        seed,
        logit_bias,
        frequency_penalty,
        presence_penalty,
        metadata,
        user,
        store,
        conversation_id,
        continuation_token,
        extra,
        additional_properties: _,
    } = options;
    let known = [
        ("temperature", temperature.is_some()),
        ("top_p", top_p.is_some()),
        ("max_tokens", max_tokens.is_some()),
        ("stop", stop.is_some()),
        ("seed", seed.is_some()),
        ("logit_bias", !logit_bias.is_empty()),
        ("frequency_penalty", frequency_penalty.is_some()),
        ("presence_penalty", presence_penalty.is_some()),
        ("metadata", !metadata.is_empty()),
        ("user", user.is_some()),
        ("store", store.is_some()),
        ("conversation_id", conversation_id.is_some()),
        ("continuation_token", continuation_token.is_some()),
    ];
    let set = known.into_iter().filter(|(_, is_set)| *is_set);
    let open = extra.iter().filter(|(_, value)| !value.is_null());
    let mut unknown: Vec<_> = set
        .map(|(name, _)| name)
        .chain(open.map(|(name, _)| name.as_str()))
        .collect();
    unknown.sort_unstable();
    if !unknown.is_empty() {
        let names = unknown.join(", ");
        let text = format!(
            "TypeSafe does not support these chat options: {names}. Use response_format to define structured judgments."
        );
        return Err(wrong_request(text));
    }
    if *allow_multiple_tool_calls == Some(true) {
        let text = "TypeSafe supports one tool call per request.";
        return Err(wrong_request(text));
    }
    if let Some(choice) = tool_choice {
        choice.validate()?;
    }
    if tools
        .iter()
        .any(|tool| matches!(tool.runner(), ToolRunner::Service(_)))
    {
        let text = "TypeSafe runs no tools of its own, so it takes only functions. Pass an MCP server to an agent, and the agent gives its tools to the model.";
        return Err(wrong_request(text));
    }
    Ok(())
}
