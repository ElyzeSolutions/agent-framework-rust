//! Which addresses a caller may attach to a message.

use std::collections::BTreeSet;

use agent_framework_core::types::{Content, Message, Result};
use agent_framework_workflows::{DataType, DataValue};
use serde_json::{Map, Value};

use crate::InvalidHostedRequest;
use crate::address::{Address, has_hidden_letters, is_scheme};
use crate::config::wrong;

const LONGEST: usize = 8 * 1024;

/// The schemes of the addresses that a caller may attach. The default is `data`, `file` and `https`.
///
/// A tool or a model service opens such an address with the rights of the program. An address with `http` or with a scheme of an app
/// is no attachment of an honest caller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UriPolicy(Option<BTreeSet<String>>);

/// What happens with an address that is not allowed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Disallowed {
    /// The request is refused.
    Refuse,
    /// Only the attachment goes away. It is for saved input of a time with other rules.
    Remove,
}

impl Default for UriPolicy {
    fn default() -> Self {
        let schemes = ["data", "file", "https"];
        Self(Some(schemes.map(str::to_owned).into()))
    }
}

impl UriPolicy {
    /// Only these schemes.
    ///
    /// # Errors
    ///
    /// One of them is no name of a scheme.
    pub fn only<'a>(schemes: impl IntoIterator<Item = &'a str>) -> Result<Self> {
        let mut allowed = BTreeSet::new();
        for scheme in schemes {
            if !is_scheme(scheme) {
                return Err(wrong(
                    "allowed_uri_schemes must contain valid URI scheme names.",
                ));
            }
            allowed.insert(scheme.to_ascii_lowercase());
        }
        Ok(Self(Some(allowed)))
    }

    /// No check at all. Use it when a check of your own comes first.
    #[must_use]
    pub const fn unchecked() -> Self {
        Self(None)
    }

    /// The first field with an address that is not allowed.
    fn wrong_field(&self, part: &Value) -> Option<&'static str> {
        let part = part.as_object()?;
        let fields: &[&str] = match part.get("type")?.as_str()? {
            "input_image" | "computer_screenshot" => &["image_url"],
            "input_file" => &["file_url", "file_data"],
            _ => return None,
        };
        let is_wrong = |field: &&&'static str| {
            let address = part.get(**field);
            address.is_some_and(|address| !self.allows(address.as_str(), **field == "file_data"))
        };
        fields.iter().find(is_wrong).copied()
    }

    fn allows(&self, address: Option<&str>, only_data: bool) -> bool {
        let Some(allowed) = &self.0 else {
            return true;
        };
        let Some(address) = address.filter(|address| !address.is_empty()) else {
            return false;
        };
        let is_data = address.starts_with("data:");
        if (!is_data && address.len() > LONGEST) || has_hidden_letters(address) {
            return false;
        }
        if is_data {
            return allowed.contains("data");
        }
        if only_data {
            return false;
        }
        let Some(parts) = Address::read(address) else {
            return false;
        };
        // `DATA:` would go around the rule for its length.
        parts.scheme != "data"
            && allowed.contains(&parts.scheme)
            && (parts.scheme != "https" || parts.host().is_some())
    }

    /// Checks the items of the Responses protocol. It gives them back with the number of the removed attachments.
    ///
    /// # Errors
    ///
    /// An address is not allowed, and the caller must know it.
    pub fn check_items(
        &self,
        items: Vec<Value>,
        disallowed: Disallowed,
    ) -> std::result::Result<(Vec<Value>, usize), InvalidHostedRequest> {
        if self.0.is_none() {
            return Ok((items, 0));
        }
        let mut kept = Vec::with_capacity(items.len());
        let (mut parts, mut messages) = (0, 0);
        for mut item in items {
            let Some(fields) = item.as_object_mut() else {
                kept.push(item);
                continue;
            };
            if is_kind(fields, "computer_call_output", None)
                && let Some(field) = fields
                    .get("output")
                    .and_then(|output| self.wrong_field(output))
            {
                refuse(field, disallowed)?;
                parts += 1;
                continue;
            }
            if is_kind(fields, "message", Some("message"))
                && let Some(Value::Array(content)) = fields.get_mut("content")
            {
                let before = content.len();
                if let Some(field) = content.iter().find_map(|part| self.wrong_field(part)) {
                    refuse(field, disallowed)?;
                }
                content.retain(|part| self.wrong_field(part).is_none());
                parts += before - content.len();
                if content.is_empty() && before > 0 {
                    messages += 1;
                    continue;
                }
            }
            kept.push(item);
        }
        if parts > 0 {
            // Safe in a log: `messages` and `parts` are numbers.
            tracing::warn!(
                "Responses input URI filtering removed messages={messages}, content_items={parts}."
            );
        }
        Ok((kept, parts))
    }

    /// Checks an answer that became a content.
    ///
    /// # Errors
    ///
    /// An address is not allowed.
    pub fn check_contents<'a>(
        &self,
        contents: impl IntoIterator<Item = &'a Content>,
    ) -> std::result::Result<(), InvalidHostedRequest> {
        if self.0.is_none() {
            return Ok(());
        }
        for content in contents {
            let content = serde_json::to_value(content);
            // A content without a JSON form cannot be saved, so it is no answer.
            if !content.is_ok_and(|content| self.allows_all(&content)) {
                return Err(wrong_reply());
            }
        }
        Ok(())
    }

    /// Looks at a content and at the contents in it. Arguments and results of tools are data of the program, so they are not read.
    fn allows_all(&self, content: &Value) -> bool {
        const PARTS: [&str; 6] = [
            "screenshot",
            "function_call",
            "items",
            "inputs",
            "outputs",
            "output",
        ];
        let fields = match content {
            Value::Array(all) => return all.iter().all(|content| self.allows_all(content)),
            Value::Object(fields) => fields,
            _ => return true,
        };
        let kind = fields.get("type").and_then(Value::as_str);
        if matches!(kind, Some("uri" | "data")) {
            let address = fields.get("uri").and_then(Value::as_str);
            if !self.allows(address, false) {
                return false;
            }
        }
        let parts = PARTS.iter().filter_map(|part| fields.get(*part));
        parts.into_iter().all(|part| self.allows_all(part))
    }

    /// Checks an answer to a question of a workflow. `kind` is the type that the workflow asked for.
    ///
    /// Plain JSON, texts and numbers have no contents for the framework, so they pass. In each other type, also in one of the program,
    /// a part that has the form of an attachment counts as one.
    ///
    /// # Errors
    ///
    /// An address is not allowed.
    pub fn check_reply(
        &self,
        kind: &DataType,
        reply: &DataValue,
    ) -> std::result::Result<(), InvalidHostedRequest> {
        if self.0.is_none() || !has_contents(kind) {
            return Ok(());
        }
        // A value without a JSON form cannot be saved, so it is no answer.
        let is_good = reply.to_json().is_ok_and(|reply| self.allows_parts(&reply));
        is_good.then_some(()).ok_or_else(wrong_reply)
    }

    /// Looks at all parts of a value.
    fn allows_parts(&self, value: &Value) -> bool {
        // The value can be very deep, so this is no recursion.
        let mut open = vec![value];
        while let Some(value) = open.pop() {
            let fields = match value {
                Value::Array(all) => {
                    open.extend(all);
                    continue;
                }
                Value::Object(fields) => fields,
                _ => continue,
            };
            let kind = fields.get("type").and_then(Value::as_str);
            // Arguments and results of tools are data of the program.
            let data = match kind {
                Some("uri" | "data") if fields.contains_key("uri") => {
                    if !self.allows(fields.get("uri").and_then(Value::as_str), false) {
                        return false;
                    }
                    ""
                }
                Some("function_call") => "arguments",
                Some("function_result") => "result",
                _ => "",
            };
            let parts = fields.iter().filter(|(name, _)| *name != data);
            open.extend(parts.map(|(_, part)| part));
        }
        true
    }

    /// The same for the contents of messages.
    ///
    /// # Errors
    ///
    /// An address is not allowed.
    pub fn check_messages(
        &self,
        messages: &[Message],
    ) -> std::result::Result<(), InvalidHostedRequest> {
        self.check_contents(messages.iter().flat_map(|message| &message.contents))
    }
}

fn wrong_reply() -> InvalidHostedRequest {
    InvalidHostedRequest::new(
        "A typed content workflow reply contains an invalid or disallowed attachment URI.",
    )
}

/// True when a value of this type can have contents of the framework.
fn has_contents(kind: &DataType) -> bool {
    match kind {
        DataType::Any => false,
        DataType::Named(name) => !matches!(
            &**name,
            "string" | "boolean" | "integer" | "number" | "null"
        ),
        DataType::List(inner) | DataType::Map(inner) => has_contents(inner),
        DataType::OneOf(members) => members.iter().any(has_contents),
        // A type that this version does not know.
        _ => true,
    }
}

fn is_kind(item: &Map<String, Value>, kind: &str, absent: Option<&str>) -> bool {
    match item.get("type") {
        Some(found) => found.as_str() == Some(kind),
        None => absent == Some(kind),
    }
}

fn refuse(field: &str, disallowed: Disallowed) -> std::result::Result<(), InvalidHostedRequest> {
    match disallowed {
        Disallowed::Remove => Ok(()),
        Disallowed::Refuse => Err(InvalidHostedRequest::new(format!(
            "Input contains an invalid or disallowed attachment URI in `{field}`."
        ))),
    }
}
