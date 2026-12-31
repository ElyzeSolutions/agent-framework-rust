use agent_framework_testkit::{FakeClient, answer, in_time, results, say};

use super::*;

/// The answer, the question to the person, and what the model got as the result of the tool.
async fn play(yes: bool) -> (String, String, String) {
    let arguments = r#"{"name": "Dentist", "date": "March 15th"}"#;
    let call = Content::function_call("1", "add_to_calendar", arguments);
    let model = FakeClient::new([answer(vec![call]), say("Done.")]);
    let asked = std::cell::RefCell::new(Vec::new());
    let work = add_event(Arc::new(model.clone()), |call| {
        asked.borrow_mut().push(call.to_owned());
        yes
    });
    let text = in_time(work).await.unwrap();
    let last = &model.requests()[1];
    let results = results(last.messages.visible());
    assert_eq!((asked.borrow().len(), results.len()), (1, 1));
    (text, asked.borrow()[0].clone(), results[0].1.to_owned())
}

#[tokio::test]
async fn the_tool_runs_after_a_yes() {
    let (text, asked, result) = play(true).await;
    assert_eq!(text, "Done.");
    assert!(
        asked.starts_with("add_to_calendar") && asked.contains("Dentist"),
        "{asked}"
    );
    assert_eq!(result, "Added 'Dentist' on March 15th");
}

#[tokio::test]
async fn the_tool_does_not_run_after_a_no() {
    let (_, _, result) = play(false).await;
    assert!(!result.contains("Added"), "{result}");
}
