//! Which updates reach the agent.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_hosting::AgentState;
use agent_framework_hosting_telegram::{
    ChatRule, RecentUpdates, SeenUpdates, TelegramBot, TelegramLimits, TelegramServer,
};
use agent_framework_testkit::{Act, ActingAgent, FakeTransport, Logs};
use serde_json::json;
use tokio::sync::Semaphore;

use crate::site::{ANA, BEN, BOT, GROUP, SECRET, Site, says, sends, telegram};

fn limits(change: impl FnOnce(&mut TelegramLimits)) -> TelegramLimits {
    let mut limits = TelegramLimits::default();
    change(&mut limits);
    limits
}

#[test]
fn without_a_secret_there_is_no_server() {
    let build = |secret: &str, limits: TelegramLimits| {
        let transport = Arc::new(FakeTransport::new());
        let bot =
            TelegramBot::with_transports(BOT, Arc::<FakeTransport>::clone(&transport), transport);
        let state = AgentState::new(ActingAgent::saying("hi"));
        let builder = TelegramServer::builder(state, bot, secret.into(), ChatRule::chats([1]));
        builder.limits(limits).build()
    };
    for secret in ["", " ", "a b", "ä", "a\n", "x".repeat(257).as_str()] {
        let error = build(secret, TelegramLimits::default()).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
    }
    let server = build("abcdef-42", TelegramLimits::default()).unwrap();
    assert!(!format!("{server:?}").contains("abcdef-42"));
    build("a", limits(|limits| limits.runs = 0)).unwrap_err();
}

#[tokio::test]
async fn only_the_right_secret_counts() {
    let site = Site::new(ActingAgent::saying("hi"));
    let update = says(1, ANA, ANA, "hello").to_string();
    let longer = format!("{SECRET}x");
    let wrong = [
        None,
        Some(""),
        Some("webhook-secret_2"),
        Some(&SECRET[1..]),
        Some(&longer),
    ];
    for secret in wrong {
        let (status, body) = site.post(secret, update.clone()).await;
        assert_eq!(status, 401, "{secret:?}");
        assert!(!body.contains(SECRET));
        // The body is not read, so its size does not matter.
        assert_eq!(site.post(secret, "x".repeat(2 << 20)).await.0, 401);
    }
    assert_eq!(site.closed().await.len(), 0);
    assert_eq!(site.agent.requests().len(), 0);
}

#[tokio::test]
async fn a_wrong_body_is_refused() {
    let site = Site::new(ActingAgent::saying("hi"));
    for body in ["", "{", "[]", "{}", r#"{"update_id": "1"}"#] {
        let (status, answer) = site.post(Some(SECRET), body).await;
        assert_eq!(status, 400, "{body}: {answer}");
    }
    let long = format!("{{\"update_id\": 1, \"x\": \"{}\"}}", "x".repeat(1 << 20));
    assert_eq!(site.post(Some(SECRET), long).await.0, 413);
}

#[tokio::test]
async fn only_people_in_allowed_chats_reach_the_agent() {
    let site = Site::new(ActingAgent::saying("hi"));
    let bot = json!({"text": "x", "from": {"id": ANA, "is_bot": true}});
    let channel = json!({"text": "x", "sender_chat": {"id": GROUP}});
    let button =
        json!({"id": "c", "from": {"id": BEN}, "data": "x", "message": {"chat": {"id": BEN}}});
    let updates = [
        // The ids of people and chats that nobody allowed.
        says(1, BEN, BEN, "x"),
        says(2, -666, ANA, "x"),
        json!({"update_id": 3, "callback_query": button}),
        // No person.
        sends(4, ANA, ANA, &bot),
        sends(5, GROUP, ANA, &channel),
        json!({"update_id": 6, "channel_post": {"chat": {"id": GROUP}, "text": "x"}}),
        json!({"update_id": 7, "message": {"chat": {"id": GROUP}, "text": "x"}}),
        json!({"update_id": 8}),
    ];
    for update in updates {
        assert_eq!(site.update(&update).await, 200, "{update}");
    }
    assert_eq!(site.closed().await.len(), 0);
    assert_eq!(site.agent.requests().len(), 0);
}

#[tokio::test]
async fn the_rule_sees_the_person() {
    let rule = ChatRule::new(|origin| origin.user_id == ANA && !origin.is_private());
    let transport = telegram();
    let bot = TelegramBot::with_transports(BOT, Arc::new(transport.clone()), Arc::new(transport));
    let agent = ActingAgent::saying("hi");
    let state = AgentState::new(agent.clone());
    let server = TelegramServer::builder(state, bot, SECRET.into(), rule)
        .build()
        .unwrap();
    for (id, chat, person) in [(1, ANA, ANA), (2, GROUP, BEN), (3, GROUP, ANA)] {
        let update = says(id, chat, person, &id.to_string()).to_string();
        server
            .receive(Some(SECRET.as_bytes()), update.as_bytes())
            .await
            .unwrap();
    }
    server.close(Duration::from_mins(1)).await;
    assert_eq!(agent.inputs(), [["3"]]);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_update_runs_one_time() {
    let site = Site::new(ActingAgent::saying("hi"));
    let update = says(9, ANA, ANA, "hello");
    let all = (0..4).map(|_| site.update(&update));
    assert_eq!(futures_util::future::join_all(all).await, [200; 4]);
    site.closed().await;
    assert_eq!(site.agent.requests().len(), 1);
}

/// A store that waits for a permit and can fail.
struct Gate {
    open: Semaphore,
    fails: AtomicBool,
    ids: RecentUpdates,
}

impl SeenUpdates for Gate {
    fn claim(&self, bot_id: i64, update_id: i64) -> BoxFuture<'_, Result<bool>> {
        Box::pin(async move {
            let _permit = self.open.acquire().await.map_err(Error::other)?;
            if self.fails.load(Ordering::SeqCst) {
                return Err(Error::other("the database db-7 is down"));
            }
            self.ids.claim(bot_id, update_id).await
        })
    }
}

