//! A right of one run does not stay for the next one.

use agent_framework_core::{AgentExt, ChatOptions, Session};
use agent_framework_testkit::in_time;
use serde_json::json;

use crate::fake::{FakeClaude, Script, turn};

/// The program of the caller lives longer than a run, and the runs can belong to two people.
#[tokio::test]
#[ignore = "T8: a permission mode of one run stays in the program of the caller for all later runs"]
async fn a_permission_mode_ends_with_its_run() {
    let turns = [turn("One.", "s-1"), turn("Two.", "s-1")];
    let fake = FakeClaude::default().then(Script::new(turns));
    let client = fake.client();
    let agent = fake.builder().client(client.clone()).build().unwrap();
    let session = Session::new();
    let options = ChatOptions {
        extra: [("permission_mode".to_owned(), "bypassPermissions".into())]
            .into_iter()
            .collect(),
        ..ChatOptions::default()
    };
    in_time(agent.run("one").session(&session).options(options))
        .await
        .unwrap();
    in_time(agent.run("two").session(&session)).await.unwrap();
    assert_eq!(fake.commands().len(), 1, "both runs use one program");
    assert_eq!(fake.prompts().len(), 2);
    let modes = fake.requests("set_permission_mode");
    client.disconnect().await;
    let last = modes.last().unwrap();
    assert_ne!(last["mode"], json!("bypassPermissions"), "{modes:?}");
}
