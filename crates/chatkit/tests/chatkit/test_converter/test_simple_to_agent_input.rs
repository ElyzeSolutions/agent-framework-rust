use super::*;

#[tokio::test]
async fn test_simple_to_agent_input_empty_list() {
    assert_eq!(simple_to_agent_input(&[]).await.unwrap(), []);
}

#[tokio::test]
async fn test_simple_to_agent_input_with_text() {
    let items = [user(vec![text("Test message")], Vec::new())];
    let messages = in_time(simple_to_agent_input(&items)).await.unwrap();
    assert_eq!(messages, [Message::user("Test message")]);
}
