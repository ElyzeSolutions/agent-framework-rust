use agent_framework_core::Tool;
use agent_framework_testkit::{FakeClient, in_time, say};

use super::*;

#[tokio::test]
async fn the_second_task_sees_the_plan_and_the_tools_of_the_harness() {
    let model = FakeClient::new([say("Day one: the market."), say("- [ ] the market")]);
    let answers = in_time(plan(Arc::new(model.clone()))).await.unwrap();
    assert_eq!(answers, ["Day one: the market.", "- [ ] the market"]);

    let last = &model.requests()[1];
    assert!(
        last.messages
            .visible()
            .any(|message| message.text() == "Day one: the market.")
    );
    let names: Vec<_> = last.options.tools.iter().map(Tool::name).collect();
    assert!(names.iter().any(|name| name.contains("todo")), "{names:?}");
}
