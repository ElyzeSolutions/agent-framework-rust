//! Pictures, commands and the use of a computer.

use agent_framework_core::types::{
    ComputerCall, ComputerResult, Content, ContentKind, JsonMap, ShellCall, ShellOutput,
    ShellResult, ToolOutput,
};
use base64::Engine as _;
use base64::prelude::BASE64_STANDARD;
use serde_json::{Map, Value, json};

use super::{Output, fields, own};
use crate::failure::{Failure, Result};
use crate::ids;

fn is_base64(text: &str) -> bool {
    !text.is_empty() && BASE64_STANDARD.decode(text).is_ok()
}

/// The picture of a tool in base64. An address is not a picture.
fn picture(output: &ToolOutput) -> Option<String> {
    let of_content = |content: &Content| {
        let (head, data) = content
            .as_media()?
            .uri
            .strip_prefix("data:")?
            .split_once(',')?;
        (head.ends_with(";base64") && is_base64(data)).then(|| data.to_owned())
    };
    match output {
        ToolOutput::Json(Value::String(text)) => is_base64(text).then(|| text.clone()),
        ToolOutput::Json(_) => None,
        ToolOutput::Content(content) => of_content(content),
        ToolOutput::List(items) => items.iter().find_map(|item| match item {
            ToolOutput::Content(content) => of_content(content),
            _ => None,
        }),
    }
}

fn command_output(content: &Content) -> Value {
    let empty = ShellOutput::default();
    let output = match &content.kind {
        ContentKind::ShellOutput(output) => output,
        _ => &empty,
    };
    let outcome = if output.timed_out == Some(true) {
        json!({"type": "timeout"})
    } else {
        json!({"type": "exit", "exit_code": output.exit_code.unwrap_or(0)})
    };
    let text = |text: &Option<String>| text.clone().unwrap_or_default();
    json!({"stdout": text(&output.stdout), "stderr": text(&output.stderr), "outcome": outcome})
}

/// The picture of a screen in the form of the protocol.
pub(crate) fn screenshot_json(screenshot: &Content) -> Option<Value> {
    let mut output = fields([("type", json!("computer_screenshot"))]);
    let mut set = |key: &str, value: Value| output.insert(key.to_owned(), value);
    match &screenshot.kind {
        ContentKind::Data(media) | ContentKind::Uri(media) if !media.uri.is_empty() => {
            set("image_url", json!(media.uri));
            let id = screenshot.additional_properties.get("file_id");
            if let Some(id) = id.filter(|id| !id.is_null()) {
                set("file_id", id.clone());
            }
        }
        ContentKind::HostedFile(file) if !file.file_id.is_empty() => {
            set("file_id", json!(file.file_id));
        }
        _ => return None,
    }
    let detail = own(screenshot, "image_detail", Some("detail"));
    if let Some(detail) = detail.filter(|detail| !detail.is_null() && *detail != "") {
        set("detail", detail.clone());
    }
    Some(Value::Object(output))
}

fn check_status(status: &str, what: &str) -> Result<()> {
    if matches!(status, "in_progress" | "completed" | "incomplete") {
        return Ok(());
    }
    Err(Failure::broken(format!(
        "Unsupported computer {what} status: {status:?}"
    )))
}

impl Output {
    pub(super) fn hosted(&mut self, content: &Content) -> Result<()> {
        match &content.kind {
            ContentKind::ImageGenerationResult(result) if result.outputs.is_some() => {
                self.close(false);
                let picture = result.outputs.as_ref().and_then(picture);
                self.picture(picture);
            }
            ContentKind::ShellCall(call) => self.shell_call(call),
            ContentKind::ShellResult(result) => self.shell_result(content, result),
            ContentKind::ComputerCall(call) => return self.computer_call(content, call),
            ContentKind::ComputerResult(result) => return self.computer_result(result),
            other => {
                self.close(false);
                let kind = other.type_name();
                // Safe in a log: `kind` is the name of a type of the framework.
                tracing::warn!(
                    "Content type '{kind}' is not supported yet. This is usually safe to ignore."
                );
            }
        }
        Ok(())
    }

    fn picture(&mut self, picture: Option<String>) {
        if picture.is_none() {
            tracing::warn!(
                "Image generation result has no base64 image; emitting it with an empty result."
            );
        }
        let id = self.answer.new_id("ig");
        let item = |status: &str, result: String| {
            fields([
                ("type", json!("image_generation_call")),
                ("id", json!(id)),
                ("status", json!(status)),
                ("result", Value::String(result)),
            ])
        };
        let index = self.answer.begin(item("in_progress", String::new()));
        for name in [
            "response.image_generation_call.in_progress",
            "response.image_generation_call.generating",
            "response.image_generation_call.completed",
        ] {
            self.answer.event(name, || {
                [("item_id", json!(id)), ("output_index", json!(index))]
            });
        }
        let done = item("completed", picture.unwrap_or_default());
        self.answer.finish(index, done, Map::new());
    }

