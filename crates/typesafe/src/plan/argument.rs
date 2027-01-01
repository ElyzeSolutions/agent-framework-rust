//! The questions about one argument.

use agent_framework_core::types::{Error, JsonMap};
use serde_json::{Value, json};

use super::schema::{NOTES, Resolved, check_types, fits, refuse_others, resolve, types};
use super::{Budget, MOST_VALUES, Refusal, choice_of, describe_value, is_yes};
use crate::errors::wrong_answer;
use crate::{Question, Questions, SystemOneResponse};

const KEYS: [&str; 4] = ["const", "enum", "items", "type"];
const ITEM_KEYS: [&str; 2] = ["enum", "type"];

/// How to read an argument from the answers.
pub(super) struct PlannedArgument {
    pub(super) name: String,
    /// The question whether the person named the argument at all. A required argument has none.
    presence: Option<String>,
    form: Form,
}

enum Form {
    Fixed(Value),
    /// The question, and the value of each label.
    Choice(String, Vec<(String, Value)>),
    Flag(String),
    /// Each value with its question.
    Set(Vec<(String, Value)>),
}

impl PlannedArgument {
    pub(super) fn read(&self, answers: &SystemOneResponse) -> Result<Option<Value>, Error> {
        if let Some(presence) = &self.presence
            && !is_yes(answers, presence)?
        {
            return Ok(None);
        }
        Ok(Some(match &self.form {
            Form::Fixed(value) => value.clone(),
            Form::Flag(question) => is_yes(answers, question)?.into(),
            Form::Choice(question, values) => {
                let label = choice_of(answers, question)?;
                let value = values.iter().find(|(known, _)| known == label);
                let (_, value) = value.ok_or_else(|| {
                    let name = &self.name;
                    let text = format!(
                        "TypeSafe returned unknown choice '{label}' for tool argument '{name}'."
                    );
                    wrong_answer(text)
                })?;
                value.clone()
            }
            Form::Set(members) => {
                let mut values = Vec::new();
                for (question, value) in members {
                    if is_yes(answers, question)? {
                        values.push(value.clone());
                    }
                }
                values.into()
            }
        }))
    }
}

/// An argument and where it stands.
pub(super) struct Place<'a> {
    pub(super) tool: &'a str,
    pub(super) root: &'a JsonMap,
    pub(super) name: &'a str,
    pub(super) is_required: bool,
    /// The start of the names of its questions.
    pub(super) prefix: String,
    /// The values of earlier calls in this turn.
    pub(super) previous: Vec<Value>,
}

