//! `OrchestrationTestHelpers.cs`

use std::sync::Arc;

use agent_framework_core::types::Message;
use agent_framework_testkit::ScriptedAgent;

/// An agent that says its name, and then all messages two times.
pub fn double_echo(name: &str) -> Arc<ScriptedAgent> {
    let own = name.to_owned();
    ScriptedAgent::new(name, move |_, request| {
        let heard: String = request.input.iter().map(Message::text).collect();
        Message::assistant(format!("{own}{heard}{heard}")).with_author(own.as_str())
    })
}
