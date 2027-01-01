//! A run ends at each of its steps and at each write. No later request may have a half of a call and its result.
//!
//! The answers come through real sockets, so these tests use the real clock. A clock that jumps while nothing is ready does not wait for
//! the system: a time limit can end before an answer that is on its way. The pauses of all tries take less than a second together.

use agent_framework_redis::RedisHistoryBuilder;
use agent_framework_testkit::{
    HistorySweep, SweptPlace, WriteTrouble, WriteTroubles, check_forgotten_calls,
};

use crate::support::Fake;
use crate::support::server::Trouble;
use crate::support::talk::builder;

/// A new server. `change` sets the limits of the history.
async fn place(
    change: impl Fn(RedisHistoryBuilder) -> RedisHistoryBuilder + 'static,
) -> SweptPlace {
    let fake = Fake::new().await;
    let troubles = WriteTroubles::default();
    let own = troubles.clone();
    fake.plan(move |command| {
        // The writes of a save are one transaction.
        let trouble = (command[0] == b"EXEC").then(|| own.next()).flatten();
        match trouble {
            None => Trouble::None,
            Some(WriteTrouble::NotWritten) => Trouble::BreakBefore,
            Some(WriteTrouble::LostAnswer) => Trouble::BreakAfter,
            Some(WriteTrouble::Silence) => Trouble::Silence,
        }
    });
    SweptPlace::new(&troubles, move || change(builder(&fake)).build().unwrap())
}

#[tokio::test]
async fn each_request_is_valid_with_all_messages() {
    let place = async || place(|all| all).await;
    HistorySweep::new(place).check().await;
    check_forgotten_calls(place).await;
}

/// The server keeps only the newest messages.
#[tokio::test]
async fn each_request_is_valid_when_the_server_keeps_few_messages() {
    for limit in [1, 3, 4, 6] {
        let sweep = HistorySweep::new(async || place(move |all| all.max_messages(limit)).await);
        sweep.agent(|agent| agent).check().await;
    }
}

/// The oldest message of a load can be anywhere: between a call and its result too.
#[tokio::test]
async fn each_request_is_valid_when_a_load_gives_few_messages() {
    for limit in [1, 2, 3, 4, 5, 6] {
        let sweep = HistorySweep::new(async || place(move |all| all.max_loaded(limit)).await);
        sweep.agent(|agent| agent).check().await;
    }
}
