//! One request, for a parser and for a function that makes an agent.

mod options;

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use agent_framework_core::ChatOptions;
use agent_framework_core::types::{JsonMap, Message, Result};
use agent_framework_foundry_hosting::{
    Disallowed, InvalidHostedRequest, RequestContext, RequestScope, UriPolicy,
};
use agent_framework_workflows::DataValue;
use serde_json::Value;

use crate::convert::{Questions, input_messages, kind_of, text};
use crate::failure::Failure;
use crate::workflow::OpenQuestions;

/// The fields that a host without a parser reads. Other fields are for [`extra_fields`](crate::ResponsesHost::extra_fields).
pub const RESPONSES_ALLOWED_REQUEST_FIELDS: [&str; 10] = [
    "agent_reference",
    "agent_session_id",
    "background",
    "conversation",
    "input",
    "metadata",
    "model",
    "previous_response_id",
    "store",
    "stream",
];

/// The fields of a request that a host without a parser does not read.
pub(crate) fn extra_fields(body: &JsonMap) -> impl Iterator<Item = &str> {
    let is_extra = |(name, value): &(&String, &Value)| {
        !value.is_null() && !RESPONSES_ALLOWED_REQUEST_FIELDS.contains(&name.as_str())
    };
    body.iter().filter(is_extra).map(|(name, _)| name.as_str())
}

/// Which messages of the input a parser wants. The default takes all roles and contents, and only addresses with `data:`, `file:` and
/// `https:`.
#[derive(Debug, Clone, Default)]
pub struct InputFilter {
    roles: Option<Vec<String>>,
    contents: Option<Vec<String>>,
    uris: UriPolicy,
    removes: bool,
}

impl InputFilter {
    /// Takes only messages with these roles.
    #[must_use]
    pub fn roles<N: Into<String>>(mut self, roles: impl IntoIterator<Item = N>) -> Self {
        self.roles = Some(roles.into_iter().map(Into::into).collect());
        self
    }

    /// Takes only contents of these types, for example `text`.
    #[must_use]
    pub fn contents<N: Into<String>>(mut self, types: impl IntoIterator<Item = N>) -> Self {
        self.contents = Some(types.into_iter().map(Into::into).collect());
        self
    }

    /// Says which addresses a caller may attach.
    #[must_use]
    pub fn uris(mut self, policy: UriPolicy) -> Self {
        self.uris = policy;
        self
    }

    /// Leaves out what is not wanted, with a line in the log. Without this, the request is refused.
    #[must_use]
    pub const fn remove_others(mut self) -> Self {
        self.removes = true;
        self
    }
}

/// One request of the Responses protocol, with its references to stored items replaced by the items.
#[derive(Clone)]
#[non_exhaustive]
pub struct ResponsesRequest {
    /// The body as the caller sent it, without private notes of a host.
    pub raw_request: Arc<JsonMap>,
    /// Who asks, and in which sandbox.
    pub scope: RequestScope,
    /// The headers of the service.
    pub context: RequestContext,
    /// The id of the new answer.
    pub response_id: Arc<str>,
    /// The conversation, when the caller named one.
    pub conversation_id: Option<Arc<str>>,
    /// True when the host goes on with an answer after a restart.
    pub is_recovery: bool,
    pub(crate) items: Arc<Vec<JsonMap>>,
    /// The questions of a workflow that this request can answer.
    pub(crate) open: Option<Arc<OpenQuestions>>,
}

/// The words of a person are not for a log.
impl fmt::Debug for ResponsesRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ResponsesRequest")
            .field("response_id", &self.response_id)
            .field("items", &self.items.len())
            .field("is_recovery", &self.is_recovery)
            .finish_non_exhaustive()
    }
}

impl ResponsesRequest {
    /// A request of your own, for the test of a parser. `items` is the input after references are replaced.
    #[must_use]
    pub fn new(
        raw_request: JsonMap,
        scope: RequestScope,
        context: RequestContext,
        response_id: impl Into<Arc<str>>,
        items: Vec<JsonMap>,
    ) -> Self {
        Self {
            raw_request: Arc::new(raw_request),
            scope,
            context,
            response_id: response_id.into(),
            conversation_id: None,
            is_recovery: false,
            items: Arc::new(items),
            open: None,
        }
    }

    /// True when the workflow has open questions, so this turn must answer them. A host for an agent reads the answers itself.
    #[must_use]
    pub fn has_workflow_replies(&self) -> bool {
        self.open.as_ref().is_some_and(|open| open.has_any())
    }

