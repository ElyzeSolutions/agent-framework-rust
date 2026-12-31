//! `Question` and `RequestExternalInput`: the workflow asks a person and waits.

mod checks;
mod entity;

use std::future::ready;

use agent_framework_core::types::{JsonMap, Message, Result};
use agent_framework_workflows::{DataType, DataValue, WorkflowData};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use self::checks::{Checked, Checks, Skip};
use super::agent::add;
use super::fields::Fields;
use super::term::{Prose, Term};
use crate::value::{Record, Value};
use crate::workflow::{Action, Asking, Call, Step};

/// What a workflow asks the outside. Answer it with an [`ExternalInputResponse`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ExternalInputRequest {
    /// The id of the question. The run of the workflow uses the same one.
    pub request_id: String,
    /// The text for the person.
    pub message: String,
    /// `question`, or what the definition says. `external` without a word.
    #[serde(default = "external")]
    pub request_type: String,
    /// More about the question: `choices`, `allow_free_text`, `default_value`, `output_property`, `required_fields`,
    /// `timeout_seconds`, `attempt`, and the values of the definition. They are for the user interface: only an `entity` in the definition
    /// makes the workflow check an answer.
    #[serde(default)]
    pub metadata: JsonMap,
}

fn external() -> String {
    "external".to_owned()
}

impl WorkflowData for ExternalInputRequest {
    fn data_type() -> DataType {
        DataType::named("external_input_request")
    }
}

/// The answer of a person. A plain text is an answer, too.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ExternalInputResponse {
    /// What the person wrote.
    pub user_input: String,
    /// A value that is no text, for example a chosen record. The workflow takes it in place of the text.
    #[serde(default)]
    pub value: Option<serde_json::Value>,
}

impl ExternalInputResponse {
    /// An answer with a text.
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            user_input: text.into(),
            value: None,
        }
    }

    /// An answer with a value.
    pub fn value(value: impl Into<serde_json::Value>) -> Self {
        Self {
            user_input: String::new(),
            value: Some(value.into()),
        }
    }

    fn into_value(self) -> Value {
        match self.value {
            Some(value) if !value.is_null() => value.into(),
            _ => self.user_input.into(),
        }
    }
}

impl WorkflowData for ExternalInputResponse {
    fn data_type() -> DataType {
        DataType::OneOf(vec![
            DataType::named("external_input_response"),
            String::data_type(),
        ])
    }

    fn from_value(value: &DataValue) -> Option<Self> {
        if let Some(response) = value.downcast_ref::<Self>() {
            return Some(response.clone());
        }
        match value.to_json().ok()? {
            serde_json::Value::String(text) => Some(Self::text(text)),
            json => serde_json::from_value(json).ok(),
        }
    }
}

/// One question to the outside.
pub(crate) struct Question {
    /// The id of the action.
    id: String,
    text: Prose,
    request_type: String,
    /// What the user interface gets, without the default value.
    metadata: JsonMap,
    target: String,
    checks: Option<Checks>,
    skip: Option<Skip>,
    /// True adds the answer to the conversation.
    is_sent: bool,
}

/// Where the number of the attempt is in a question that the workflow can ask again.
const ATTEMPT: &str = "attempt";

impl Question {
    /// Reads `Question`: `question` or `text`, `variable` or `output.property` or `property`, `default`, `choices` and
    /// `allowFreeText`. `prompt` is the name of .NET for a text that can also have `{Local.name}` in it. [`Checks`] and [`Skip`] read the
    /// other fields of .NET.
    pub(crate) fn read(fields: Fields<'_>) -> Result<Self> {
        let default = fields.first(&["default", "defaultValue"]);
        let choices = match fields.get("choices") {
            Some(Value::Table(rows)) if !rows.is_empty() => rows.iter().map(choice).collect(),
            _ => serde_json::Value::Null,
        };
        let checks = Checks::read(fields)?;
        let choices = match checks.as_ref().and_then(Checks::choices) {
            Some(own) if choices.is_null() => own,
            _ => choices,
        };
        let free = fields.get("allowFreeText");
        let target = target(fields, "Local.answer")?;
        let metadata = JsonMap::from_iter([
            ("output_property".to_owned(), json!(target)),
            ("choices".to_owned(), choices),
            (
                "allow_free_text".to_owned(),
                free.map_or(json!(true), Value::to_json),
            ),
            (
                "default_value".to_owned(),
                default.map_or(serde_json::Value::Null, |(_, value)| value.to_json()),
            ),
        ]);
        Ok(Self {
            id: fields.id.to_owned(),
            text: text(fields, "question", "text", "prompt"),
            request_type: "question".to_owned(),
            metadata,
            target,
            checks,
            skip: Skip::read(fields),
            is_sent: fields.get("autoSend") == Some(&Value::Boolean(true)),
        })
    }

