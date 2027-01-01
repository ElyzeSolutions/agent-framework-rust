//! Many runs, and sandboxes that end.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use agent_framework_hyperlight::{
    AllowedDomain, HyperlightCodeActProvider, HyperlightOptions, SandboxError, Sandboxes,
};
use agent_framework_testkit::in_time;
use futures_util::future::join_all;

use crate::common::{
    Fake, TOO_LONG, compute, details, eventually, execute, numbers, provider, said, texts,
    with_time, with_tools,
};

fn sandbox_for(sandboxes: &Sandboxes, name: &str) -> HyperlightCodeActProvider {
    provider(sandboxes, with_tools(vec![numbers(name, |a, _| a)]))
}

fn drops(fake: &Fake) -> Vec<usize> {
    let events = fake.events().into_iter();
    let drops = events.filter(|event| event.step == "drop");
    drops.map(|event| event.sandbox).collect()
}

/// Each sandbox has memory of its own, so only some of them stay.
#[tokio::test]
async fn the_sandbox_that_nobody_used_for_the_longest_time_goes_away() {
    let fake = Fake::new(|_, _| Ok(said("")));
    let sandboxes = Sandboxes::with_kept(Arc::new(fake.clone()), 2);
    for name in ["a", "b", "a", "c"] {
        execute(&sandbox_for(&sandboxes, name).tool(), "code").await;
    }
    eventually(|| !drops(&fake).is_empty()).await;
    assert_eq!(drops(&fake), [2]);
    assert_eq!(sandboxes.ready(), 2);
    // `a` is still there.
    execute(&sandbox_for(&sandboxes, "a").tool(), "code").await;
    assert_eq!(fake.setups().len(), 3);
}

/// Runs in the queue of a sandbox that fails go to a new one. No run gets the error of another run.
#[tokio::test]
async fn a_failure_reaches_only_its_own_run() {
    let fake = Fake::new(|_, code| match code {
        "break" => Err(SandboxError::Failed("broken".to_owned())),
        _ => Ok(said("ok")),
    });
    let sandboxes = fake.sandboxes();
    let tool = provider(&sandboxes, HyperlightOptions::default()).tool();
    let codes = ["ok", "break", "ok", "break", "ok", "ok"];
    let answers = join_all(codes.map(|code| execute(&tool, code))).await;
    for (code, answer) in codes.iter().zip(&answers) {
        if *code == "ok" {
            assert_eq!(texts(answer), ["ok"]);
        } else {
            assert_eq!(details(answer), Some("Code execution failed."));
        }
    }
    assert_eq!(fake.codes().len(), codes.len());
}

/// A mistake in the sandbox ends only its own thread.
#[tokio::test]
async fn a_panic_in_the_sandbox_is_an_error() {
    let fake = Fake::new(|_, code| {
        assert_ne!(code, "panic", "a mistake in the library");
        Ok(said("ok"))
    });
    let sandboxes = fake.sandboxes();
    let tool = provider(&sandboxes, HyperlightOptions::default()).tool();
    let answer = execute(&tool, "panic").await;
    assert_eq!(details(&answer), Some("Code execution failed."));
    assert_eq!(texts(&execute(&tool, "next").await), ["ok"]);
    assert_eq!(fake.setups().len(), 2);
}

/// Runs that already wait still come to their end, and `close` waits for them.
#[tokio::test]
async fn close_waits_for_the_runs() {
    let fake = Fake::new(|_, _| {
        std::thread::sleep(Duration::from_millis(100));
        Ok(said("ok"))
    });
    let sandboxes = fake.sandboxes();
    let tool = provider(&sandboxes, HyperlightOptions::default()).tool();
    let close = async {
        eventually(|| !fake.codes().is_empty()).await;
        in_time(sandboxes.close()).await;
        assert_eq!(drops(&fake), [1]);
    };
    let (answer, ()) = tokio::join!(execute(&tool, "code"), close);
    assert_eq!(texts(&answer), ["ok"]);
}

