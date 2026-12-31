//! What the answer to a question must be: a number, a date, one of some choices.

use agent_framework_core::types::Result;
use reqwest::Url;

use crate::action::fields::Fields;
use crate::value::{Number, Value, moment};

/// The kinds that are a text of the person.
const TEXTS: [&str; 13] = [
    "city",
    "color",
    "continent",
    "countryorregion",
    "event",
    "language",
    "multiplechoice",
    "phonenumber",
    "pointofinterest",
    "state",
    "streetaddress",
    "string",
    "text",
];

/// The kinds that are a number with a unit.
const AMOUNTS: [&str; 6] = [
    "age",
    "money",
    "percentage",
    "speed",
    "temperature",
    "weight",
];

/// Reads one kind of answer.
#[derive(Debug)]
pub(super) enum Entity {
    Text,
    Boolean,
    Number,
    /// A number somewhere in the answer, for example `25 years`. The value is the text of the number.
    Amount,
    Date,
    DateTime,
    LocalDateTime,
    Duration,
    Email,
    Url,
    Choice(Vec<Choice>),
}

/// One of the values that the person can choose.
#[derive(Debug)]
pub(super) struct Choice {
    /// The value of the variable.
    pub(super) id: String,
    /// What the person sees.
    pub(super) name: String,
    /// Other words for it.
    synonyms: Vec<String>,
}

impl Entity {
    /// Reads `entity`: a name as `NumberPrebuiltEntity`, or a map with `kind`. `EmbeddedEntity` has its choices in `definition`.
    ///
    /// # Errors
    ///
    /// A kind that is not known, or a list without choices.
    pub(super) fn read(fields: Fields<'_>) -> Result<Option<Self>> {
        let Some(entity) = fields.get("entity") else {
            return Ok(None);
        };
        let name = entity.get("kind").unwrap_or(entity).as_text();
        let name = name.unwrap_or_default();
        let inner = fields.inner("entity");
        if name.eq_ignore_ascii_case("EmbeddedEntity") {
            let definition = inner.and_then(|entity| entity.inner("definition"));
            let kind = definition.and_then(|definition| definition.text("kind"));
            return match (definition, kind) {
                (Some(list), Some("ClosedListEntity")) => choices(list).map(Some),
                (_, kind) => {
                    let kind = kind.unwrap_or("undefined");
                    Err(fields.error(format!("the embedded entity '{kind}' is not supported")))
                }
            };
        }
        let short = name.to_lowercase();
        let short = short.strip_suffix("entity").unwrap_or(&short);
        let short = short.strip_suffix("prebuilt").unwrap_or(short);
        Ok(Some(match short {
            "closedlist" => return choices(inner.unwrap_or(fields)).map(Some),
            "boolean" => Self::Boolean,
            "number" => Self::Number,
            "date" => Self::Date,
            "datetime" => Self::DateTime,
            "datetimenotimezone" => Self::LocalDateTime,
            "duration" => Self::Duration,
            "email" => Self::Email,
            "url" => Self::Url,
            other if AMOUNTS.contains(&other) => Self::Amount,
            other if TEXTS.contains(&other) => Self::Text,
            _ => return Err(fields.error(format!("the entity '{name}' is not supported"))),
        }))
    }

    /// The value of an answer. Nothing: the answer does not fit.
    pub(super) fn value_of(&self, answer: &str) -> Option<Value> {
        let text = answer.trim();
        let text_of = |text: Option<String>| text.map(Value::from);
        match self {
            Self::Text => (!text.is_empty()).then(|| answer.into()),
            Self::Boolean if text.eq_ignore_ascii_case("true") => Some(true.into()),
            Self::Boolean if text.eq_ignore_ascii_case("false") => Some(false.into()),
            Self::Boolean => None,
            Self::Number => {
                let is_whole = number_in(text).is_some_and(|number| number.len() == text.len());
                let number = is_whole.then(|| Number::parse(&text.replace(',', "")));
                number.flatten().map(Value::Number)
            }
            Self::Amount => number_in(text).map(Value::from),
            Self::Date => text_of(moment::date(text)),
            Self::DateTime => text_of(moment::date_time(text)),
            Self::LocalDateTime => text_of(moment::local_date_time(text)),
            Self::Duration => text_of(moment::duration(text)),
            Self::Email => is_email(text).then(|| text.into()),
            Self::Url => {
                let url = Url::parse(text).ok();
                url.map(|url| String::from(url).into())
            }
            Self::Choice(choices) => choice_of(choices, text).map(Value::from),
        }
    }
}

fn choices(list: Fields<'_>) -> Result<Entity> {
    let items = list.get("items").and_then(Value::as_table);
    let mut choices = Vec::new();
    for item in items.unwrap_or_default() {
        let text = |name| {
            let value = item.get(name).filter(|value| !value.is_blank());
            value.map(|value| value.to_text().into_owned())
        };
        let Some(id) = text("id") else {
            return Err(list.error("each item of the entity needs an 'id'"));
        };
        let synonyms = item.get("synonyms").and_then(Value::as_table);
        let synonyms = synonyms.unwrap_or_default().iter();
        choices.push(Choice {
            name: text("displayName").unwrap_or_else(|| id.clone()),
            id,
            synonyms: synonyms
                .map(|synonym| synonym.to_text().into_owned())
                .collect(),
        });
    }
    if choices.is_empty() {
        return Err(list.error("the entity needs 'items'"));
    }
    Ok(Entity::Choice(choices))
}

/// The id of a choice. What the person sees comes before the id, because an id can be the name of another choice.
fn choice_of<'c>(choices: &'c [Choice], answer: &str) -> Option<&'c str> {
    let answer = answer.to_lowercase();
    let is_same = |text: &String| !answer.is_empty() && text.trim().to_lowercase() == answer;
    let by_name = |choice: &&Choice| is_same(&choice.name) || choice.synonyms.iter().any(is_same);
    let found = choices.iter().find(by_name);
    let found = found.or_else(|| choices.iter().find(|choice| is_same(&choice.id)));
    found.map(|choice| choice.id.as_str())
}

/// The first number of a text with its sign, for example `-1,234.5`.
fn number_in(text: &str) -> Option<&str> {
    let bytes = text.as_bytes();
    let digits = |from: usize| {
        let rest = bytes.get(from..).unwrap_or_default();
        rest.iter().take_while(|byte| byte.is_ascii_digit()).count()
    };
    let is_start =
        |at: &usize| digits(*at) > 0 || (bytes.get(*at) == Some(&b'.') && digits(at + 1) > 0);
    let first = (0..bytes.len()).find(is_start)?;
    let before = first.checked_sub(1).and_then(|at| bytes.get(at));
    let start = if matches!(before, Some(b'+' | b'-')) {
        first - 1
    } else {
        first
    };
    let whole = digits(first);
    let mut end = first + whole;
    if (1..=3).contains(&whole) {
        while bytes.get(end) == Some(&b',') && digits(end + 1) == 3 {
            end += 4;
        }
    }
    if bytes.get(end) == Some(&b'.') && digits(end + 1) > 0 {
        end += 1 + digits(end + 1);
    }
    text.get(start..end)
}

fn is_email(text: &str) -> bool {
    let is_sign = |sign: char| sign.is_whitespace() || "@<>()[],;:\\\"".contains(sign);
    text.split_once('@').is_some_and(|(name, host)| {
        let parts = [name, host];
        parts
            .iter()
            .all(|part| !part.is_empty() && !part.contains(is_sign))
    })
}