fn gate(permits: usize) -> Arc<Gate> {
    Arc::new(Gate {
        open: Semaphore::new(permits),
        fails: AtomicBool::new(false),
        ids: RecentUpdates::default(),
    })
}

#[tokio::test]
async fn a_failed_store_lets_telegram_try_again() {
    let logs = Logs::start();
    let gate = gate(1);
    let agent = ActingAgent::saying("hi");
    let site = Site::with(agent, telegram(), |builder| {
        builder.seen(Arc::<Gate>::clone(&gate))
    });
    let update = says(1, ANA, ANA, "hello");
    gate.fails.store(true, Ordering::SeqCst);
    let (status, body) = site.post(Some(SECRET), update.to_string()).await;
    assert_eq!(status, 500);
    let all = logs.texts().join("\n") + &body;
    assert!(!all.contains("db-7"), "{all}");
    gate.fails.store(false, Ordering::SeqCst);
    site.finish(&update).await;
    assert_eq!(site.agent.requests().len(), 1);
}

/// Telegram ends the connection after the store took the update. It does not come again, so it must run.
#[tokio::test]
async fn a_lost_connection_loses_no_update() {
    let gate = gate(0);
    let agent = ActingAgent::saying("hi");
    let site = Site::with(agent, telegram(), |builder| {
        builder.seen(Arc::<Gate>::clone(&gate))
    });
    let update = says(1, ANA, ANA, "hello").to_string();
    let receive = site
        .server
        .receive(Some(SECRET.as_bytes()), update.as_bytes());
    let ended = tokio::time::timeout(Duration::from_millis(20), receive).await;
    ended.unwrap_err();
    gate.open.add_permits(1);
    site.closed().await;
    assert_eq!(site.agent.requests().len(), 1);
}

#[tokio::test]
async fn a_full_server_asks_telegram_to_come_again() {
    let hold = Arc::new(Semaphore::new(0));
    let held = Act::Gate(vec![], Arc::clone(&hold), Box::new(Act::say("hi")));
    let few = limits(|limits| limits.runs = 1);
    let site = Site::with(ActingAgent::new(held), telegram(), |builder| {
        builder.limits(few)
    });
    assert_eq!(site.update(&says(1, ANA, ANA, "a")).await, 200);
    let second = says(2, GROUP, BEN, "b");
    assert_eq!(site.update(&second).await, 429);
    hold.add_permits(2);
    site.until(|site| site.agent.requests().len() == 1 && site.agent.open_runs() == 0)
        .await;
    while site.update(&second).await != 200 {
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    site.closed().await;
    assert_eq!(site.agent.inputs(), [["a"], ["b"]]);
}

#[tokio::test]
async fn one_person_cannot_take_all_places() {
    let hold = Arc::new(Semaphore::new(0));
    let held = Act::Gate(vec![], Arc::clone(&hold), Box::new(Act::say("hi")));
    let few = limits(|limits| {
        limits.runs = 3;
        limits.waiting = 2;
    });
    let site = Site::with(ActingAgent::new(held), telegram(), |builder| {
        builder.limits(few)
    });
    for id in 1..=5 {
        assert_eq!(site.update(&says(id, GROUP, ANA, "a")).await, 200);
    }
    assert_eq!(site.update(&says(6, GROUP, BEN, "b")).await, 200);
    hold.add_permits(10);
    site.closed().await;
    let mut inputs = site.agent.inputs().concat();
    inputs.sort_unstable();
    assert_eq!(inputs, ["a", "a", "b"]);
}

#[tokio::test]
async fn the_address_of_the_webhook_goes_out_with_the_secret() {
    let site = Site::new(ActingAgent::saying("hi"));
    let secret = "x".repeat(35);
    let token = format!("https://example.com/bot12:{secret}");
    for address in ["http://example.com", "", token.as_str()] {
        let error = site.server.register(address).await.unwrap_err();
        assert!(!format!("{error:?}").contains(&secret));
    }
    assert_eq!(site.calls().len(), 0);
    site.server
        .register("https://example.com/telegram")
        .await
        .unwrap();
    let expected = json!({
        "url": "https://example.com/telegram",
        "secret_token": SECRET,
        "allowed_updates": ["message", "edited_message", "callback_query"],
    });
    assert_eq!(site.methods.bodies(), [expected]);
}
