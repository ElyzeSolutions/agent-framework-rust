//! What a caller gets as the answer.

use agent_framework_a2a::Answers;

fn never() -> Answers {
    Answers::tasks_when(|_| async { Ok(false) })
}

#[test]
fn equals_return_message_are_equal() {
    assert_eq!(Answers::Messages, Answers::Messages);
}

#[test]
fn equals_return_task_are_equal() {
    assert_eq!(Answers::Tasks, Answers::Tasks);
    assert_eq!(Answers::Tasks, Answers::default());
}

#[test]
fn equals_different_modes_are_not_equal() {
    assert_ne!(Answers::Messages, Answers::Tasks);
    assert_ne!(Answers::Messages, never());
}

#[test]
fn to_string_returns_expected_values() {
    let names = [Answers::Messages, Answers::Tasks, never()].map(|one| one.to_string());
    assert_eq!(names, ["message", "task", "dynamic"]);
}

#[test]
fn equals_return_task_when_different_delegates_are_not_equal() {
    assert_ne!(never(), never());
}

#[test]
fn equals_return_task_when_same_delegate_are_equal() {
    let one = never();
    assert_eq!(one.clone(), one);
}
