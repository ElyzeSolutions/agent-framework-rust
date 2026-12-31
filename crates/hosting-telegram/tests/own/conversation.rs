//! What a person sees, and whose session it is.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::{Content, Error, ErrorKind, Result};
use agent_framework_hosting::{AgentState, RecentSessions};
use agent_framework_hosting_telegram::{
    ChatRule, CommandReply, TelegramBot, TelegramLimits, TelegramServer,
};
use agent_framework_testkit::{
    Act, ActingAgent, FakeTransport, HttpReply, Logs, agent_update, text_updates,
};
use http::StatusCode;
use serde_json::json;
use tokio::sync::Semaphore;

use crate::site::{ANA, BEN, BOT, GROUP, SECRET, Site, good, refuses, says, sends, telegram};

const SORRY: &str = "Sorry, something went wrong. Please try again.";

#[tokio::test]
async fn the_answer_grows_in_one_message() {
    let site = Site::new(ActingAgent::streaming(&["Hel", "lo"]));
    let calls = site.finish(&says(1, ANA, ANA, "hi")).await;
    assert_eq!(
        calls,
        [
            "sendMessage ...",
            "editMessageText Hel",
            "editMessageText Hello"
        ]
    );
    let expected = json!({"chat_id": ANA, "message_id": 1000, "text": "Hello"});
    assert_eq!(site.methods.bodies()[2], expected);
    assert_eq!(site.agent.inputs(), [["hi"]]);
}

#[tokio::test]
async fn an_answer_stays_in_its_topic() {
    let photo = Content::uri("https://example.com/a.png", Some("image/png")).unwrap();
    let agent = ActingAgent::new(Act::Stream(vec![agent_update(None, vec![photo])]));
    let site = Site::new(agent);
    let topic = json!({"text": "hi", "message_thread_id": 7, "is_topic_message": true});
    let calls = site.finish(&sends(1, GROUP, ANA, &topic)).await;
    assert_eq!(
        calls,
        [
            "sendMessage ...",
            "deleteMessage",
            "sendPhoto https://example.com/a.png"
        ]
    );
    let bodies = site.methods.bodies();
    assert_eq!(bodies[0]["message_thread_id"], 7);
    assert_eq!(bodies[2]["message_thread_id"], 7);
}

/// The id of the session of each run, in the order of the texts.
fn sessions(site: &Site) -> Vec<String> {
    let mut runs: Vec<_> = site.agent.requests();
    runs.sort_by_key(|run| run.input[0].text());
    let id =
        |run: &agent_framework_core::RunRequest| run.session.as_ref().unwrap().id().to_string();
    runs.iter().map(id).collect()
}

#[tokio::test]
async fn a_session_belongs_to_a_person_in_a_chat() {
    let site = Site::new(ActingAgent::saying("ok"));
    let topic = json!({"text": "5", "message_thread_id": 7, "is_topic_message": true});
    // A reply in a chat without topics has this id too.
    let thread = json!({"text": "6", "message_thread_id": 8});
    let button = json!({
        "id": "c",
        "from": {"id": BEN, "is_bot": false},
        "data": "4",
        "message": {"chat": {"id": GROUP, "type": "supergroup"}, "from": {"id": 123, "is_bot": true}},
    });
    let updates = [
        says(1, GROUP, ANA, "1"),
        says(2, GROUP, BEN, "2"),
        says(3, ANA, ANA, "3"),
        json!({"update_id": 4, "callback_query": button}),
        sends(5, GROUP, ANA, &topic),
        sends(6, GROUP, ANA, &thread),
    ];
    for update in updates {
        assert_eq!(site.update(&update).await, 200);
    }
    let calls = site.closed().await;
    assert!(calls.contains(&"answerCallbackQuery".to_owned()));
    let ids = sessions(&site);
    assert_eq!(ids.len(), 6);
    assert_eq!(ids[1], ids[3], "the person who pressed the button counts");
    assert_eq!(ids[0], ids[5]);
    let different: std::collections::HashSet<_> = ids.iter().collect();
    assert_eq!(different.len(), 4);
}

