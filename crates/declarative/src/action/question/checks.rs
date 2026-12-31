//! Asks again when an answer does not fit, and asks not at all when the variable has a value.

use agent_framework_core::types::Result;

use super::entity::Entity;
use crate::action::fields::Fields;
use crate::action::invalid;
use crate::action::term::{Prose, Term};
use crate::value::{Number, Value};
use crate::workflow::Call;

/// How many times the workflow asks when the definition says nothing.
const TIMES: i64 = 2;

/// What the workflow says when the definition has no text for it.
const INVALID: &str = "Invalid response";

/// What comes out of an answer.
pub(super) enum Checked {
    /// The answer fits.
    Fits(Value),
    /// The workflow must ask again.
    Again,
    /// The last attempt did not fit, so this is the default value.
    Default(Value),
}

/// The rules for an answer. Without one of their fields each answer is good.
pub(super) struct Checks {
    entity: Entity,
    times: Option<Term>,
    invalid: Option<Prose>,
    unrecognized: Option<Prose>,
    default: Term,
    default_response: Option<Prose>,
}

impl Checks {
    /// Reads `entity`, `repeatCount`, `invalidPrompt`, `unrecognizedPrompt`, `defaultValue` and `defaultValueResponse`.
    pub(super) fn read(fields: Fields<'_>) -> Result<Option<Self>> {
        let names = [
            "entity",
            "repeatCount",
            "invalidPrompt",
            "unrecognizedPrompt",
            "defaultValueResponse",
        ];
        if fields.first(&names).is_none() {
            return Ok(None);
        }
        Ok(Some(Self {
            entity: Entity::read(fields)?.unwrap_or(Entity::Text),
            times: fields.term("repeatCount"),
            invalid: fields.prose(&["invalidPrompt"]),
            unrecognized: fields.prose(&["unrecognizedPrompt"]),
            default: fields.term_or_blank("defaultValue"),
            default_response: fields.prose(&["defaultValueResponse"]),
        }))
    }

    /// The choices for the user interface, as `value` and `label`.
    pub(super) fn choices(&self) -> Option<serde_json::Value> {
        let Entity::Choice(choices) = &self.entity else {
            return None;
        };
        let choices = choices.iter();
        let choices =
            choices.map(|choice| serde_json::json!({"value": choice.id, "label": choice.name}));
        Some(choices.collect())
    }

    /// Checks an answer and tells the user what is wrong with it.
    pub(super) fn check(&self, call: &Call, answer: &Value, attempt: i64) -> Result<Checked> {
        let answer = answer.to_text();
        if let Some(value) = self.entity.value_of(&answer) {
            return Ok(Checked::Fits(value));
        }
        let own = if answer.trim().is_empty() {
            &self.unrecognized
        } else {
            &self.invalid
        };
        say(call, own.as_ref(), INVALID)?;
        if attempt < self.times(call)? {
            return Ok(Checked::Again);
        }
        let value = self.default.value(&call.state)?;
        say(call, self.default_response.as_ref(), "")?;
        Ok(Checked::Default(value))
    }

    fn times(&self, call: &Call) -> Result<i64> {
        let Some(times) = &self.times else {
            return Ok(TIMES);
        };
        let times = times.value(&call.state)?;
        let number = times.as_number().and_then(Number::as_i64);
        number.ok_or_else(|| {
            let kind = times.kind();
            invalid(format!(
                "'repeatCount' must be a whole number, but it is {kind}"
            ))
        })
    }
}

/// Shows a text to the user. An empty text shows nothing.
fn say(call: &Call, text: Option<&Prose>, otherwise: &str) -> Result<()> {
    let text = text.map(|text| text.text(&call.state)).transpose()?;
    let text = text.as_deref().unwrap_or(otherwise).trim();
    if !text.is_empty() {
        call.ctx.output(text.to_owned());
    }
    Ok(())
}

/// When a question is not necessary. Without its fields the workflow always asks.
pub(super) struct Skip {
    always: Option<Term>,
    mode: Option<Term>,
}

impl Skip {
    /// Reads `alwaysPrompt` and `skipQuestionMode`.
    pub(super) fn read(fields: Fields<'_>) -> Option<Self> {
        fields.first(&["alwaysPrompt", "skipQuestionMode"])?;
        Some(Self {
            always: fields.term("alwaysPrompt"),
            mode: fields.term("skipQuestionMode"),
        })
    }

    /// True when the variable has a value and the definition takes it as the answer.
    pub(super) fn is_answered(&self, call: &Call, id: &str, target: &str) -> Result<bool> {
        let key = format!("_question_asked:{id}");
        let was_here = call.ctx.get_state::<bool>(&key)?.unwrap_or(false);
        call.ctx.set_state(&key, true)?;
        let always = self.always.as_ref().map(|term| term.value(&call.state));
        if always.transpose()?.is_some_and(|always| always.is_truthy()) {
            return Ok(false);
        }
        let mode = self.mode.as_ref().map(|mode| mode.text(&call.state));
        let mode = mode.transpose()?.unwrap_or_default();
        let has_value = call
            .state
            .get(target)
            .is_some_and(|value| !value.is_blank());
        match mode.as_str() {
            "" | "SkipOnFirstExecutionIfVariableHasValue" => Ok(has_value && !was_here),
            "AlwaysSkipIfVariableHasValue" => Ok(has_value),
            "AlwaysAsk" => Ok(false),
            _ => Err(invalid(format!(
                "The mode '{mode}' of 'skipQuestionMode' is not supported"
            ))),
        }
    }
}
