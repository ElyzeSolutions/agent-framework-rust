use agent_framework_testkit::in_time;

use super::*;

#[tokio::test]
async fn the_text_goes_through_both_executors() {
    let workflow = text_workflow().unwrap();
    let result = in_time(workflow.run("hello world".to_owned()))
        .await
        .unwrap();
    assert_eq!(result.outputs::<String>(), ["DLROW OLLEH"]);
    assert!(
        workflow
            .drawing()
            .to_mermaid()
            .contains("upper_case --> reverse_text")
    );
}
