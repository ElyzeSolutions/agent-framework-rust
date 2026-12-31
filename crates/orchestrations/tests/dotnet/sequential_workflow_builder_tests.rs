//! `SequentialWorkflowBuilderTests.cs`

use agent_framework_core::types::AgentResponse;
use agent_framework_orchestrations::SequentialBuilder;

use crate::common::{done, echo, outputs, pairs, streamed};
use crate::helpers::double_echo;

/// Each agent hears everything that was said before it. A second run of the same workflow starts again.
#[tokio::test]
async fn test_sequential_workflow_builder_agents_run_in_order_async() {
    for count in 1..=5 {
        let names: Vec<String> = (1..=count).map(|one| format!("agent{one}")).collect();
        let agents = names.iter().map(|name| double_echo(name));
        let builder = SequentialBuilder::new(agents).output_from_all();
        let workflow = builder.build().unwrap();
        let mut heard = "abc".to_owned();
        let mut said = Vec::new();
        for name in &names {
            let answer = format!("{name}{heard}{heard}");
            heard.push_str(&answer);
            said.push((name.as_str(), answer));
        }
        let expected: Vec<_> = said.iter().map(|(name, one)| (*name, &**one)).collect();
        for _ in 0..3 {
            let events = streamed(workflow.run("abc".to_owned())).await;
            assert_eq!(outputs(&events), pairs(&expected));
            let result = done(workflow.run("abc".to_owned())).await;
            let authors = result.outputs::<AgentResponse>().into_iter();
            let authors: Vec<_> = authors
                .filter_map(|one| one.messages[0].author_name.clone())
                .collect();
            assert_eq!(authors, names);
        }
    }
}

#[test]
fn test_sequential_workflow_builder_with_description_propagates_to_workflow() {
    let builder = SequentialBuilder::new([echo("agent1")]);
    let builder = builder.description("describes the sequential pipeline");
    let workflow = builder.build().unwrap();
    let expected = Some("describes the sequential pipeline");
    assert_eq!(workflow.description(), expected);
}