    /// Reads `RequestExternalInput`: `prompt` or `message`, a variable as above, `requestType`, `requiredFields`, `timeout` and
    /// `metadata`.
    pub(crate) fn read_external(fields: Fields<'_>) -> Result<Self> {
        let target = target(fields, "Local.externalInput")?;
        let mut metadata = match fields.get("metadata") {
            None => JsonMap::new(),
            Some(Value::Record(metadata)) => metadata.to_json(),
            Some(_) => return Err(fields.error("the field 'metadata' must be a map")),
        };
        let json = |name| fields.get(name).map(Value::to_json);
        metadata.insert("output_property".to_owned(), json!(target));
        metadata.insert(
            "required_fields".to_owned(),
            json("requiredFields").unwrap_or_else(|| json!([])),
        );
        metadata.insert(
            "default_value".to_owned(),
            json("default").unwrap_or_default(),
        );
        if let Some(timeout) = fields.get("timeout").filter(|value| value.is_truthy()) {
            metadata.insert("timeout_seconds".to_owned(), timeout.to_json());
        }
        let request_type = fields.text("requestType").unwrap_or("external");
        Ok(Self {
            id: fields.id.to_owned(),
            text: text(fields, "prompt", "message", "message"),
            request_type: request_type.to_owned(),
            metadata,
            target,
            checks: None,
            skip: None,
            is_sent: false,
        })
    }

    fn ask(&self, call: &Call, attempt: i64) -> Result<()> {
        let mut metadata = self.metadata.clone();
        if self.checks.is_some() {
            metadata.insert(ATTEMPT.to_owned(), attempt.into());
        }
        let request = ExternalInputRequest {
            request_id: Uuid::new_v4().to_string(),
            message: self.text.text(&call.state)?,
            request_type: self.request_type.clone(),
            metadata,
        };
        let id = request.request_id.clone();
        call.ctx
            .ask_with_id::<_, ExternalInputResponse>(&id, request);
        Ok(())
    }

    fn start(&self, call: &Call) -> Result<Option<Step>> {
        if let Some(skip) = &self.skip
            && skip.is_answered(call, &self.id, &self.target)?
        {
            return Ok(Some(Step::Done));
        }
        self.ask(call, 1)?;
        Ok(None)
    }

    fn take(
        &self,
        call: &mut Call,
        question: &ExternalInputRequest,
        answer: &Value,
    ) -> Result<Option<Step>> {
        let attempt = question.metadata.get(ATTEMPT);
        let attempt = attempt.and_then(serde_json::Value::as_i64).unwrap_or(1);
        let checked = match &self.checks {
            Some(checks) => checks.check(call, answer, attempt)?,
            None => Checked::Fits(answer.clone()),
        };
        let (value, is_sent) = match checked {
            Checked::Fits(value) => (value, self.is_sent),
            Checked::Default(value) => (value, false),
            Checked::Again => {
                self.ask(call, attempt.saturating_add(1))?;
                return Ok(None);
            }
        };
        if is_sent {
            let text = answer.to_text().into_owned();
            let id = Uuid::new_v4().to_string();
            add(call, None, &Message::user(text.as_str()))?;
            call.state.set_last_message(&text, &id)?;
        }
        call.state.set(&self.target, value)?;
        Ok(Some(Step::Done))
    }
}

/// The text to show. Only a text under the name of .NET has `{Local.name}` in it.
fn text(
    fields: Fields<'_>,
    first: &'static str,
    second: &'static str,
    template: &'static str,
) -> Prose {
    for name in [first, second] {
        let Some(value) = fields.get(name) else {
            continue;
        };
        let text = value.get("text").unwrap_or(value);
        if text.as_text().is_some() {
            return Prose::Term(Term::read(text, fields.limits));
        }
    }
    let text = fields.prose(&[template]);
    text.unwrap_or(Prose::Template(String::new()))
}

fn target(fields: Fields<'_>, default: &str) -> Result<String> {
    if let Some(path) = fields.variable("variable")? {
        return Ok(path);
    }
    let output = fields.inner("output");
    let nested = output
        .map(|output| output.variable("property"))
        .transpose()?;
    if let Some(path) = nested.flatten() {
        return Ok(path);
    }
    Ok(fields
        .variable("property")?
        .unwrap_or_else(|| default.to_owned()))
}

/// A choice as `value` and `label`. A choice without a label shows its value.
fn choice(choice: &Value) -> serde_json::Value {
    let empty = Value::from("");
    match choice.as_record() {
        Some(record) => {
            let value = record.get("value").unwrap_or(&empty);
            let label = record.get("label").filter(|label| label.is_truthy());
            Record::new()
                .with("value", value.clone())
                .with("label", label.unwrap_or(value).clone())
                .to_json()
                .into()
        }
        None => json!({"value": choice.to_text(), "label": choice.to_text()}),
    }
}

impl Action for Question {
    fn run(&self, call: &mut Call) -> impl Future<Output = Result<Option<Step>>> + Send {
        ready(self.start(call))
    }
}

impl Asking<ExternalInputRequest, ExternalInputResponse> for Question {
    fn resume(
        &self,
        call: &mut Call,
        question: ExternalInputRequest,
        answer: ExternalInputResponse,
    ) -> impl Future<Output = Result<Option<Step>>> + Send {
        ready(self.take(call, &question, &answer.into_value()))
    }
}
