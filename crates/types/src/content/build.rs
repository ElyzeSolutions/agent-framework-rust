//! Makes contents.
//!
//! These functions take what a content must have. To set more, change the body, or make the body and convert it with `into`.

use base64::Engine as _;
use serde_json::Value;

use super::{
    ApprovalRequest, ApprovalResponse, Arguments, CodeInterpreterCall, CodeInterpreterResult,
    ComputerCall, ComputerResult, ConsentRequest, Content, ContentKind, HostedFile,
    HostedVectorStore, ImageGenerationCall, ImageGenerationResult, McpCall, McpResult,
    MediaContent, SearchCall, SearchResult, ShellCall, ShellResult, ToolOutput,
};
use crate::media_type::BASE64;
use crate::{DataUri, Error, ErrorKind, Result};

/// Schemes that a provider usually can read.
const KNOWN_SCHEMES: [&str; 9] = [
    "http", "https", "ftp", "ftps", "file", "s3", "gs", "azure", "blob",
];

/// One short word with the letters that a scheme can have. Else a text that is no address could go into the log.
fn is_scheme(text: &str) -> bool {
    let is_known = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'-' | b'.');
    !text.is_empty() && text.len() <= 32 && text.bytes().all(is_known)
}

impl Content {
    /// A file inside the message. [`detect_media_type`](crate::detect_media_type) finds the type of many files.
    pub fn data(bytes: impl AsRef<[u8]>, media_type: impl Into<String>) -> Self {
        let media_type = media_type.into();
        let mut uri = format!("data:{media_type};base64,");
        BASE64.encode_string(bytes, &mut uri);
        Self::new(ContentKind::Data(MediaContent {
            uri,
            media_type: Some(media_type),
            ..MediaContent::default()
        }))
    }

    /// A file at an address. A `data:` address gives a `data` part.
    ///
    /// The media type that you give wins over the one in a `data:` address.
    ///
    /// # Errors
    ///
    /// The address is empty, has no scheme, or is a `data:` address with a mistake.
    pub fn uri(uri: impl Into<String>, media_type: Option<&str>) -> Result<Self> {
        let uri = uri.into();
        if uri.is_empty() {
            return Err(unusable("URI cannot be empty"));
        }
        if uri.starts_with("data:") {
            let named = DataUri::parse(&uri)?.media_type;
            let media_type = Some(media_type.unwrap_or(named).to_owned());
            return Ok(Self::new(ContentKind::Data(MediaContent {
                uri,
                media_type,
                ..MediaContent::default()
            })));
        }
        let Some((scheme, _)) = uri.split_once(':') else {
            return Err(unusable(
                "URI must contain a scheme (e.g., http://, data:, file://)",
            ));
        };
        if media_type.is_none_or(str::is_empty) {
            tracing::warn!("a URI without a media type is not recommended");
        }
        if !KNOWN_SCHEMES
            .iter()
            .any(|known| known.eq_ignore_ascii_case(scheme))
        {
            let scheme = Some(scheme).filter(|scheme| is_scheme(scheme));
            // Safe in a log: `scheme` is one short word.
            tracing::info!(scheme, "unknown URI scheme");
        }
        Ok(Self::new(ContentKind::Uri(MediaContent {
            uri,
            media_type: media_type.map(str::to_owned),
            ..MediaContent::default()
        })))
    }

    /// A file at the provider.
    pub fn hosted_file(file_id: impl Into<String>) -> Self {
        HostedFile {
            file_id: file_id.into(),
            ..HostedFile::default()
        }
        .into()
    }

    /// A store for search at the provider.
    pub fn hosted_vector_store(vector_store_id: impl Into<String>) -> Self {
        let vector_store_id = vector_store_id.into();
        HostedVectorStore { vector_store_id }.into()
    }

    /// The provider ran this code.
    pub fn code_interpreter_call(call_id: impl Into<String>, inputs: Vec<Self>) -> Self {
        CodeInterpreterCall {
            call_id: Some(call_id.into()),
            inputs: Some(inputs),
            status: None,
        }
        .into()
    }

    /// What the code wrote.
    pub fn code_interpreter_result(call_id: impl Into<String>, outputs: Vec<Self>) -> Self {
        CodeInterpreterResult {
            call_id: Some(call_id.into()),
            outputs: Some(outputs),
            status: None,
        }
        .into()
    }

    /// The provider draws an image.
    pub fn image_generation_call(image_id: impl Into<String>) -> Self {
        let image_id = Some(image_id.into());
        ImageGenerationCall { image_id }.into()
    }

    /// An image that the provider drew.
    pub fn image_generation_result(
        image_id: impl Into<String>,
        outputs: impl Into<ToolOutput>,
    ) -> Self {
        ImageGenerationResult {
            image_id: Some(image_id.into()),
            outputs: Some(outputs.into()),
        }
        .into()
    }

    /// The provider called a tool of an MCP server. The `call_id` can be empty.
    pub fn mcp_call(
        call_id: impl Into<String>,
        server_name: impl Into<String>,
        tool_name: impl Into<String>,
        arguments: impl Into<Arguments>,
    ) -> Self {
        McpCall {
            call_id: call_id.into(),
            arguments: Some(arguments.into()),
            tool_name: tool_name.into(),
            server_name: Some(server_name.into()),
        }
        .into()
    }