impl Place<'_> {
    /// Adds the questions. It reserves them first.
    pub(super) fn plan(
        &self,
        own: &JsonMap,
        questions: &mut Questions,
        budget: &mut Budget,
    ) -> Result<PlannedArgument, Refusal> {
        let Resolved {
            schema,
            is_nullable,
        } = resolve(own, self.root)?;
        refuse_others(&schema, &[&NOTES, &KEYS], "argument")?;
        if is_nullable && self.is_required {
            return Err("required nullable arguments are not supported".into());
        }
        let about = self.about(own, &schema);
        let presence = (!self.is_required).then(|| format!("{}.present", self.prefix));
        let mut reserve = |own: usize| budget.reserve(own + usize::from(presence.is_some()));
        let (tool, name) = (self.tool, self.name);
        let value = format!("{}.value", self.prefix);
        let mut asked = Vec::new();
        let form = if let Some(value) = schema.get("const") {
            check_types(std::slice::from_ref(value), &schema, "argument")?;
            reserve(0)?;
            Form::Fixed(value.clone())
        } else if let Some(values) = values(&schema) {
            check_count(values, "enum")?;
            check_types(values, &schema, "argument")?;
            if let [only] = values {
                reserve(0)?;
                Form::Fixed(only.clone())
            } else {
                reserve(1)?;
                let values = values.iter().enumerate();
                let values: Vec<_> = values
                    .map(|(at, value)| (format!("v{at}"), value.clone()))
                    .collect();
                let labels = values.iter();
                let labels = labels.map(|(label, value)| (label.clone(), describe_value(value)));
                let text = format!("For the {tool} tool, choose the {name} argument. {about}");
                asked.push((
                    value.clone(),
                    Question::choice(labels).with_instructions(text),
                ));
                Form::Choice(value, values)
            }
        } else if schema.get("type") == Some(&json!("boolean")) {
            reserve(1)?;
            let text = format!("For the {tool} tool, should the {name} argument be true? {about}");
            asked.push((value.clone(), Question::noul(text)));
            Form::Flag(value)
        } else if schema.get("type") == Some(&json!("array")) {
            let members = self.members(&schema)?;
            reserve(members.len())?;
            let mut all = Vec::new();
            for (at, member) in members.into_iter().enumerate() {
                let question = format!("{}.m{at}", self.prefix);
                let shown = describe_value(&member);
                let text = format!(
                    "For the {tool} tool, should the {name} argument include {shown}? {about}"
                );
                asked.push((question.clone(), Question::noul(text)));
                all.push((question, member));
            }
            Form::Set(all)
        } else {
            let text = "only const, enum/Literal, boolean, and arrays of enum/Literal values are supported";
            return Err(text.into());
        };
        if let Some(presence) = &presence {
            let text = format!(
                "For the {tool} tool, did the user explicitly specify the {name} argument? {about}"
            );
            asked.push((presence.clone(), Question::noul(text)));
        }
        questions.extend(&asked.into_iter().collect());
        Ok(PlannedArgument {
            name: name.to_owned(),
            presence,
            form,
        })
    }

    /// What the argument means, and which values the model used already.
    fn about(&self, own: &JsonMap, schema: &JsonMap) -> String {
        let text = |schema: &JsonMap, key: &str| {
            let text = schema.get(key)?.as_str()?;
            Some(text.to_owned()).filter(|text| !text.is_empty())
        };
        let meaning = text(schema, "description")
            .or_else(|| text(own, "description"))
            .or_else(|| text(schema, "title"));
        let meaning = meaning.unwrap_or_else(|| self.name.to_owned());
        let mut about = format!("Argument meaning: {meaning}.");
        if !self.previous.is_empty() {
            let values = describe_value(&json!(self.previous));
            about = format!(
                "{about} Values already used for this argument in earlier calls this turn: {values}. Choose a different value when the user requested another distinct call."
            );
        }
        about
    }

    /// The values that a list can have.
    fn members(&self, schema: &JsonMap) -> Result<Vec<Value>, Refusal> {
        let Some(Value::Object(items)) = schema.get("items") else {
            return Err("array items must define an enum".into());
        };
        let items = resolve(items, self.root)?;
        refuse_others(&items.schema, &[&NOTES, &ITEM_KEYS], "array item")?;
        if items.is_nullable {
            return Err("nullable array members are not supported".into());
        }
        let members = values(&items.schema).ok_or("array items must define a non-empty enum")?;
        check_count(members, "array enum")?;
        let types = types(items.schema.get("type"), "array item")?;
        for member in members {
            if !types.is_empty() && !types.iter().any(|name| fits(member, name)) {
                let declared = match types.as_slice() {
                    [one] => json!(one),
                    many => json!(many),
                };
                let text = format!(
                    "array enum member {} does not match declared item type {}",
                    describe_value(member),
                    describe_value(&declared)
                );
                return Err(text.into());
            }
        }
        Ok(members.to_vec())
    }
}

fn values(schema: &JsonMap) -> Option<&[Value]> {
    let values = schema.get("enum")?.as_array()?;
    Some(values.as_slice()).filter(|values| !values.is_empty())
}

fn check_count(values: &[Value], what: &str) -> Result<(), Refusal> {
    if values.len() <= MOST_VALUES {
        return Ok(());
    }
    let count = values.len();
    Err(format!("{what} defines {count} values; the supported maximum is {MOST_VALUES}").into())
}
