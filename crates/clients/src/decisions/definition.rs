//! The questions behind the fields of a Rust type.

use std::collections::HashSet;
use std::fmt;
use std::marker::PhantomData;
use std::sync::Arc;

use agent_framework_core::decision::{
    DecisionClient, DecisionItem, DecisionOptions, DecisionQuestion, DecisionRequest,
};
use agent_framework_core::schema_of;
use agent_framework_core::types::Result;
use schemars::JsonSchema;
use serde::de::DeserializeOwned;

use super::bind::Decision;
use super::schema::{TypeSchema, wrong};

/// Questions whose answers become the fields of `T`. A clone has the same questions.
///
/// Each question has the name of its field in JSON. The text of a question is the comment of the field, unless you give another one
/// with [`DecisionField`].
///
/// ```
/// use agent_framework_clients::DecisionDefinition;
/// use agent_framework_core::decision::{DecisionClient, DecisionOptions};
///
/// #[derive(serde::Deserialize, schemars::JsonSchema)]
/// enum Team {
///     /// Payments and invoices.
///     Billing,
///     /// Defects and errors.
///     Technical,
/// }
///
/// #[derive(serde::Deserialize, schemars::JsonSchema)]
/// struct Triage {
///     /// Which team can help?
///     team: Team,
///     /// Does the customer want the money back?
///     refund: f64,
/// }
///
/// # async fn run(client: &dyn DecisionClient) -> Result<(), agent_framework_core::types::Error> {
/// let triage = DecisionDefinition::<Triage>::builder()
///     .choice("team")
///     .binary("refund")
///     .build()?;
/// let request = triage.request().state("I was charged two times.")?;
/// let decision = triage.decide(client, &request, &DecisionOptions::new()).await?;
/// if decision.value.refund > 0.8 {
///     println!("Send it to a person.");
/// }
/// # Ok(())
/// # }
/// ```
pub struct DecisionDefinition<T> {
    request: DecisionRequest,
    /// The names of the fields that get the mean place of a scale, and not the place that the service named.
    pub(super) means: Arc<HashSet<String>>,
    result: PhantomData<fn() -> T>,
}

impl<T> Clone for DecisionDefinition<T> {
    fn clone(&self) -> Self {
        Self {
            request: self.request.clone(),
            means: Arc::clone(&self.means),
            result: PhantomData,
        }
    }
}

impl<T> fmt::Debug for DecisionDefinition<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DecisionDefinition")
            .field("questions", &self.questions())
            .field("means", &self.means)
            .finish_non_exhaustive()
    }
}

impl<T> DecisionDefinition<T> {
    /// Starts a definition. Call one method for each field that a question fills.
    pub fn builder() -> DecisionDefinitionBuilder<T> {
        DecisionDefinitionBuilder {
            fields: Vec::new(),
            result: PhantomData,
        }
    }

    /// The questions, in the order in which you added them.
    #[must_use]
    pub fn questions(&self) -> &[DecisionQuestion] {
        self.request.questions()
    }

    /// A request with all questions, still without a state.
    #[must_use]
    pub fn request(&self) -> DecisionRequest {
        self.request.clone()
    }
}

impl<T: DeserializeOwned> DecisionDefinition<T> {
    /// Asks the client, and makes the value of the answers. The request comes from [`request`](Self::request).
    ///
    /// # Errors
    ///
    /// The client fails, a question has no answer ([`UnansweredQuestions`](crate::UnansweredQuestions) is a detail of this error), or
    /// an answer does not fit its question.
    pub async fn decide(
        &self,
        client: &(impl DecisionClient + ?Sized),
        request: &DecisionRequest,
        options: &DecisionOptions,
    ) -> Result<Decision<T>> {
        self.bind(client.decide(request, options).await?)
    }
}

/// A field of the result, with the text of its question. The name alone is a field too.
#[derive(Debug, Clone)]
pub struct DecisionField {
    name: String,
    instructions: Option<String>,
}

impl DecisionField {
    /// The field with this name in JSON.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            instructions: None,
        }
    }

    /// Asks with this text, and not with the comment of the field.
    #[must_use]
    pub fn instructions(mut self, instructions: impl Into<String>) -> Self {
        self.instructions = Some(instructions.into());
        self
    }
}

