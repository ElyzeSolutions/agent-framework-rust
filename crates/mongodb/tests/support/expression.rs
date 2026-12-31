//! Calculates the expressions that the store uses. An unknown one is an error of the server.

use mongodb::bson::{Bson, Document};
use regex::Regex;

use super::order::{compare, equal};

/// A value, or `None` for a field that is not there.
type Found = Result<Option<Bson>, String>;

/// The document, and the item of `$map`.
#[derive(Clone, Copy)]
pub struct Scope<'a> {
    pub document: &'a Document,
    pub item: Option<&'a Bson>,
}

fn is_true(value: Option<&Bson>) -> bool {
    !matches!(
        value,
        None | Some(Bson::Null | Bson::Boolean(false) | Bson::Int32(0) | Bson::Int64(0))
    )
}

fn type_of(value: Option<&Bson>) -> &'static str {
    match value {
        None => "missing",
        Some(Bson::Null) => "null",
        Some(Bson::Int32(_)) => "int",
        Some(Bson::Int64(_)) => "long",
        Some(Bson::Double(_)) => "double",
        Some(Bson::String(_)) => "string",
        Some(Bson::Boolean(_)) => "bool",
        Some(Bson::Array(_)) => "array",
        Some(Bson::Document(_)) => "object",
        Some(Bson::Binary(_)) => "binData",
        Some(Bson::ObjectId(_)) => "objectId",
        Some(Bson::DateTime(_)) => "date",
        Some(other) => panic!("the fake server does not know the type of {other}"),
    }
}

/// True when the condition fits the document.
pub fn fits(expression: &Bson, document: &Document) -> Result<bool, String> {
    let scope = Scope {
        document,
        item: None,
    };
    Ok(is_true(value(expression, scope)?.as_ref()))
}

fn list(value: Option<Bson>, operator: &str) -> Result<Vec<Bson>, String> {
    match value {
        Some(Bson::Array(items)) => Ok(items),
        other => Err(format!("{operator} needs an array and got {other:?}")),
    }
}

fn value(expression: &Bson, scope: Scope<'_>) -> Found {
    match expression {
        Bson::String(text) => match text.strip_prefix('$') {
            Some("$item") => Ok(scope.item.cloned()),
            Some(path) => {
                let is_plain = !path.is_empty() && !path.contains('.') && !path.starts_with('$');
                if !is_plain {
                    return Err(format!("the path ${path} is not the one of a field"));
                }
                Ok(scope.document.get(path).cloned())
            }
            None => Ok(Some(expression.clone())),
        },
        Bson::Array(items) => {
            let items = items.iter().map(|item| value(item, scope));
            let items = items.map(|item| item.map(|item| item.unwrap_or(Bson::Null)));
            Ok(Some(Bson::Array(items.collect::<Result<_, _>>()?)))
        }
        Bson::Document(document) => {
            let mut parts = document.iter();
            let (Some((operator, argument)), None) = (parts.next(), parts.next()) else {
                return Err(format!("not one operator: {document}"));
            };
            apply(operator, argument, scope)
        }
        other => Ok(Some(other.clone())),
    }
}

fn apply(operator: &str, argument: &Bson, scope: Scope<'_>) -> Found {
    if operator == "$literal" {
        return Ok(Some(argument.clone()));
    }
    if operator == "$map" {
        return map(argument, scope);
    }
    if operator == "$regexMatch" {
        return regex_match(argument, scope);
    }
    let arguments: Vec<&Bson> = match argument {
        Bson::Array(items) => items.iter().collect(),
        one => vec![one],
    };
    let get = |place: usize| match arguments.get(place) {
        Some(argument) => value(argument, scope),
        None => Err(format!("{operator} needs one more argument")),
    };
    let boolean = |value: bool| Ok(Some(Bson::Boolean(value)));
    let order = || Ok::<_, String>(compare(get(0)?.as_ref(), get(1)?.as_ref()));
    match operator {
        "$and" | "$or" => {
            let stops = operator == "$or";
            for place in 0..arguments.len() {
                if is_true(get(place)?.as_ref()) == stops {
                    return boolean(stops);
                }
            }
            boolean(!stops)
        }
        "$not" => boolean(!is_true(get(0)?.as_ref())),
        "$cond" => {
            let place = if is_true(get(0)?.as_ref()) { 1 } else { 2 };
            get(place)
        }
        "$type" => Ok(Some(Bson::String(type_of(get(0)?.as_ref()).to_owned()))),
        "$isArray" => boolean(matches!(get(0)?, Some(Bson::Array(_)))),
        "$eq" => boolean(order()?.is_eq()),
        "$ne" => boolean(order()?.is_ne()),
        "$gt" => boolean(order()?.is_gt()),
        "$gte" => boolean(order()?.is_ge()),
        "$lt" => boolean(order()?.is_lt()),
        "$lte" => boolean(order()?.is_le()),
        "$in" => {
            let item = get(0)?;
            let items = list(get(1)?, operator)?;
            boolean(item.is_some_and(|item| items.iter().any(|known| equal(known, &item))))
        }
        "$setIsSubset" => {
            let (small, big) = (list(get(0)?, operator)?, list(get(1)?, operator)?);
            let mut small = small.iter();
            boolean(small.all(|item| big.iter().any(|known| equal(known, item))))
        }
        "$anyElementTrue" => {
            let items = list(get(0)?, operator)?;
            boolean(items.iter().any(|item| is_true(Some(item))))
        }
        other => Err(format!("the fake server does not know {other}")),
    }
}

fn map(argument: &Bson, scope: Scope<'_>) -> Found {
    let argument = argument.as_document().ok_or("$map needs a document")?;
    let part = |name: &str| argument.get(name).ok_or(format!("$map needs {name}"));
    assert_eq!(part("as")?.as_str(), Some("item"));
    let mut results = Vec::new();
    for item in list(value(part("input")?, scope)?, "$map")? {
        let scope = Scope {
            item: Some(&item),
            ..scope
        };
        results.push(value(part("in")?, scope)?.unwrap_or(Bson::Null));
    }
    Ok(Some(Bson::Array(results)))
}

fn regex_match(argument: &Bson, scope: Scope<'_>) -> Found {
    let argument = argument
        .as_document()
        .ok_or("$regexMatch needs a document")?;
    let input = value(argument.get("input").ok_or("no input")?, scope)?;
    let Some(Bson::String(input)) = input else {
        return Err(format!("$regexMatch needs a text and got {input:?}"));
    };
    let Some(Bson::RegularExpression(regex)) = argument.get("regex") else {
        return Err("$regexMatch needs a pattern".to_owned());
    };
    assert!(regex.options.is_empty());
    let regex = Regex::new(regex.pattern.as_str()).map_err(|error| error.to_string())?;
    Ok(Some(Bson::Boolean(regex.is_match(&input))))
}
