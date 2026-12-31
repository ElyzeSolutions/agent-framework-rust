//! Tools in the form of this API.

use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_core::{Tool, ToolRunner, ToolSpec};
use serde::Serialize;
use serde_json::Value;

use super::CompletionDialect;
use crate::request::JsonText;
use crate::request::raw_cache::RawCache;
use crate::request::tools::sorted;

/// The kind of the tool that searches the web.
pub(super) const WEB_SEARCH: &str = "web_search";

/// The JSON text of the schemas that one client has sent.
#[derive(Debug, Default)]
pub(super) struct Functions(RawCache<Value>);

#[derive(Serialize)]
struct Function<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    function: Definition<'a>,
}

#[derive(Serialize)]
struct Definition<'a> {
    name: &'a str,
    description: &'a str,
    parameters: &'a JsonText,
}

/// The list `tools` and the options of the search on the web, which is no tool in this API.
///
/// The order is the order of the program, because each change of it costs the prompt cache. This API cannot hide or group tools, so
/// the model sees all of them.
pub(super) fn write(
    tools: &[Tool],
    functions: &Functions,
    dialect: &dyn CompletionDialect,
    has_web_search: bool,
) -> Result<(Vec<JsonText>, Option<JsonMap>)> {
    let mut out = Vec::with_capacity(tools.len());
    let mut search = None;
    for tool in tools {
        match tool.runner() {
            ToolRunner::Service(json) => {
                let mut json = dialect.service_tool(JsonMap::clone(json))?;
                if json.get("type").and_then(Value::as_str) != Some(WEB_SEARCH) {
                    out.push(JsonText::new(&json)?);
                } else if has_web_search {
                    json.remove("type");
                    search = Some(json);
                } else {
                    return Err(no_web_search());
                }
            }
            _ => out.push(function(tool.spec(), functions)?),
        }
    }
    Ok((out, search))
}

/// The schema goes out as the tool has it.
fn function(spec: &ToolSpec, functions: &Functions) -> Result<JsonText> {
    let write = |schema: &Value| JsonText::new(&sorted(schema));
    let parameters = functions.0.get(&spec.parameters, write)?;
    JsonText::new(&Function {
        kind: "function",
        function: Definition {
            name: &spec.name,
            description: &spec.description,
            parameters: &parameters,
        },
    })
}

fn no_web_search() -> Error {
    let text = "Web search is not supported by the Azure OpenAI Chat Completions API. Use OpenAiChatClient (Responses API) for web \
                search support on Azure.";
    Error::new(ErrorKind::InvalidValue, text)
}
