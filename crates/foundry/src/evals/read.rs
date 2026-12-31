//! Reads the results of a run.

use std::collections::BTreeMap;

use agent_framework_core::types::JsonMap;
use agent_framework_evaluation::{EvalItemResult, EvalScoreResult, ResultCounts, RubricScore};
use serde_json::Value;

fn text<'a>(json: &'a Value, key: &str) -> Option<&'a str> {
    json.get(key)?.as_str().filter(|text| !text.is_empty())
}

fn number(json: &Value, key: &str) -> u64 {
    json.get(key).and_then(Value::as_u64).unwrap_or_default()
}

fn list<'a>(json: &'a Value, key: &str) -> &'a [Value] {
    let list = json.get(key).and_then(Value::as_array);
    list.map_or(&[], Vec::as_slice)
}

pub(super) fn owned(json: &Value, key: &str) -> Option<String> {
    text(json, key).map(str::to_owned)
}

pub(super) fn counts(run: &Value) -> Option<ResultCounts> {
    let counts = run.get("result_counts").filter(|it| it.is_object())?;
    let mut out = ResultCounts::new(number(counts, "passed"), number(counts, "failed"));
    out.errored = number(counts, "errored");
    Some(out)
}

pub(super) fn per_evaluator(run: &Value) -> BTreeMap<String, ResultCounts> {
    let results = list(run, "per_testing_criteria_results").iter();
    let results = results.filter_map(|result| {
        let name = owned(result, "testing_criteria")?;
        let counts = ResultCounts::new(number(result, "passed"), number(result, "failed"));
        Some((name, counts))
    });
    results.collect()
}

/// Why the run failed: a text, or an object with a text and a code.
pub(super) fn error(run: &Value) -> Option<String> {
    let error = run.get("error")?;
    let plain = error.as_str().filter(|text| !text.is_empty());
    let found = plain
        .or_else(|| text(error, "message"))
        .or_else(|| text(error, "code"));
    found.map(str::to_owned)
}

/// The result of one item.
pub(super) fn item(json: &Value) -> EvalItemResult {
    let status = text(json, "status").unwrap_or_default().to_owned();
    let mut out = EvalItemResult::new(text(json, "id").unwrap_or_default(), status);
    out.scores = list(json, "results").iter().map(score).collect();
    let source = json.get("datasource_item");
    out.response_id =
        source.and_then(|source| owned(source, "resp_id").or_else(|| owned(source, "response_id")));
    let Some(sample) = json.get("sample") else {
        return out;
    };
    if let Some(error) = sample.get("error") {
        out.error_code = owned(error, "code");
        out.error_message = owned(error, "message");
    }
    if let Some(Value::Object(usage)) = sample.get("usage") {
        out.token_usage = tokens(usage);
    }
    out.input_text = said(sample, "input", "user");
    out.output_text = said(sample, "output", "assistant");
    out
}

/// The numbers of tokens. An evaluator that used no model has only zeros, and they say nothing.
fn tokens(usage: &JsonMap) -> BTreeMap<String, u64> {
    let known = usage
        .iter()
        .filter_map(|(name, count)| Some((name.clone(), count.as_u64()?)));
    let known: BTreeMap<_, _> = known.collect();
    if known.get("total_tokens").is_some_and(|total| *total > 0) {
        known
    } else {
        BTreeMap::new()
    }
}

/// The texts of one role, with a space between them.
fn said(sample: &Value, key: &str, role: &str) -> Option<String> {
    let messages = list(sample, key).iter();
    let own = messages.filter(|message| text(message, "role") == Some(role));
    let texts: Vec<_> = own.filter_map(|message| text(message, "content")).collect();
    (!texts.is_empty()).then(|| texts.join(" "))
}

fn score(json: &Value) -> EvalScoreResult {
    let name = text(json, "name").unwrap_or("unknown");
    let score = json.get("score").and_then(Value::as_f64);
    let mut out = EvalScoreResult::new(name, score.unwrap_or(f64::NAN));
    out.passed = json.get("passed").and_then(Value::as_bool);
    let sample = json.get("sample").and_then(Value::as_object);
    out.dimensions = sample.map_or_else(Vec::new, dimensions);
    out.sample = sample.cloned();
    out
}

/// The scores of the parts of a rubric.
///
/// The service has them in `properties.dimension_scores`. Early versions named them `rubric_scores`, or had them beside `properties`.
fn dimensions(sample: &JsonMap) -> Vec<RubricScore> {
    let inner = sample.get("properties").and_then(Value::as_object);
    let places = inner.into_iter().chain([sample]);
    let mut lists = places.flat_map(|place| {
        let names = ["dimension_scores", "rubric_scores"];
        names.map(|name| place.get(name).and_then(Value::as_array))
    });
    let found = lists.find_map(|list| {
        let parts: Vec<_> = list?.iter().filter_map(dimension).collect();
        (!parts.is_empty()).then_some(parts)
    });
    found.unwrap_or_default()
}

/// One part. A part without an id or a weight, or that does not say whether it applies, is left out.
fn dimension(json: &Value) -> Option<RubricScore> {
    let id = match json.get("id")? {
        Value::String(id) if !id.is_empty() => id.clone(),
        Value::Number(id) => id.to_string(),
        _ => return None,
    };
    Some(RubricScore {
        id,
        score: json.get("score").and_then(whole),
        applicable: json.get("applicable")?.as_bool()?,
        weight: json.get("weight").and_then(whole)?,
        reason: owned(json, "reason").unwrap_or_default(),
    })
}

/// A number without its fraction. `None`: it needs more than 32 bits.
fn whole(value: &Value) -> Option<i32> {
    let number = value.as_f64()?.trunc();
    let range = f64::from(i32::MIN)..=f64::from(i32::MAX);
    #[expect(
        clippy::cast_possible_truncation,
        reason = "the number has no fraction and is in the range"
    )]
    range.contains(&number).then_some(number as i32)
}