#[tokio::test]
async fn a_person_never_reads_an_error() {
    let logs = Logs::start();
    let error = || Error::new(ErrorKind::ChatClient, "key sk-1 of host db-7 is wrong");
    let agent = ActingAgent::new(Act::Break(vec![], error()))
        .then(Act::Break(text_updates("m", &["Half"]), error()))
        .then(Act::Panic);
    let site = Site::new(agent);
    for (id, end) in [
        (1, vec!["sendMessage ...", "editMessageText"]),
        (
            2,
            vec!["sendMessage ...", "editMessageText Half", "sendMessage"],
        ),
        (3, vec!["sendMessage ...", "editMessageText"]),
    ] {
        let before = site.calls().len();
        assert_eq!(site.update(&says(id, ANA, ANA, "private words")).await, 200);
        site.until(|site| {
            site.calls()
                .iter()
                .skip(before)
                .any(|call| call.ends_with(SORRY))
        })
        .await;
        let last = format!("{} {SORRY}", end.last().unwrap());
        let calls = site.calls().split_off(before);
        assert_eq!(calls[..end.len() - 1], end[..end.len() - 1]);
        assert_eq!(calls[end.len() - 1..], [last]);
    }
    let all = logs.texts().join("\n") + &site.calls().join("\n");
    for secret in ["sk-1", "db-7", "private words", "777"] {
        assert!(!all.contains(secret), "{secret}: {all}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_run_ends_at_its_time() {
    let agent = ActingAgent::new(Act::Wait(text_updates("m", &["Half"])));
    let site = Site::with(agent, telegram(), |builder| {
        builder.limits(TelegramLimits {
            run_time: Duration::from_secs(5),
            ..TelegramLimits::default()
        })
    });
    let calls = site.finish(&says(1, ANA, ANA, "hi")).await;
    assert_eq!(calls.last().unwrap(), &format!("sendMessage {SORRY}"));
    assert!(calls.contains(&"editMessageText Half".to_owned()));
    assert_eq!(site.agent.open_runs(), 0);
}

#[tokio::test(start_paused = true)]
async fn a_closed_server_stops_its_runs_and_takes_no_update() {
    let site = Site::new(ActingAgent::new(Act::Wait(vec![])));
    assert_eq!(site.update(&says(1, ANA, ANA, "hi")).await, 200);
    site.agent.until_open(1).await;
    let close = || site.server.close(Duration::from_secs(5));
    // Two at the same time, and a later one.
    tokio::join!(close(), close());
    close().await;
    assert_eq!(site.agent.open_runs(), 0);
    assert_eq!(
        site.calls().last().unwrap(),
        &format!("editMessageText {SORRY}")
    );
    assert_eq!(site.update(&says(2, ANA, ANA, "hi")).await, 429);
}

#[tokio::test]
async fn commands_go_to_their_bot() {
    let agent = ActingAgent::saying("ok");
    let site = Site::with(agent, telegram(), |builder| {
        builder.commands(|command, origin| async move {
            match command.as_str() {
                "/who" => Ok(CommandReply::Say(origin.user_id.to_string())),
                "/new" => Ok(CommandReply::NewSession("New.".to_owned())),
                "/bad" => Err(Error::other("host db-7")),
                _ => Ok(CommandReply::Ask),
            }
        })
    });
    let mut done = 0;
    for (id, text) in [
        (1, "/who@other_bot"),
        (2, "/who@My_Bot"),
        (3, "/bad"),
        (4, "/ask@my_bot me"),
        (5, "/new"),
        (6, "again"),
    ] {
        assert_eq!(site.update(&says(id, ANA, ANA, text)).await, 200);
        done += usize::from(id > 1);
        // One message for each command, and the end of the answer of the agent.
        site.until(|site| {
            let calls = site.calls();
            let is_end = |call: &&String| !call.starts_with("getMe") && !call.ends_with("...");
            calls.iter().filter(is_end).count() == done
        })
        .await;
    }
    let calls = site.closed().await;
    let sorry = format!("sendMessage {SORRY}");
    let expected = [
        "getMe",
        "sendMessage 777",
        sorry.as_str(),
        "sendMessage ...",
        "editMessageText ok",
        "sendMessage New.",
        "sendMessage ...",
        "editMessageText ok",
    ];
    assert_eq!(calls, expected);
    assert_eq!(site.agent.inputs(), [["/ask@my_bot me"], ["again"]]);
    let runs = |run: &agent_framework_core::RunRequest| {
        run.session.as_ref().unwrap().get::<u64>("runs").unwrap()
    };
    let runs: Vec<_> = site.agent.requests().iter().map(runs).collect();
    assert_eq!(runs, [Some(1), Some(1)], "the second session is a new one");
    let ids = sessions(&site);
    assert_ne!(ids[0], ids[1], "a history outside of the agent uses the id");
}

fn with_file(size: u64) -> FakeTransport {
    let file = json!({"ok": true, "result": {"file_path": "a/b.pdf", "file_size": size}});
    let rest = good();
    FakeTransport::new().otherwise(HttpReply::decide(move |request| {
        if request.path == "getFile" {
            HttpReply::json(&file)
        } else {
            rest.clone()
        }
    }))
}

#[tokio::test]
async fn a_file_reaches_the_agent_or_the_person_learns_it() {
    let files = FakeTransport::new().otherwise(HttpReply::status(StatusCode::OK, "abc"));
    let document = json!({"document": {"file_id": "d", "mime_type": "application/pdf"}});
    let update = sends(1, ANA, ANA, &document);
    let agent = ActingAgent::saying("ok");
    let site = Site::with_files(agent.clone(), with_file(3), files.clone(), |builder| {
        builder
    });
    site.finish(&update).await;
    let request = agent.requests().remove(0);
    let media = request.input[0].contents[0].as_media().unwrap();
    assert_eq!(media.uri, "data:application/pdf;base64,YWJj");

    let site = Site::with_files(agent.clone(), with_file(1 << 30), files, |builder| builder);
    let calls = site.finish(&update).await;
    assert_eq!(
        calls,
        ["getFile".to_owned(), format!("sendMessage {SORRY}")]
    );
    // A sticker has nothing for an agent, and nobody waits for an answer.
    let site = Site::new(agent.clone());
    let sticker = json!({"sticker": {"file_id": "s"}});
    assert_eq!(site.finish(&sends(2, ANA, ANA, &sticker)).await.len(), 0);
    assert_eq!(agent.requests().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn the_last_text_always_comes() {
    // Telegram wants a pause after the first change.
    let methods = FakeTransport::new()
        .reply(good())
        .reply(refuses(429, "Too Many Requests", Some(9)))
        .otherwise(good());
    let site = Site::with(ActingAgent::streaming(&["Hel", "lo"]), methods, |builder| {
        builder
    });
    let calls = site.finish(&says(1, ANA, ANA, "hi")).await;
    assert_eq!(
        calls,
        [
            "sendMessage ...",
            "editMessageText Hel",
            "editMessageText Hello"
        ]
    );
}

#[tokio::test]
async fn wrong_marks_leave_a_plain_text() {
    let methods = FakeTransport::new().otherwise(HttpReply::decide({
        let rest = good();
        move |request| {
            let body: serde_json::Value = serde_json::from_slice(&request.body).unwrap();
            if body.get("parse_mode").is_some() {
                refuses(400, "Bad Request: can't parse entities", None)
            } else {
                rest.clone()
            }
        }
    }));
    let agent = ActingAgent::saying("<b>open");
    let site = Site::with(agent, methods, |builder| builder.parse_mode("HTML"));
    let calls = site.finish(&says(1, ANA, ANA, "hi")).await;
    assert_eq!(calls.last().unwrap(), "editMessageText <b>open");
    let bodies = site.methods.bodies();
    assert!(bodies.last().unwrap().get("parse_mode").is_none());
    assert!(!calls.iter().any(|call| call.ends_with(SORRY)));
}

#[tokio::test]
async fn a_photo_that_telegram_cannot_load_is_not_silent() {
    let photo = Content::uri("https://example.com/a.png", Some("image/png")).unwrap();
    let agent = ActingAgent::new(Act::Stream(vec![agent_update(None, vec![photo])]));
    let rest = good();
    let methods = FakeTransport::new().otherwise(HttpReply::decide(move |request| {
        if request.path == "sendPhoto" {
            refuses(400, "Bad Request: failed to get HTTP URL content", None)
        } else {
            rest.clone()
        }
    }));
    let site = Site::with(agent, methods, |builder| builder);
    let calls = site.finish(&says(1, ANA, ANA, "hi")).await;
    assert_eq!(calls.last().unwrap(), &format!("sendMessage {SORRY}"));
}

#[tokio::test]
async fn messages_of_one_person_run_one_after_the_other() {
    let site = Site::new(ActingAgent::saying("ok"));
    for id in 1..=4 {
        assert_eq!(site.update(&says(id, ANA, ANA, "x")).await, 200);
    }
    site.closed().await;
    let last = site.agent.requests().pop().unwrap().session.unwrap();
    assert_eq!(last.get::<u64>("runs").unwrap(), Some(4));
}

/// The command for a new conversation is the only way out, so it must work.
#[tokio::test]
async fn a_conversation_that_is_too_long_can_start_from_new() {
    let sessions = Arc::new(RecentSessions::default().session_bytes(300));
    let agent = ActingAgent::new(Act::decide(|request| {
        let session = request.session.as_ref().unwrap();
        session.set("note", "x".repeat(300));
        Act::say("long")
    }));
    let agent = agent.then(Act::say("ok"));
    let state = AgentState::new(agent.clone()).sessions(sessions);
    let methods = telegram();
    let files = Arc::new(FakeTransport::new());
    let bot = TelegramBot::with_transports(BOT, Arc::new(methods.clone()), files);
    let builder = TelegramServer::builder(state, bot, SECRET.into(), ChatRule::chats([ANA]));
    let builder = builder.commands(async |_, _| Ok(CommandReply::NewSession("New.".to_owned())));
    let site = Site {
        agent,
        methods,
        server: builder.build().unwrap(),
    };

    let sorry = format!("sendMessage {SORRY}");
    for (id, text, end) in [
        (1, "hi", "editMessageText long"),
        (2, "more", &sorry),
        (3, "/new", "sendMessage New."),
        (4, "again", "editMessageText ok"),
    ] {
        assert_eq!(site.update(&says(id, ANA, ANA, text)).await, 200);
        site.until(|site| site.calls().last().is_some_and(|call| call == end))
            .await;
    }

    assert_eq!(site.agent.inputs(), [["hi"], ["again"]]);
}

/// The function of the program never comes back. The next message of this chat must not wait for it.
#[tokio::test(start_paused = true)]
async fn a_run_without_an_agent_leaves_its_chat() {
    let state = AgentState::from_factory_each_time("agent", || {
        std::future::pending::<Result<ActingAgent>>()
    });
    let methods = telegram();
    let bot = TelegramBot::with_transports(
        BOT,
        Arc::new(methods.clone()),
        Arc::new(FakeTransport::new()),
    );
    let chats = ChatRule::chats([ANA]);
    let builder = TelegramServer::builder(state.clone(), bot, SECRET.into(), chats);
    let builder = builder.limits(TelegramLimits {
        run_time: Duration::from_secs(5),
        ..TelegramLimits::default()
    });
    let site = Site {
        agent: ActingAgent::saying("nobody calls it"),
        methods,
        server: builder.build().unwrap(),
    };

    site.finish(&says(1, ANA, ANA, "hi")).await;

    assert_eq!(state.busy_sessions(), 0);
}

#[tokio::test]
async fn one_person_in_several_topics_cannot_take_all_places() {
    let hold = Arc::new(Semaphore::new(0));
    let held = Act::Gate(vec![], Arc::clone(&hold), Box::new(Act::say("hi")));
    let limits = TelegramLimits {
        runs: 3,
        waiting: 2,
        ..TelegramLimits::default()
    };
    let site = Site::with(ActingAgent::new(held), telegram(), |builder| {
        builder.limits(limits)
    });
    for topic in 1..=5 {
        let place = json!({"text": "a", "message_thread_id": topic, "is_topic_message": true});
        site.update(&sends(topic, GROUP, ANA, &place)).await;
    }
    // Her private chat counts too.
    site.update(&says(6, ANA, ANA, "a")).await;
    let status = site.update(&says(7, GROUP, BEN, "b")).await;
    hold.add_permits(10);
    site.closed().await;

    assert_eq!(status, 200);
    let mut inputs = site.agent.inputs().concat();
    inputs.sort_unstable();
    assert_eq!(inputs, ["a", "a", "b"]);
}

/// Telegram can name any number of seconds. After a pause that no clock can show, only the last text comes.
#[tokio::test]
async fn a_pause_without_an_end_stops_only_the_changes() {
    let methods = FakeTransport::new()
        .reply(good())
        .reply(refuses(429, "Too Many Requests", Some(u64::MAX)))
        .otherwise(good());
    let agent = ActingAgent::streaming(&["Hel", "lo", "!"]);
    let site = Site::with(agent, methods, |builder| {
        builder.limits(TelegramLimits {
            interval: Duration::ZERO,
            ..TelegramLimits::default()
        })
    });
    let calls = site.finish(&says(1, ANA, ANA, "hi")).await;
    assert_eq!(
        calls,
        [
            "sendMessage ...",
            "editMessageText Hel",
            "editMessageText Hello!"
        ]
    );
}

/// In a group the time between two changes is three times as long.
#[tokio::test]
async fn a_server_can_show_only_the_first_and_the_last_text() {
    let agent = ActingAgent::streaming(&["Hel", "lo", "!"]);
    let site = Site::with(agent, telegram(), |builder| {
        builder.limits(TelegramLimits {
            interval: Duration::MAX,
            ..TelegramLimits::default()
        })
    });
    let calls = site.finish(&says(1, GROUP, ANA, "hi")).await;
    assert_eq!(
        calls,
        [
            "sendMessage ...",
            "editMessageText Hel",
            "editMessageText Hello!"
        ]
    );
}
