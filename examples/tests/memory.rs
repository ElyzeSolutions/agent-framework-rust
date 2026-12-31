use agent_framework_testkit::{FakeClient, in_time};

use super::*;

#[tokio::test]
async fn the_model_learns_the_name_after_the_person_said_it() {
    let model = FakeClient::default();
    in_time(talk(Arc::new(model.clone()))).await.unwrap();

    let requests = model.requests();
    let told: Vec<_> = requests
        .iter()
        .map(|request| format!("{:?}", request.options.instructions))
        .collect();
    assert_eq!(told.len(), 3);
    assert!(told[0].contains("Ask for the user's name."));
    assert!(told[1].contains("Ask for the user's name."));
    assert!(told[2].contains("The user's name is Alice."));
}

#[test]
fn a_name_ends_at_the_first_other_sign() {
    assert_eq!(
        name_in("Hi, my name is Zoë. And yours?").as_deref(),
        Some("Zoë")
    );
    assert_eq!(name_in("My name is "), None);
    assert_eq!(name_in("What is my name?"), None);
}