impl<N: Into<String>> From<N> for DecisionField {
    fn from(name: N) -> Self {
        Self::new(name)
    }
}

enum Wanted {
    Choice,
    Binary,
    Score {
        levels: Vec<DecisionItem>,
        is_mean: bool,
    },
}

/// Collects the questions of a [`DecisionDefinition`].
#[must_use]
pub struct DecisionDefinitionBuilder<T> {
    fields: Vec<(DecisionField, Wanted)>,
    result: PhantomData<fn() -> T>,
}

impl<T> DecisionDefinitionBuilder<T> {
    fn with(mut self, field: DecisionField, wanted: Wanted) -> Self {
        self.fields.push((field, wanted));
        self
    }

    /// The field is an enum. Its variants are the candidates, and their comments say what they mean.
    pub fn choice(self, field: impl Into<DecisionField>) -> Self {
        self.with(field.into(), Wanted::Choice)
    }

    /// The field is a number and gets the probability of a yes.
    pub fn binary(self, field: impl Into<DecisionField>) -> Self {
        self.with(field.into(), Wanted::Binary)
    }

    /// The field is a number and gets the place on the scale that the service names. The levels go from the lowest one to the highest
    /// one, and the first one is 0.
    pub fn score<I: Into<DecisionItem>>(
        self,
        field: impl Into<DecisionField>,
        levels: impl IntoIterator<Item = I>,
    ) -> Self {
        let levels = levels.into_iter().map(Into::into).collect();
        let is_mean = false;
        self.with(field.into(), Wanted::Score { levels, is_mean })
    }

    /// The same as [`score`](Self::score), but the field gets the mean of the levels with their probabilities. This works also with a
    /// service that names no place.
    pub fn expected_score<I: Into<DecisionItem>>(
        self,
        field: impl Into<DecisionField>,
        levels: impl IntoIterator<Item = I>,
    ) -> Self {
        let levels = levels.into_iter().map(Into::into).collect();
        let is_mean = true;
        self.with(field.into(), Wanted::Score { levels, is_mean })
    }
}

impl<T: JsonSchema> DecisionDefinitionBuilder<T> {
    /// Checks the fields and makes the questions.
    ///
    /// # Errors
    ///
    /// There is no question, a field does not exist or has a type that does not fit, a field has two questions, or `T` needs a field
    /// that no question fills.
    pub fn build(self) -> Result<DecisionDefinition<T>> {
        let schema = schema_of::<T>();
        let schema = TypeSchema(&schema);
        let mut questions = Vec::new();
        let mut means = HashSet::new();
        let mut open: HashSet<&str> = schema.required().collect();
        for (field, wanted) in self.fields {
            let DecisionField { name, instructions } = field;
            let Some(json) = schema.field(&name) else {
                return Err(wrong(format!("The type has no field '{name}'.")));
            };
            open.remove(name.as_str());
            if instructions.as_deref().is_some_and(is_blank) {
                return Err(wrong(format!("The text for the field '{name}' is empty.")));
            }
            let place = format!("The field '{name}'");
            if !matches!(wanted, Wanted::Choice) && !schema.is_number(json) {
                return Err(wrong(format!("{place} is not a number with a fraction.")));
            }
            let instructions = instructions.or_else(|| schema.description(json).map(str::to_owned));
            let instructions = instructions.unwrap_or_else(|| name.clone());
            let question = match wanted {
                Wanted::Binary => DecisionQuestion::binary(name, instructions),
                Wanted::Choice => {
                    let candidates = schema.candidates(json, &place)?;
                    DecisionQuestion::choice(name, candidates).instructions(instructions)
                }
                Wanted::Score { levels, is_mean } => {
                    if is_mean {
                        means.insert(name.clone());
                    }
                    DecisionQuestion::score(name, levels).instructions(instructions)
                }
            };
            questions.push(question);
        }
        let mut open: Vec<_> = open.into_iter().collect();
        open.sort_unstable();
        // This finds a field with two questions too.
        let request = DecisionRequest::new(questions)?;
        if let Some(name) = open.first() {
            let text = format!("The type needs the field '{name}', but no question fills it.");
            return Err(wrong(text));
        }
        Ok(DecisionDefinition {
            request,
            means: Arc::new(means),
            result: PhantomData,
        })
    }
}

fn is_blank(text: &str) -> bool {
    text.trim().is_empty()
}
