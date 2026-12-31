//! Questions to the caller: an approval, or a consent on a page.

use agent_framework_core::types::{ApprovalRequest, ConsentRequest, Content, ContentKind};
use serde_json::{Map, Value, json};

use super::text::arguments_text;
use super::{Meaning, Output, fields, own_text};
use crate::failure::{Failure, Result};

/// On the item of a question: the id that the agent gave to it.
pub(crate) const APPROVAL_ID: &str = "agent_framework_approval_id";
/// On the item of a question: the session that asks.
pub(crate) const APPROVAL_SESSION: &str = "agent_framework_approval_session_id";
const SERVER: &str = "agent_framework";

/// The name of the server in a question. A tool of the agent itself has none.
pub(crate) fn server_label(server: Option<&str>) -> &str {
    let server = server.filter(|name| !name.is_empty());
    server.unwrap_or(SERVER)
}

impl Output {
    pub(super) fn question(
        &mut self,
        content: &Content,
        request: &ApprovalRequest,
        meaning: Meaning<'_>,
    ) -> Result<()> {
        self.close(false);
        // A person must not approve a value that the program replaces.
        let shown = content.shown_call();
        let call = shown.as_deref().and_then(Content::as_function_call);
        let call = call.filter(|call| !request.id.is_empty() && !call.name.is_empty());
        let call = call.ok_or_else(|| {
            let text =
                "An approval request requires a native request ID and a named function call.";
            Failure::broken(text)
        })?;
        let known = || self.question_ids.get(&request.id).cloned();
        let public = meaning.question_id.map(str::to_owned).or_else(known);
        let item = fields([
            ("type", json!("mcp_approval_request")),
            (
                "id",
                json!(public.unwrap_or_else(|| self.answer.new_id("mcpr"))),
            ),
            (
                "server_label",
                json!(server_label(call.server_name.as_deref())),
            ),
            ("name", json!(call.name)),
            ("arguments", json!(arguments_text(call.arguments.as_ref()))),
        ]);
        let mut notes = fields([(APPROVAL_ID, json!(request.id))]);
        if let Some(session) = meaning.session_id {
            notes.insert(APPROVAL_SESSION.to_owned(), json!(session));
        }
        self.answer.put(item, notes);
        Ok(())
    }

    /// Checks the links of all consents before the caller gets the first one.
    pub(crate) fn check_consents(&self, contents: &[Content]) -> Result<()> {
        contents.iter().try_for_each(|content| match &content.kind {
            ContentKind::ConsentRequest(request) => self.check_link(request),
            _ => Ok(()),
        })
    }

    fn check_link(&self, request: &ConsentRequest) -> Result<()> {
        if self.origins.allows(&request.consent_link) {
            return Ok(());
        }
        Err(Failure::public(
            "OAuth consent request content must include an allowed safe HTTPS consent link.",
        ))
    }

    pub(super) fn consent(&mut self, content: &Content, request: &ConsentRequest) -> Result<()> {
        self.close(false);
        self.check_link(request)?;
        let mut raw = content.raw.all::<Value>();
        let raw = raw.find_map(|raw| raw.get("server_label")?.as_str());
        let label = own_text(content, "server_label", Some("server_label")).or(raw);
        let label = server_label(label).to_owned();
        let key = (request.consent_link.clone(), label.clone());
        if !self.consents.insert(key) {
            return Ok(());
        }
        let item = fields([
            ("type", json!("oauth_consent_request")),
            ("id", json!(self.answer.new_id("oacr"))),
            ("consent_link", json!(request.consent_link)),
            ("server_label", json!(label)),
        ]);
        self.answer.put(item, Map::new());
        Ok(())
    }
}
