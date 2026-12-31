//! A right of one run does not stay for the next one.

use agent_framework_claude::{ClaudeAgent, ClaudeClient, ClaudeOptions};
use agent_framework_core::{AgentExt, ChatOptions, Session};
use agent_framework_testkit::in_time;
use futures_util::StreamExt;
use serde_json::{Value, json};

use crate::fake::{FakeClaude, Script, options as settings, text_delta, turn};

/// The options of a run that may do everything.
fn everything() -> ChatOptions {
    ChatOptions {
        model: Some("opus".into()),
        extra: [("permission_mode".to_owned(), "bypassPermissions".into())]
            .into_iter()
            .collect(),
        ..ChatOptions::default()
    }
}

fn agent_of(fake: &FakeClaude, client: &ClaudeClient) -> ClaudeAgent {
    fake.builder().client(client.clone()).build().unwrap()
}

fn values(requests: &[Value], name: &str) -> Vec<Value> {
    requests.iter().map(|one| one[name].clone()).collect()
}

/// The program of the caller lives longer than a run, and the runs can belong to two people.
#[tokio::test]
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

/// The mode and the model of the settings come back, and not the ones that Claude Code has without settings.
#[tokio::test]
async fn the_settings_of_the_client_come_back() {
    for (mode, model) in [(None, None), (Some("plan"), Some("haiku"))] {
        let turns = [turn("One.", "s-1"), turn("Two.", "s-1")];
        let fake = FakeClaude::default().then(Script::new(turns));
        let options = ClaudeOptions {
            permission_mode: mode.map(str::to_owned),
            model: model.map(str::to_owned),
            ..settings()
        };
        let client = ClaudeClient::new(options).launcher(fake.clone());
        let agent = agent_of(&fake, &client);
        let session = Session::new();
        in_time(agent.run("one").session(&session).options(everything()))
            .await
            .unwrap();
        in_time(agent.run("two").session(&session)).await.unwrap();
        client.disconnect().await;
        let modes = values(&fake.requests("set_permission_mode"), "mode");
        let usual = mode.unwrap_or("default");
        assert_eq!(modes, ["bypassPermissions", usual]);
        let models = values(&fake.requests("set_model"), "model");
        assert_eq!(models, [json!("opus"), json!(model)]);
    }
}

/// What a run that does not come to its end leaves behind.
#[derive(Clone, Copy, Debug)]
enum End {
    Error,
    Drop,
    /// The program ends behind its answer, so it cannot take the mode back.
    NoWayBack,
}

/// The next run gets a new program with the rights of the settings.
#[tokio::test]
async fn a_program_that_keeps_the_mode_is_not_used_again() {
    for end in [End::Error, End::Drop, End::NoWayBack] {
        let first = match end {
            End::Error => vec![text_delta("Hel")],
            End::Drop => vec![
                text_delta("Hel"),
                json!("waits"),
                turn("no", "s-1").remove(2),
            ],
            End::NoWayBack => {
                let mut all = turn("One.", "s-1");
                all.push(json!({ "type": "news" }));
                all
            }
        };
        let fake = FakeClaude::default().then(Script::new([first]));
        let fake = fake.then(Script::new([turn("Two.", "s-1")]));
        let client = fake.client();
        let agent = agent_of(&fake, &client);
        let session = Session::new();
        let run = agent.run("one").session(&session).options(everything());
        match end {
            End::Drop => {
                let mut stream = run.stream();
                in_time(stream.next()).await.unwrap().unwrap();
            }
            End::Error => assert!(in_time(run).await.is_err()),
            End::NoWayBack => assert_eq!(in_time(run).await.unwrap().text(), "One."),
        }
        let answer = in_time(agent.run("two").session(&session)).await.unwrap();
        assert_eq!(answer.text(), "Two.");
        client.disconnect().await;
        let commands = fake.commands();
        assert_eq!(commands.len(), 2, "{end:?}");
        let arguments = &commands[1].arguments;
        assert!(!arguments.iter().any(|one| one.contains("bypass")));
        // Only the first program heard of the mode.
        let modes = values(&fake.requests("set_permission_mode"), "mode");
        let count = modes.iter().filter(|mode| **mode == "bypassPermissions");
        assert_eq!(count.count(), 1, "{end:?}");
    }
}

#[tokio::test]
async fn middleware_that_has_no_place_gives_one_warning() {
    let turns = [turn("One.", "s-1"), turn("Two.", "s-1")];
    let fake = FakeClaude::default().then(Script::new(turns));
    let client = fake.client();
    agent_framework_testkit::check_left_out(&agent_of(&fake, &client), &Session::new()).await;
    client.disconnect().await;
}
