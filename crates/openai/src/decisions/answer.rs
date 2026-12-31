//! Reads the answers.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::fmt;

use agent_framework_core::decision::{
    DecisionAnswer, DecisionForm, DecisionProbability, DecisionQuestion, DecisionResponse,
    UnansweredReason,
};
use agent_framework_core::types::{Error, ErrorKind, Result};
use serde::Deserialize;
use serde_json::Value;

use crate::response::errors::error_of;
use crate::response::json::Fields;
use crate::response::lifecycle::read_usage;
use crate::response::repair::or_absent;

const KINDS: [&str; 4] = ["predicate", "choice", "score", "refusal"];

#[derive(Deserialize)]
struct Body {
    answers: Option<Vec<Value>>,
    #[serde(default, deserialize_with = "or_absent")]
    model: Option<String>,
    usage: Option<Value>,
    error: Option<Value>,
}

/// Gives one answer for each question, in the order of the questions. A question without an answer says so, and an answer that nobody
/// asked for does not count.
pub(super) fn read(body: &[u8], questions: &[DecisionQuestion]) -> Result<DecisionResponse> {
    let body: Body = serde_json::from_slice(body)
        .map_err(|error| invalid(format!("it has an unknown form: {error}")).with_source(error))?;
    let Some(answers) = body.answers else {
        // A gateway can send an error with a status of success.
        return Err(match body.error.filter(|error| !error.is_null()) {
            Some(error) => {
                let cause = error_of(&error);
                let text = format!("The service failed to answer the questions: {cause}");
                Error::new(ErrorKind::Integration, text).with_source(cause)
            }
            None => invalid("it has no list of answers"),
        });
    };
    // The last one of two answers to a question counts.
    let known = answers.iter().filter(|one| KINDS.contains(&one.kind()));
    let named: HashMap<&str, &Value> = known
        .filter_map(|it| Some((it.text("name")?, it)))
        .collect();
    let answers = questions.iter().map(|question| {
        let id = &question.id;
        let Some(answer) = named.get(id.as_str()) else {
            return DecisionAnswer::unanswered(id, question.kind(), None);
        };
        read_one(question, answer).map_err(|error| {
            let text = format!(
                "the answer to question '{id}' is wrong: {}",
                error.message()
            );
            invalid(text).with_source(error)
        })
    });
    let mut response = DecisionResponse::new(answers.collect::<Result<_>>()?);
    response.model = body.model.filter(|model| !model.is_empty());
    response.usage = body.usage.as_ref().and_then(read_usage);
    Ok(response)
}

fn read_one(question: &DecisionQuestion, answer: &Value) -> Result<DecisionAnswer> {
    let id = &question.id;
    match (&question.form, answer.kind()) {
        (_, "refusal") => {
            DecisionAnswer::unanswered(id, question.kind(), UnansweredReason::refusal())
        }
        (DecisionForm::Binary { .. }, "predicate") => {
            DecisionAnswer::binary(id, number(answer, "probability")?)
        }
        (DecisionForm::Choice { .. }, "choice") => {
            let selected = required(answer.text("choice"), "candidate")?;
            let answers = DecisionAnswer::choice(id, selected, distribution(answer, "value")?)?;
            Ok(with_confidence(answers, answer))
        }
        (DecisionForm::Score { levels }, "score") => {
            // The mean of the places. Its last digits can be outside of the scale.
            let last = u32::try_from(levels.len().saturating_sub(1)).unwrap_or(u32::MAX);
            let place = number(answer, "score")?.clamp(0.0, f64::from(last));
            let answers = DecisionAnswer::score(id, place, distribution(answer, "label")?)?;
            Ok(with_confidence(answers, answer))
        }
        (_, other) => {
            let text = format!(
                "it is a '{other}' for a question of kind '{}'",
                question.kind()
            );
            Err(wrong(text))
        }
    }
}

/// The probabilities in the order of the service. The last one of two for the same outcome counts, at the place of the first one.
fn distribution(answer: &Value, key: &str) -> Result<Vec<DecisionProbability>> {
    let mut places = HashMap::new();
    let mut probabilities: Vec<DecisionProbability> = Vec::new();
    for one in answer.list("probabilities") {
        let id = required(one.text(key), key)?;
        let value = number(one, "probability")?;
        match places.entry(id) {
            Entry::Vacant(place) => {
                place.insert(probabilities.len());
                probabilities.push((id, value).into());
            }
            Entry::Occupied(place) => {
                if let Some(known) = probabilities.get_mut(*place.get()) {
                    known.value = value;
                }
            }
        }
    }
    Ok(probabilities)
}

fn with_confidence(mut answer: DecisionAnswer, source: &Value) -> DecisionAnswer {
    if let Some(confidence) = source.field("confidence").filter(|value| value.is_number()) {
        let properties = &mut answer.additional_properties;
        properties.insert("confidence".to_owned(), confidence.clone());
    }
    answer
}

fn number(value: &Value, key: &str) -> Result<f64> {
    required(value.field(key).and_then(Value::as_f64), key)
}

fn required<T>(value: Option<T>, name: &str) -> Result<T> {
    value.ok_or_else(|| wrong(format!("it has no {name} that can be read")))
}

fn wrong(text: String) -> Error {
    Error::new(ErrorKind::InvalidValue, text)
}

fn invalid(what: impl fmt::Display) -> Error {
    let text = format!("The service sent an answer that nobody can use: {what}.");
    Error::new(ErrorKind::IntegrationInvalidResponse, text)
}
