//! A check: code of this program that looks at one item.

use std::fmt;
use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{Error, ErrorKind, Result};
use serde_json::Value;

use crate::EvalItem;

/// A number passes from here.
const THRESHOLD: f64 = 0.5;

/// What a check says about one item.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct CheckResult {
    /// The item is good.
    pub passed: bool,
    /// Why, for a person.
    pub reason: String,
    /// The name of the check. `None` is the name of the [`Check`] that gave this result.
    pub check_name: Option<String>,
    /// The score. `None` is `1.0` when it passed, and `0.0` when it did not.
    pub score: Option<f64>,
}

impl CheckResult {
    /// A result without a score.
    pub fn new(passed: bool, reason: impl Into<String>) -> Self {
        Self {
            passed,
            reason: reason.into(),
            check_name: None,
            score: None,
        }
    }

    /// Sets the score.
    #[must_use]
    pub fn with_score(mut self, score: f64) -> Self {
        self.score = Some(score);
        self
    }

    /// Sets another name than the one of the check.
    #[must_use]
    pub fn with_check_name(mut self, name: impl Into<String>) -> Self {
        self.check_name = Some(name.into());
        self
    }

    fn of_score(score: f64, threshold: f64) -> Self {
        // A text such as `1e999` is no score, although it is larger than each threshold.
        let passed = score.is_finite() && threshold.is_finite() && score >= threshold;
        Self::new(passed, format!("score={score:.3}")).with_score(score)
    }
}

/// What the code of a check can give back.
///
/// - `bool`.
/// - A number: 0.5 or more passes.
/// - A JSON object with `passed`, or with `score` and maybe `threshold`; both can have a `reason`. This is what a model gives that
///   judges an answer.
/// - A [`CheckResult`].
/// - A `Result` with one of them. An error ends the evaluation: nobody knows whether the item is good.
pub trait IntoCheckResult {
    /// Converts the value. The name of the check is for the text of an error.
    ///
    /// # Errors
    ///
    /// The value says nothing about an item.
    fn into_check_result(self, check: &str) -> Result<CheckResult>;
}

impl IntoCheckResult for CheckResult {
    fn into_check_result(self, _check: &str) -> Result<CheckResult> {
        Ok(self)
    }
}

impl IntoCheckResult for bool {
    fn into_check_result(self, _check: &str) -> Result<CheckResult> {
        let reason = if self { "passed" } else { "failed" };
        Ok(CheckResult::new(self, reason))
    }
}

macro_rules! numbers {
    ($($number:ty)*) => {
        $(impl IntoCheckResult for $number {
            fn into_check_result(self, _check: &str) -> Result<CheckResult> {
                Ok(CheckResult::of_score(self.into(), THRESHOLD))
            }
        })*
    };
}

numbers!(f64 f32 i32 u32);

impl<T: IntoCheckResult> IntoCheckResult for Result<T> {
    fn into_check_result(self, check: &str) -> Result<CheckResult> {
        self?.into_check_result(check)
    }
}

impl IntoCheckResult for Value {
    fn into_check_result(self, check: &str) -> Result<CheckResult> {
        if let Some(passed) = self.as_bool() {
            return passed.into_check_result(check);
        }
        if let Some(score) = self.as_f64() {
            return score.into_check_result(check);
        }
        let wrong = |what: &str| {
            let text = format!("Check '{check}' returned {what}");
            Error::new(ErrorKind::InvalidType, text)
        };
        let number = |key: &str| {
            let value = self.get(key);
            let number = value.map(|value| {
                let text = format!("an object with non-numeric '{key}' value: {value}");
                as_number(value).ok_or_else(|| wrong(&text))
            });
            number.transpose()
        };
        let passed = self.get("passed").map(|value| {
            let text = format!("an object with non-boolean 'passed' value: {value}");
            as_decision(value).ok_or_else(|| wrong(&text))
        });
        let mut result = match (passed.transpose()?, number("score")?) {
            (Some(passed), None) => passed.into_check_result(check)?,
            (Some(passed), Some(score)) => CheckResult {
                passed,
                ..CheckResult::of_score(score, THRESHOLD)
            },
            (None, Some(score)) => {
                CheckResult::of_score(score, number("threshold")?.unwrap_or(THRESHOLD))
            }
            (None, None) => {
                let text = format!(
                    "unsupported type {}. Expected a bool, a number, or an object with 'passed' or 'score'.",
                    type_name(&self)
                );
                return Err(wrong(&text));
            }
        };
        if let Some(reason) = self.get("reason") {
            let text = reason.as_str().map(str::to_owned);
            result.reason = text.unwrap_or_else(|| reason.to_string());
        }
        Ok(result)
    }
}

/// `true`, or a whole number that is not 0. A text is not a decision: `"false"` must not pass.
fn as_decision(value: &Value) -> Option<bool> {
    let whole = value.as_i64().map(|number| number != 0);
    let whole = whole.or_else(|| value.as_u64().map(|_| true));
    value.as_bool().or(whole)
}

fn as_number(value: &Value) -> Option<f64> {
    match value {
        Value::Bool(yes) => Some(f64::from(u8::from(*yes))),
        Value::Number(number) => number.as_f64(),
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    }
}

fn type_name(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "bool",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

type Quick = dyn Fn(&EvalItem) -> Result<CheckResult> + Send + Sync;
type Slow = dyn Fn(EvalItem) -> BoxFuture<'static, Result<CheckResult>> + Send + Sync;

#[derive(Clone)]
enum Code {
    Quick(Arc<Quick>),
    Slow(Arc<Slow>),
}

/// One check with a name. [`LocalEvaluator`](crate::LocalEvaluator) runs checks.
///
/// ```
/// use agent_framework_evaluation::Check;
///
/// let short = Check::new("is_short", |item| item.response().len() < 2000);
/// assert_eq!(short.name(), "is_short");
/// ```
#[derive(Clone)]
pub struct Check {
    name: Arc<str>,
    code: Code,
}

impl Check {
    /// A check that answers at once.
    pub fn new<R: IntoCheckResult>(
        name: impl Into<Arc<str>>,
        check: impl Fn(&EvalItem) -> R + Send + Sync + 'static,
    ) -> Self {
        let name = name.into();
        let of = Arc::clone(&name);
        Self {
            name,
            code: Code::Quick(Arc::new(move |item| check(item).into_check_result(&of))),
        }
    }

    /// A check that waits for something, for example for a model that judges the answer.
    pub fn from_async<F>(
        name: impl Into<Arc<str>>,
        check: impl Fn(EvalItem) -> F + Send + Sync + 'static,
    ) -> Self
    where
        F: Future<Output: IntoCheckResult> + Send + 'static,
    {
        let name = name.into();
        let of = Arc::clone(&name);
        let code = move |item| -> BoxFuture<'static, Result<CheckResult>> {
            let (work, of) = (check(item), Arc::clone(&of));
            Box::pin(async move { work.await.into_check_result(&of) })
        };
        Self {
            name,
            code: Code::Slow(Arc::new(code)),
        }
    }

    /// The name. The scores have it.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Looks at one item. The result has a name.
    ///
    /// # Errors
    ///
    /// The check failed, or gave a value that says nothing. An item that is not good is no error.
    pub async fn run(&self, item: &EvalItem) -> Result<CheckResult> {
        let mut result = match &self.code {
            Code::Quick(check) => check(item)?,
            Code::Slow(check) => check(item.clone()).await?,
        };
        result
            .check_name
            .get_or_insert_with(|| self.name.as_ref().to_owned());
        Ok(result)
    }
}

impl fmt::Debug for Check {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Check({})", self.name)
    }
}
