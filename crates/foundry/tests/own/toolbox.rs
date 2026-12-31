//! What a toolbox never shows.

use agent_framework_core::{Environment, Values};
use agent_framework_foundry::FoundryToolbox;
use agent_framework_foundry::toolbox::HostedRequest;

use crate::answers::run;
use crate::foundry::Tokens;

#[test]
fn a_call_id_that_cannot_be_in_a_header_is_not_shown() {
    let request = HostedRequest::new().user("ann").call("private\nid");
    let shown = format!("{request:?}");
    assert!(
        !shown.contains("private") && !shown.contains("ann"),
        "{shown}"
    );
    let toolbox = FoundryToolbox::builder(Tokens::default());
    let toolbox = toolbox.environment(Environment::empty());
    let toolbox = toolbox.endpoint("https://h.services.ai.azure.com/toolboxes/tb/mcp");
    let toolbox = toolbox.build().unwrap();
    let values = Values::new().with(request);
    let error = run(async { toolbox.connect(&values).await }).unwrap_err();
    assert!(error.message().contains("call id"), "{error}");
    assert!(!format!("{error:?}").contains("private"), "{error:?}");
}
