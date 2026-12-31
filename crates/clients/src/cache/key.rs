//! Everything that can change an answer, as JSON for the key.

use agent_framework_core::types::{Message, Result};
use agent_framework_core::{
    ChatOptions, ChatRequest, ClientInfo, Instructions, ResponseFormat, Tool, ToolRunner,
    ToolVisibility,
};
use serde_json::{Value, json};

use crate::hash::hash_of;

/// Raise it when the form of an entry changes, so that nobody reads an old one.
const VERSION: u32 = 1;

pub(super) struct KeyParts<'a> {
    pub scope: Value,
    pub key_values: &'a [Value],
    /// The form of the entry.
    pub has_updates: bool,
}

pub(super) fn key(
    request: &ChatRequest,
    info: &ClientInfo,
    parts: &KeyParts<'_>,
) -> Result<String> {
    let messages: Vec<&Message> = request.messages.visible().collect();
    Ok(hash_of(&json!([
        VERSION,
        parts.scope,
        serde_json::to_value(messages)?,
        options(&request.options),
        [&*info.provider],
        info.model,
        info.server_address,
        parts.key_values,
        parts.has_updates,
    ])))
}

/// All options. Without `..`, so that nobody forgets a new one.
fn options(options: &ChatOptions) -> Value {
    let ChatOptions {
        model,
        instructions,
        tools,
        tool_choice,
        allow_multiple_tool_calls,
        response_format,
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
        additional_properties,
    } = options;
    json!({
        "model": model,
        "instructions": instructions.as_ref().map(|instructions| match instructions {
            Instructions::Text(text) => json!(text),
            Instructions::Parts(parts) => json!(parts),
        }),
        "tools": tools.iter().map(tool).collect::<Vec<_>>(),
        "tool_choice": tool_choice.as_ref().map(agent_framework_core::ToolChoice::to_json),
        "allow_multiple_tool_calls": allow_multiple_tool_calls,
        "response_format": response_format.as_ref().map(format),
        "temperature": temperature,
        "top_p": top_p,
        "max_tokens": max_tokens,
        "stop": stop,
        "seed": seed,
        "logit_bias": logit_bias,
        "frequency_penalty": frequency_penalty,
        "presence_penalty": presence_penalty,
        "metadata": metadata,
        "user": user,
        "store": store,
        "conversation_id": conversation_id,
        "continuation_token": continuation_token,
        "extra": extra,
        "additional_properties": additional_properties,
    })
}

fn format(format: &ResponseFormat) -> Value {
    match format {
        ResponseFormat::Text => json!("text"),
        ResponseFormat::JsonObject => json!("json_object"),
        ResponseFormat::JsonSchema(schema) => json!([
            schema.name,
            &*schema.schema,
            schema.strict,
            schema.description
        ]),
        ResponseFormat::Other(form) => json!(form),
        other => json!(["other", format!("{other:?}")]),
    }
}

/// What a tool tells the model. The code of the tool does not run before the answer, so it does not count.
fn tool(tool: &Tool) -> Value {
    let spec = tool.spec();
    json!([
        spec.name,
        spec.description,
        &*spec.parameters,
        spec.kind,
        spec.group
            .as_ref()
            .map(|group| [&group.name, &group.description]),
        spec.visibility == ToolVisibility::Deferred,
        spec.additional_properties,
        match tool.runner() {
            ToolRunner::Local(_) => json!("local"),
            ToolRunner::Host => json!("host"),
            ToolRunner::Service(form) => json!([&**form]),
            _ => json!("other"),
        },
    ])
}
