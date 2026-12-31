//! The form of the answer that a caller of a workflow takes.

use http::header::ACCEPT;

use super::{AnswerFormat, HttpRequest};

/// JSON, unless the caller takes only a text. A type that is not valid or that has the weight 0 does not count.
pub(crate) fn workflow_format(request: &HttpRequest) -> AnswerFormat {
    let values = request.headers.get_all(ACCEPT).iter();
    let values = values.filter_map(|value| value.to_str().ok());
    let kinds: Vec<String> = values
        .flat_map(|value| value.split(','))
        .filter_map(accepted)
        .collect();
    let takes = |names: &[&str]| kinds.iter().any(|kind| names.contains(&kind.as_str()));
    if takes(&["text/plain", "text/*"]) && !takes(&["application/json", "application/*", "*/*"]) {
        AnswerFormat::Text
    } else {
        AnswerFormat::Json
    }
}

/// The type in small letters. `None`: it does not count.
fn accepted(text: &str) -> Option<String> {
    let mut parts = text.split(';').map(str::trim);
    let kind = parts.next().filter(|kind| kind.contains('/'))?;
    let is_refused = parts.any(|part| {
        let weight = part.split_once('=');
        let weight = weight.filter(|(name, _)| name.trim().eq_ignore_ascii_case("q"));
        weight.is_some_and(|(_, weight)| weight.trim().parse::<f32>().is_ok_and(|it| it <= 0.0))
    });
    (!is_refused).then(|| kind.to_ascii_lowercase())
}
