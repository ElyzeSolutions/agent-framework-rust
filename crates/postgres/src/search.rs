//! The options of a search.

use agent_framework_sql::{SearchPlan, Statement};
use agent_framework_types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_vectors::{IndexKind, read_options};

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Options {
    exact: Option<bool>,
    hnsw_ef_search: Option<i64>,
    ivfflat_probes: Option<i64>,
}

/// Reads the options and finds how the search runs.
pub(crate) fn plan(index: &IndexKind, options: &JsonMap) -> Result<SearchPlan> {
    let wrong = |text: String| Error::new(ErrorKind::InvalidValue, text);
    let options: Options = read_options(options)?;
    let has_index = matches!(index, IndexKind::Hnsw | IndexKind::IvfFlat);
    let exact = options.exact.unwrap_or(!has_index);
    if !exact && !has_index {
        return Err(wrong(
            "Approximate search requires an HNSW or IVFFlat vector field.".to_owned(),
        ));
    }
    let mut settings = Vec::new();
    let mut set = |name: &str, value: String| {
        // `true`: only until the end of the transaction.
        let text = "SELECT set_config($1::text, $2::text, true)";
        settings.push(Statement::new(text).value(name).value(value.as_str()));
    };
    let numbers = [
        (
            "hnsw_ef_search",
            "hnsw.ef_search",
            options.hnsw_ef_search,
            IndexKind::Hnsw,
            1000,
        ),
        (
            "ivfflat_probes",
            "ivfflat.probes",
            options.ivfflat_probes,
            IndexKind::IvfFlat,
            32_768,
        ),
    ];
    for (name, setting, value, kind, most) in numbers {
        let Some(value) = value else { continue };
        if exact || *index != kind {
            let kind = if kind == IndexKind::Hnsw {
                "an HNSW"
            } else {
                "an IVFFlat"
            };
            return Err(wrong(format!("{name} requires {kind} approximate search.")));
        }
        if !(1..=most).contains(&value) {
            return Err(wrong(format!(
                "{name} must be an integer between 1 and {most}."
            )));
        }
        set(setting, value.to_string());
    }
    if !exact {
        // A filter can leave out all that the index found. Then the graph must go on, in the order of the distance.
        set("hnsw.iterative_scan", "strict_order".to_owned());
        set("ivfflat.iterative_scan", "off".to_owned());
    }
    Ok(SearchPlan {
        approximate: !exact,
        settings,
    })
}
