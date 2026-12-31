//! Builds the agent of a scenario with the public interface of the framework.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_agent::{ChatAgent, SessionHistory};
use agent_framework_core::types::Error;
use agent_framework_core::{ChatClient, Compaction, Environment, History, MiddlewareSet};
use agent_framework_engine::LoopConfig;
use agent_framework_harness::approval::ToolApproval;
use agent_framework_mcp::McpServer;
use agent_framework_openai::client::OpenAiChatClient;
use versus::Agent;

use crate::middleware::{ScriptedContext, add};
use crate::options::{chat_options, loop_config, read};
use crate::tools::ToolLog;
use crate::{Failure, compaction, tools};

const MODEL: &str = "test-model";
const SUMMARY_MODEL: &str = "test-summary-model";
/// No scenario hangs when the server forgets an answer.
const LONGEST_SILENCE: Duration = Duration::from_secs(20);

fn client(model: &str, url: &str) -> Result<OpenAiChatClient, Error> {
    OpenAiChatClient::builder()
        .environment(Environment::empty())
        .base_url(format!("{url}/v1"))
        .api_key("test-key")
        .model(model)
        .timeout(LONGEST_SILENCE)
        .build()
}

/// A new agent, with new clients and new tools. Nothing of an older one lives on in it.
pub(crate) fn build(spec: &Agent, url: &str, log: &ToolLog) -> Result<ChatAgent, Failure> {
    let failed = |error: Error| error.to_string();
    let mut config = LoopConfig::default();
    loop_config(&spec.function_invocation, &mut config)?;
    let mut options = chat_options(&spec.options)?;
    if spec.history != versus::History::None && options.store.is_none() {
        options.store = Some(spec.history == versus::History::Service);
    }
    let mut visible = Vec::new();
    for tool in &spec.tools {
        let built = match &tool.agent {
            None => tools::build(tool, log)?,
            Some(inner) => {
                let inner = build(inner, url, log)?.to_tool();
                let inner = inner.name(&tool.name).description(&tool.description);
                inner.build().map_err(failed)?
            }
        };
        if tool.hidden {
            config.host_tools.push(built);
        } else {
            visible.push(built);
        }
    }

    let mut builder = ChatAgent::builder(client(MODEL, url).map_err(failed)?)
        .options(&options)
        .tool_loop(|own| *own = config)
        .save_each_call(spec.history_after_each_model_call)
        .record_tools(true);
    if let Some(name) = &spec.name {
        builder = builder.name(name.as_str());
    }
    if let Some(instructions) = &spec.instructions {
        builder = builder.instructions(instructions.as_str());
    }

    let summaries: Arc<dyn ChatClient> = Arc::new(client(SUMMARY_MODEL, url).map_err(failed)?);
    if let Some(spec) = &spec.compaction {
        let built = compaction::build(spec, &summaries).map_err(failed)?;
        visible.extend(built.tool);
        builder = builder.compaction(Compaction {
            strategy: Some(built.strategy),
            tokenizer: None,
        });
    }
    builder = builder.tools(visible);

    for server in &spec.mcp {
        let server = McpServer::http(&server.name, format!("{url}/mcp/{}", server.name));
        builder = builder.tool_source(server.build().map_err(failed)?);
    }
    if spec.history == versus::History::Memory {
        let mut store = SessionHistory::new();
        for (name, value) in &spec.history_settings {
            match name.as_str() {
                "skip_excluded" if read(value)? => store = store.skip_excluded(),
                "skip_excluded" => {}
                other => return Err(format!("the history has no setting {other}")),
            }
        }
        builder = builder.provider(History::new(store));
    }
    if let Some(stored) = &spec.stored_history_compaction {
        builder = builder.provider(compaction::of_history(stored, &summaries).map_err(failed)?);
    }
    for (place, context) in spec.context.iter().enumerate() {
        builder = builder.provider(ScriptedContext::new(place, context, log)?);
    }
    let mut middleware = MiddlewareSet::new();
    if let Some(standing) = &spec.standing_approvals {
        let approved = standing.auto_approve.clone();
        let approval = ToolApproval::new().approve_if(move |call| approved.contains(&call.name));
        middleware = middleware.with_agent(approval);
    }
    let middleware = spec.middleware.iter().fold(middleware, add);
    builder.middleware(middleware).build().map_err(failed)
}