/// The sandbox cannot be stopped while this computer works for it. Nobody waits for that: not the caller, and not the runs in the queue.
#[tokio::test]
async fn a_sandbox_that_does_not_stop_keeps_nobody() {
    let fake = Fake::new(|stage, code| {
        if code == "stuck" {
            stage.busy(Duration::from_secs(6));
        }
        Ok(said(format!("{code} in {}", stage.number)))
    });
    let sandboxes = fake.sandboxes();
    let tool = provider(&sandboxes, with_time(200, HyperlightOptions::default())).tool();
    let start = Instant::now();
    let next = async {
        eventually(|| !fake.codes().is_empty()).await;
        execute(&tool, "next").await
    };
    let (stuck, next) = tokio::join!(execute(&tool, "stuck"), next);
    assert_eq!(details(&stuck), Some(TOO_LONG));
    assert_eq!(texts(&next), ["next in 2"]);
    assert!(start.elapsed() < Duration::from_secs(4));
    // `close` waits until the memory of the first one is free again.
    in_time(sandboxes.close()).await;
    assert_eq!(drops(&fake).len(), 2);
    assert!(start.elapsed() >= Duration::from_secs(6));
}

/// The time of a run counts from the start of its sandbox, and nobody can stop a start or a way back.
#[tokio::test]
async fn a_sandbox_that_does_not_get_ready_keeps_nobody() {
    for slow in ["start", "save", "restore"] {
        let is_slow = AtomicBool::new(true);
        let fake = Fake::new(|stage, code| Ok(said(format!("{code} in {}", stage.number))));
        let fake = fake.before(move |_, step| {
            if step == slow && is_slow.swap(false, Ordering::SeqCst) {
                std::thread::sleep(Duration::from_secs(6));
            }
            Ok(())
        });
        let sandboxes = fake.sandboxes();
        let tool = provider(&sandboxes, with_time(200, HyperlightOptions::default())).tool();
        let start = Instant::now();
        assert_eq!(details(&execute(&tool, "stuck").await), Some(TOO_LONG));
        assert_eq!(texts(&execute(&tool, "next").await), ["next in 2"]);
        assert!(start.elapsed() < Duration::from_secs(4), "{slow}");
        in_time(sandboxes.close()).await;
        assert!(start.elapsed() >= Duration::from_secs(6), "{slow}");
    }
}

/// The next run sees nothing of the last one, so the state goes back before each run and not after it.
#[tokio::test]
async fn each_run_starts_from_the_saved_state() {
    let fake = Fake::new(|_, _| Ok(said("")));
    let sandboxes = fake.sandboxes();
    let tool = provider(&sandboxes, with_tools(vec![compute()])).tool();
    execute(&tool, "one").await;
    execute(&tool, "two").await;
    let expected = [
        "start", "warm_up", "save", "restore", "run", "restore", "run",
    ];
    assert_eq!(fake.steps(1), expected);
}

/// Work of this computer for the code can break a sandbox when it is stopped. The next run must not pay for that.
#[tokio::test]
async fn a_sandbox_that_cannot_go_back_is_replaced() {
    let restores = AtomicUsize::new(0);
    let fake =
        Fake::new(|stage, _| Ok(said(format!("in {}", stage.number)))).before(move |_, step| {
            if step == "restore" && restores.fetch_add(1, Ordering::SeqCst) == 1 {
                return Err(SandboxError::Failed("broken".to_owned()));
            }
            Ok(())
        });
    let sandboxes = fake.sandboxes();
    let tool = provider(&sandboxes, HyperlightOptions::default()).tool();
    for expected in ["in 1", "in 2", "in 2"] {
        assert_eq!(texts(&execute(&tool, "code").await), [expected]);
    }
    assert_eq!(drops(&fake), [1]);
    assert_eq!(sandboxes.ready(), 1);
}

/// A sandbox for one network must never serve another one.
#[tokio::test]
async fn rules_for_the_network_belong_to_the_sandbox() {
    let fake = Fake::new(|_, _| Ok(said("")));
    let sandboxes = fake.sandboxes();
    let provider = provider(&sandboxes, HyperlightOptions::default());
    let domain = AllowedDomain::new("example.com").unwrap();
    provider.add_allowed_domains([domain.clone()]);
    execute(&provider.tool(), "code").await;
    provider.add_allowed_domains([domain.with_methods(["GET"]).unwrap()]);
    execute(&provider.tool(), "code").await;
    provider.clear_allowed_domains();
    execute(&provider.tool(), "code").await;
    let count: Vec<_> = fake
        .setups()
        .iter()
        .map(|setup| setup.domains.len())
        .collect();
    assert_eq!(count, [1, 1, 0]);
}