    /// The answers in the input to the open questions of the workflow, for [`WorkflowTurn::replies`]. An attachment in an answer needs
    /// an address that `uris` allows.
    ///
    /// # Errors
    ///
    /// The input does not answer all open questions, each one time and in its type, or it has something else too.
    ///
    /// [`WorkflowTurn::replies`]: agent_framework_foundry_hosting::WorkflowTurn::replies
    pub fn workflow_replies(&self, uris: &UriPolicy) -> Result<BTreeMap<String, DataValue>> {
        let open = self.open.clone().unwrap_or_default();
        open.read(&self.items, uris).map_err(Failure::into_error)
    }

    /// The settings of the caller as options of a run. They name for example tools and instructions, so take over only the ones that a
    /// caller may choose.
    ///
    /// # Errors
    ///
    /// Two settings contradict each other, or the framework cannot say a setting.
    pub fn options(&self) -> Result<ChatOptions> {
        Ok(options::read(&self.raw_request)?)
    }

    /// The headers `x-client-*`, with small letters.
    #[must_use]
    pub const fn client_headers(&self) -> &BTreeMap<String, String> {
        &self.context.client_headers
    }

    /// The input as items of the protocol.
    #[must_use]
    pub fn input_items(&self) -> &[JsonMap] {
        &self.items
    }

    /// All texts of the input, one on each line.
    #[must_use]
    pub fn input_text(&self) -> String {
        let mut texts = Vec::new();
        for item in self.items.iter().filter(|item| kind_of(item) == "message") {
            match item.get("content") {
                Some(Value::String(text)) => texts.push(text.as_str()),
                Some(Value::Array(parts)) => {
                    let parts = parts.iter().filter_map(Value::as_object);
                    let parts = parts.filter(|part| text(part, "type") == Some("input_text"));
                    texts.extend(parts.filter_map(|part| text(part, "text")));
                }
                _ => {}
            }
        }
        texts.join("\n")
    }

    /// The input as messages. The answers to questions of the agent are not there, because the host reads them itself.
    ///
    /// # Errors
    ///
    /// The filter does not allow something in the input, or an item has a wrong form.
    pub fn input_messages(&self, filter: &InputFilter) -> Result<Vec<Message>> {
        let items = self.items.iter().filter(|item| {
            let kind = kind_of(item);
            !matches!(kind, "mcp_approval_request" | "mcp_approval_response")
        });
        let items = items.map(|item| Value::Object(item.clone())).collect();
        let disallowed = if filter.removes {
            Disallowed::Remove
        } else {
            Disallowed::Refuse
        };
        let (items, _) = filter.uris.check_items(items, disallowed)?;
        let items: Vec<JsonMap> = items.into_iter().filter_map(into_map).collect();
        let messages = input_messages(&items, &Questions::default(), false);
        filter.apply(messages.map_err(Failure::into_error)?)
    }
}

pub(crate) fn into_map(item: Value) -> Option<JsonMap> {
    match item {
        Value::Object(map) => Some(map),
        _ => None,
    }
}

fn is_in(allowed: Option<&Vec<String>>, name: &str) -> bool {
    allowed.is_none_or(|allowed| allowed.iter().any(|known| known == name))
}

impl InputFilter {
    fn apply(&self, messages: Vec<Message>) -> Result<Vec<Message>> {
        let mut kept = Vec::with_capacity(messages.len());
        let (mut lost_messages, mut lost_contents) = (0, 0);
        for mut message in messages {
            if !is_in(self.roles.as_ref(), message.role.as_str()) {
                lost_messages += 1;
                self.refuse("Input contains a message role that is not accepted.")?;
                continue;
            }
            let before = message.contents.len();
            message
                .contents
                .retain(|content| is_in(self.contents.as_ref(), content.type_name()));
            let lost = before - message.contents.len();
            if lost > 0 {
                lost_contents += lost;
                self.refuse("Input contains content that is not accepted.")?;
                if message.contents.is_empty() {
                    continue;
                }
            }
            kept.push(message);
        }
        if lost_messages + lost_contents > 0 {
            // Safe in a log: `lost_messages` and `lost_contents` are numbers.
            tracing::warn!(
                "Responses input filtering removed messages={lost_messages}, content_items={lost_contents}."
            );
        }
        Ok(kept)
    }

    fn refuse(&self, text: &'static str) -> Result<()> {
        if self.removes {
            return Ok(());
        }
        Err(InvalidHostedRequest::new(text).into())
    }
}