    fn shell_call(&mut self, call: &ShellCall) {
        self.close(false);
        let commands = call.commands.as_deref().unwrap_or_default();
        let action = json!({
            "commands": commands, "timeout_ms": call.timeout_ms, "max_output_length": call.max_output_length,
        });
        let item = fields([
            ("type", json!("shell_call")),
            ("id", json!(self.answer.new_id("lsh"))),
            (
                "call_id",
                json!(call.call_id.as_deref().unwrap_or_default()),
            ),
            ("action", action),
            ("environment", json!({"type": "local"})),
            (
                "status",
                json!(call.status.as_deref().unwrap_or("completed")),
            ),
        ]);
        self.answer.put(item, Map::new());
    }

    fn shell_result(&mut self, content: &Content, result: &ShellResult) {
        self.close(false);
        let outputs = result.outputs.as_deref().unwrap_or_default().iter();
        let status = content.additional_properties.get("status");
        let status = status.and_then(Value::as_str).unwrap_or("completed");
        let item = fields([
            ("type", json!("shell_call_output")),
            ("id", json!(self.answer.new_id("lsho"))),
            (
                "call_id",
                json!(result.call_id.as_deref().unwrap_or_default()),
            ),
            ("output", outputs.map(command_output).collect()),
            ("status", json!(status)),
            (
                "max_output_length",
                json!(result.max_output_length.unwrap_or(0)),
            ),
        ]);
        self.answer.put(item, Map::new());
    }

    /// The id of the provider when the service takes it, else a new one.
    fn item_id(&self, given: Option<&str>, prefix: &str) -> String {
        let given = given.filter(|id| !id.is_empty());
        if let Some(id) = given {
            if ids::is_valid(id) && !self.answer.has_item(id) {
                return id.to_owned();
            }
            tracing::warn!("Remapping the id of an item of the provider that does not fit.");
        }
        self.answer.new_id(prefix)
    }

    fn computer_call(&mut self, content: &Content, call: &ComputerCall) -> Result<()> {
        if call.id.is_empty() || call.call_id.is_empty() || call.actions.is_empty() {
            return Err(Failure::broken(
                "A computer call requires an item id, call_id, and actions.",
            ));
        }
        if self.computer_calls.contains(&call.call_id) {
            return Ok(());
        }
        self.close(false);
        let status = call.status.as_deref().unwrap_or("completed");
        check_status(status, "call")?;
        let checks = call.pending_safety_checks.as_deref().unwrap_or_default();
        let mut item = fields([
            ("type", json!("computer_call")),
            ("id", json!(self.item_id(Some(&call.id), "cu"))),
            ("call_id", json!(call.call_id)),
            ("pending_safety_checks", json!(checks)),
            ("status", json!(status)),
        ]);
        let format = own(
            content,
            "computer_action_format",
            Some("computer_action_format"),
        );
        if format.is_some_and(|format| format == "single") {
            let [action] = call.actions.as_slice() else {
                return Err(Failure::broken(
                    "A preview computer call requires exactly one action.",
                ));
            };
            item.insert("action".to_owned(), action.clone());
        } else {
            item.insert("actions".to_owned(), json!(call.actions));
        }
        self.answer.put(item, Map::new());
        self.computer_calls.insert(call.call_id.clone());
        Ok(())
    }

    fn computer_result(&mut self, result: &ComputerResult) -> Result<()> {
        let missing = || Failure::public("A computer result requires a call_id and screenshot.");
        let screenshot = result.screenshot.as_deref();
        let screenshot = screenshot.filter(|_| !result.call_id.is_empty());
        let screenshot = screenshot.ok_or_else(missing)?;
        self.close(false);
        let screenshot = screenshot_json(screenshot).ok_or_else(|| {
            let text = "A computer screenshot requires image data, a URI, or a hosted file.";
            Failure::broken(text)
        })?;
        let mut item: JsonMap = fields([
            ("type", json!("computer_call_output")),
            ("id", json!(self.item_id(result.id.as_deref(), "cuo"))),
            ("call_id", json!(result.call_id)),
            ("output", screenshot),
        ]);
        if let Some(status) = &result.status {
            check_status(status, "output")?;
            item.insert("status".to_owned(), json!(status));
        }
        if let Some(checks) = &result.acknowledged_safety_checks {
            item.insert("acknowledged_safety_checks".to_owned(), json!(checks));
        }
        self.answer.put(item, Map::new());
        self.computer_calls.remove(&result.call_id);
        Ok(())
    }
}