    /// What a tool of an MCP server gave.
    pub fn mcp_result(call_id: impl Into<String>, output: impl Into<ToolOutput>) -> Self {
        McpResult {
            call_id: call_id.into(),
            output: Some(output.into()),
        }
        .into()
    }

    /// The provider searched.
    pub fn search_call(
        call_id: impl Into<String>,
        tool_name: impl Into<String>,
        arguments: impl Into<Arguments>,
    ) -> Self {
        SearchCall {
            call_id: call_id.into(),
            tool_name: tool_name.into(),
            arguments: Some(arguments.into()),
            status: None,
        }
        .into()
    }

    /// What a search found, as the provider gave it.
    pub fn search_result(
        call_id: impl Into<String>,
        tool_name: impl Into<String>,
        result: impl Into<Value>,
    ) -> Self {
        SearchResult {
            call_id: call_id.into(),
            tool_name: tool_name.into(),
            result: Some(result.into()),
            ..SearchResult::default()
        }
        .into()
    }

    /// The model wants to run these commands.
    pub fn shell_call(
        call_id: impl Into<String>,
        commands: impl IntoIterator<Item: Into<String>>,
    ) -> Self {
        ShellCall {
            call_id: Some(call_id.into()),
            commands: Some(commands.into_iter().map(Into::into).collect()),
            ..ShellCall::default()
        }
        .into()
    }

    /// What the commands wrote: one [`ShellOutput`](super::ShellOutput) for each command.
    pub fn shell_result(call_id: impl Into<String>, outputs: Vec<Self>) -> Self {
        ShellResult {
            call_id: Some(call_id.into()),
            outputs: Some(outputs),
            max_output_length: None,
        }
        .into()
    }

    /// The model wants these actions on a computer. The host must do them and answer.
    ///
    /// # Errors
    ///
    /// An id is empty, or there is no action.
    pub fn computer_call(
        id: impl Into<String>,
        call_id: impl Into<String>,
        actions: Vec<Value>,
    ) -> Result<Self> {
        let (id, call_id) = (id.into(), call_id.into());
        if id.is_empty() || call_id.is_empty() || actions.is_empty() {
            return Err(invalid(
                "A computer tool call requires an id, call_id, and at least one action.",
            ));
        }
        Ok(ComputerCall {
            call_id,
            actions,
            id,
            ..ComputerCall::default()
        }
        .into())
    }

    /// The screen after the actions. It confirms no safety check: only a person or the host can do that.
    ///
    /// # Errors
    ///
    /// The `call_id` is empty, or the screenshot is not a `data`, `uri` or `hosted_file` part.
    pub fn computer_result(call_id: impl Into<String>, screenshot: Option<Self>) -> Result<Self> {
        let call_id = call_id.into();
        if call_id.is_empty() {
            return Err(invalid("A computer tool result requires a call_id."));
        }
        let is_image = |part: &Self| {
            matches!(
                part.kind,
                ContentKind::Data(_) | ContentKind::Uri(_) | ContentKind::HostedFile(_)
            )
        };
        if screenshot.as_ref().is_some_and(|part| !is_image(part)) {
            return Err(invalid(
                "A computer screenshot must be image data, a URI, or a hosted file.",
            ));
        }
        Ok(ComputerResult {
            call_id,
            screenshot: screenshot.map(Box::new),
            ..ComputerResult::default()
        }
        .into())
    }

    /// Asks a person whether this call may run.
    ///
    /// For a local call, use the `id` of the call. Another id still works and gives a warning in the log. To replace an older
    /// request on purpose, convert an [`ApprovalRequest`]: that gives no warning.
    pub fn approval_request(id: impl Into<String>, function_call: impl Into<Self>) -> Self {
        let (id, function_call) = (id.into(), Box::new(function_call.into()));
        if let ContentKind::FunctionCall(call) = &function_call.kind
            && !call.hosted
            && call.id.as_ref().is_some_and(|known| *known != id)
        {
            tracing::warn!(
                "the id of a local approval request differs from the id of its function call; this is a legacy form"
            );
        }
        ApprovalRequest { id, function_call }.into()
    }

    /// The decision of a person about a call.
    pub fn approval_response(
        id: impl Into<String>,
        approved: bool,
        function_call: Option<Self>,
    ) -> Self {
        ApprovalResponse {
            id: id.into(),
            approved,
            function_call: function_call.map(Box::new),
        }
        .into()
    }

    /// The answer to this approval request. It keeps the id, the call, the notes and the properties of the request.
    ///
    /// # Errors
    ///
    /// This part is not an approval request.
    pub fn to_approval_response(&self, approved: bool) -> Result<Self> {
        let request = self.as_approval_request().ok_or_else(|| {
            unusable("Only a 'function_approval_request' content can become a 'function_approval_response' content.")
        })?;
        let response = ApprovalResponse {
            id: request.id.clone(),
            approved,
            function_call: Some(request.function_call.clone()),
        };
        Ok(Self {
            annotations: self.annotations.clone(),
            additional_properties: self.additional_properties.clone(),
            raw: self.raw.clone(),
            ..response.into()
        })
    }

    /// A person must open this page and give a consent before the work can go on.
    pub fn consent_request(consent_link: impl Into<String>) -> Self {
        let consent_link = consent_link.into();
        ConsentRequest {
            id: None,
            consent_link,
        }
        .into()
    }
}

fn unusable(message: &str) -> Error {
    Error::new(ErrorKind::Content, message)
}

fn invalid(message: &str) -> Error {
    Error::new(ErrorKind::InvalidValue, message)
}
