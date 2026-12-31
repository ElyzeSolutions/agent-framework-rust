//! Between the values of the protocol and the ones of a run.

use agent_framework_core::types::{
    AgentResponse, Content, ContentKind, Error, ErrorKind, JsonMap, MediaContent, Message, Raw,
    Result, Role,
};
use agent_framework_core::{ChatOptions, RunRequest};
use agent_framework_hosting::options::set_option;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use rmcp::model::{
    AudioContent, ContentBlock, EmbeddedResource, ErrorData, ImageContent, MetaObject, Resource,
    ResourceContents, TextContent,
};
use serde_json::Value;

/// The run that a call of a tool asks for.
///
/// The argument `argument_name` is the message of the user. The arguments with a name in `option_names` become options of the run.
/// The others are only in [`Message::raw`], as the [`JsonMap`] of the call. The program checks before that the caller may set these options.
///
/// # Errors
///
/// The message is missing or no text, or an option has a wrong form.
pub fn mcp_to_run<'a>(
    arguments: Option<&JsonMap>,
    argument_name: &str,
    option_names: impl IntoIterator<Item = &'a str>,
) -> Result<RunRequest, ErrorData> {
    let wrong = |text: String| ErrorData::invalid_params(text, None);
    let found = arguments.and_then(|arguments| Some((arguments, arguments.get(argument_name)?)));
    let Some((arguments, message)) = found else {
        let text = format!("MCP tool arguments must include a '{argument_name}' string.");
        return Err(wrong(text));
    };
    let Some(message) = message.as_str() else {
        let text = format!("MCP tool argument '{argument_name}' must be a string.");
        return Err(wrong(text));
    };
    let mut options = ChatOptions::default();
    for name in option_names {
        if let Some(value) = arguments.get(name) {
            set_option(&mut options, name, value)
                .map_err(|text| wrong(format!("MCP tool argument '{name}' {text}.")))?;
        }
    }
    let mut message = Message::user(message);
    // Middleware of the program can read the other arguments here.
    message.raw = Raw::new(arguments.clone());
    let mut run = RunRequest::new(message);
    run.options = options;
    Ok(run)
}

/// The answer of an agent as the content of a result. See [`mcp_from_messages`].
///
/// # Errors
///
/// The agent waits for an answer of a person, or a file inside the answer is broken.
pub fn mcp_from_run(answer: &AgentResponse) -> Result<Vec<ContentBlock>> {
    mcp_from_messages(&answer.messages)
}

/// Messages as the content of a result, in their order.
///
/// Texts, addresses and files go to the caller with their properties. Messages of the user stay out, and so does each other content,
/// for example a call of a tool and its result: they can have data that is not for the caller.
///
/// # Errors
///
/// A content waits for an answer of a person: the result of a tool cannot ask. Or a file inside a message is broken.
pub fn mcp_from_messages(messages: &[Message]) -> Result<Vec<ContentBlock>> {
    let mut contents = messages.iter().flat_map(|message| &message.contents);
    if contents.any(|content| content.user_input_request) {
        let text = "The agent requires external input. MCP tool result conversion does not manage human-in-the-loop continuation; \
                    handle it in the application contract.";
        return Err(Error::new(ErrorKind::UserInputRequired, text));
    }
    let answers = messages.iter().filter(|message| message.role != Role::USER);
    let contents = answers.flat_map(|message| &message.contents);
    contents.filter_map(|one| block(one).transpose()).collect()
}

fn block(content: &Content) -> Result<Option<ContentBlock>> {
    let properties = &content.additional_properties;
    let meta = (!properties.is_empty()).then(|| MetaObject(properties.clone()));
    Ok(Some(match &content.kind {
        ContentKind::Text(text) => {
            let mut block = TextContent::new(text.text.clone());
            block.meta = meta;
            ContentBlock::Text(block)
        }
        ContentKind::Uri(media) => {
            let name = media.uri.rsplit('/').next().unwrap_or_default();
            let name = if name.is_empty() { &media.uri } else { name };
            let mut link = Resource::new(media.uri.clone(), name);
            link.mime_type.clone_from(&media.media_type);
            link.meta = meta;
            ContentBlock::ResourceLink(link)
        }
        ContentKind::Data(media) => file(media, properties, meta)?,
        _ => {
            tracing::warn!(
                "Agent Framework content type {} is not supported in MCP tool results and was omitted.",
                content.type_name()
            );
            return Ok(None);
        }
    }))
}

fn file(
    media: &MediaContent,
    properties: &JsonMap,
    meta: Option<MetaObject>,
) -> Result<ContentBlock> {
    let wrong = |text: &str| Error::new(ErrorKind::Content, text);
    let parts = media.uri.strip_prefix("data:");
    let parts = parts.and_then(|rest| rest.split_once(','));
    let Some((_, data)) = parts.filter(|(head, _)| head.contains(";base64")) else {
        return Err(wrong(
            "Agent Framework data content must contain a base64 data URI.",
        ));
    };
    if STANDARD.decode(data).is_err() {
        return Err(wrong(
            "Agent Framework data content contains invalid base64 data.",
        ));
    }
    let kind = media.media_type.as_deref().unwrap_or_default();
    Ok(if kind.starts_with("image/") {
        let mut block = ImageContent::new(data, kind);
        block.meta = meta;
        ContentBlock::Image(block)
    } else if kind.starts_with("audio/") {
        let mut block = AudioContent::new(data, kind);
        block.meta = meta;
        ContentBlock::Audio(block)
    } else {
        let address = properties.get("uri").and_then(Value::as_str);
        let mut resource = ResourceContents::blob(data, address.unwrap_or("af://binary"));
        if let Some(kind) = &media.media_type {
            resource = resource.with_mime_type(kind);
        }
        let mut block = EmbeddedResource::new(resource);
        block.meta = meta;
        ContentBlock::Resource(block)
    })
}
