//! The life of the sandboxes.

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use agent_framework_core::types::Content;
use agent_framework_hyperlight::{
    AllowedDomain, FileMount, HyperlightOptions, SandboxError, SandboxLimits,
};
use agent_framework_testkit::in_time;

use crate::common::{
    Fake, compute, details, eventually, execute, provider, said, texts, with_tools,
};
use crate::helpers::{Gate, files, start, usual, with_folder};

/// Checks that each sandbox only knows its own thread.
fn assert_own_threads(fake: &Fake) {
    for sandbox in 1..=fake.setups().len() {
        let mut events = fake.events();
        events.retain(|event| event.sandbox == sandbox);
        let threads: HashSet<_> = events.iter().map(|event| event.thread).collect();
        assert_eq!(threads.len(), 1, "{events:?}");
        assert!(!threads.contains(&thread::current().id()));
    }
}

#[tokio::test]
async fn test_execute_code_tool_executes_with_structured_content() {
    let domain = AllowedDomain::new("api.example.com").unwrap();
    let domain = domain.with_methods(["get"]).unwrap();
    let fake = usual();
    let options = HyperlightOptions {
        file_mounts: vec![FileMount::new("Cargo.toml", "fixtures/source.toml").unwrap()],
        allowed_domains: vec![domain.clone()],
        ..with_tools(vec![compute()])
    };
    let sandboxes = fake.sandboxes();
    let contents = execute(&provider(&sandboxes, options).tool(), "create-output").await;
    assert_eq!(contents[0].as_text(), Some("done\n"));
    assert_eq!(files(&contents).len(), 1);
    let setup = &fake.setups()[0];
    assert_eq!(setup.domains, [domain]);
    assert_eq!(setup.tools, ["compute"]);
}

#[tokio::test]
async fn test_execute_code_tool_failure_returns_error_content() {
    for (detailed_errors, text) in [(false, None), (true, Some("sandbox boom"))] {
        let options = HyperlightOptions {
            detailed_errors,
            ..HyperlightOptions::default()
        };
        let contents = execute(&provider(&usual().sandboxes(), options).tool(), "fail").await;
        assert_eq!(contents.len(), 1);
        assert_eq!(details(&contents), text);
        let is_shown = contents.iter().any(|content: &Content| {
            let json = serde_json::to_string(content).unwrap();
            json.contains("sandbox boom")
        });
        assert_eq!(is_shown, detailed_errors);
    }
}

#[tokio::test]
async fn test_execute_code_tool_retries_allowed_domains_with_urls_when_backend_rejects_host_targets()
 {
    let fake = usual().before(|stage, step| {
        let domains = &stage.setup.domains;
        if step == "warm_up"
            && domains
                .iter()
                .any(|domain| !domain.target().contains("://"))
        {
            let text = "invalid URL for network permission: ";
            return Err(SandboxError::NeedsAddresses(text.to_owned()));
        }
        Ok(())
    });
    let domain = AllowedDomain::new("127.0.0.1:8080").unwrap();
    let options = HyperlightOptions {
        allowed_domains: vec![domain.with_methods(["get"]).unwrap()],
        ..HyperlightOptions::default()
    };
    let sandboxes = fake.sandboxes();
    let contents = execute(&provider(&sandboxes, options).tool(), "ok").await;
    assert_eq!(texts(&contents), ["ok\n"]);
    let setups = fake.setups();
    let targets = |sandbox: usize| {
        let domains = setups[sandbox].domains.iter();
        let domains = domains.map(|domain| {
            assert_eq!(domain.methods().unwrap(), ["GET"]);
            domain.target()
        });
        domains.collect::<Vec<_>>()
    };
    assert_eq!(setups.len(), 2);
    assert_eq!(targets(0), ["127.0.0.1:8080"]);
    let both = ["http://127.0.0.1:8080", "https://127.0.0.1:8080"];
    assert_eq!(targets(1), both);
}

#[tokio::test]
async fn test_run_code_does_not_block_event_loop() {
    // The test has only one thread. It opens the gate while the code waits for it.
    let (entered, release) = (Gate::default(), Gate::default());
    let gates = (entered.clone(), release.clone());
    let fake = Fake::new(move |_, _| {
        gates.0.open();
        gates.1.wait();
        Ok(said("done\n"))
    });
    let tool = provider(&fake.sandboxes(), HyperlightOptions::default()).tool();
    let run = start(&tool, "code");
    eventually(|| entered.is_open()).await;
    release.open();
    assert_eq!(texts(&in_time(run).await.unwrap()), ["done\n"]);
}

#[tokio::test]
async fn test_sandbox_calls_are_pinned_to_owning_worker_thread() {
    let fake = usual();
    let sandboxes = fake.sandboxes();
    let tool = provider(&sandboxes, HyperlightOptions::default()).tool();
    let runs: Vec<_> = (0..8).map(|_| start(&tool, "ok")).collect();
    for run in runs {
        assert_eq!(texts(&in_time(run).await.unwrap()), ["ok\n"]);
    }
    assert_eq!(fake.setups().len(), 1);
    assert_eq!(fake.codes().len(), 8);
    assert_own_threads(&fake);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_sandbox_owner_thread_persists_across_dispatch_threads() {
    let fake = usual();
    let sandboxes = fake.sandboxes();
    let tool = provider(&sandboxes, HyperlightOptions::default()).tool();
    for _ in 0..5 {
        assert_eq!(texts(&start(&tool, "ok").await.unwrap()), ["ok\n"]);
    }
    assert_eq!(fake.setups().len(), 1);
    assert_own_threads(&fake);
}

#[tokio::test]
async fn test_sandbox_registry_close_shuts_down_workers() {
    let fake = usual();
    let sandboxes = fake.sandboxes();
    let tool = provider(&sandboxes, HyperlightOptions::default()).tool();
    execute(&tool, "ok").await;
    assert_eq!(sandboxes.ready(), 1);
    in_time(sandboxes.close()).await;
    assert_eq!(sandboxes.ready(), 0);
    let contents = execute(&tool, "ok").await;
    let text = "The sandboxes are closed, so the code did not run.";
    assert_eq!(details(&contents), Some(text));
    assert_eq!(fake.setups().len(), 1);
}

#[tokio::test]
async fn test_sandbox_registry_close_releases_per_entry_resources() {
    let folder = tempfile::tempdir().unwrap();
    let fake = usual();
    let sandboxes = fake.sandboxes();
    let options = with_folder(folder.path(), SandboxLimits::default());
    execute(&provider(&sandboxes, options).tool(), "create-output").await;
    let setup = fake.setups()[0].clone();
    let (input, output) = (setup.input.unwrap(), setup.output.unwrap());
    assert!(input.exists() && output.exists());
    in_time(sandboxes.close()).await;
    let drops = fake.steps(1).iter().filter(|step| *step == "drop").count();
    assert_eq!(drops, 1);
    assert!(!input.exists() && !output.exists());
}

#[tokio::test]
async fn test_lifecycle_failures_obey_error_policy_and_retire_worker() {
    let detail = "synthetic backend diagnostic";
    for step in ["start", "warm_up", "save", "restore", "run"] {
        for (detailed_errors, text) in [(false, "Code execution failed."), (true, detail)] {
            let fake = usual().breaking(step, SandboxError::Failed(detail.to_owned()));
            let sandboxes = fake.sandboxes();
            let options = HyperlightOptions {
                detailed_errors,
                ..with_tools(vec![compute()])
            };
            let contents = execute(&provider(&sandboxes, options).tool(), "ok").await;
            assert_eq!(contents.len(), 1);
            assert_eq!(details(&contents), Some(text), "{step}");
            eventually(|| sandboxes.ready() == 0).await;
            let is_gone = || fake.steps(1).iter().any(|step| step == "drop");
            eventually(is_gone).await;
            assert_own_threads(&fake);
        }
    }
}

#[tokio::test]
async fn test_sandbox_is_finalized_on_owner_thread_after_registry_close() {
    let fake = usual();
    let sandboxes = fake.sandboxes();
    execute(
        &provider(&sandboxes, HyperlightOptions::default()).tool(),
        "ok",
    )
    .await;
    in_time(sandboxes.close()).await;
    drop(sandboxes);
    let steps = fake.steps(1);
    assert_eq!(steps.last().unwrap(), "drop");
    assert_own_threads(&fake);
}

#[tokio::test]
async fn test_worker_failure_does_not_leak_unsendable_via_exception_traceback() {
    let error = SandboxError::Failed("simulated build failure".to_owned());
    let fake = usual().breaking("start", error);
    let sandboxes = fake.sandboxes();
    let tool = provider(&sandboxes, HyperlightOptions::default()).tool();
    for _ in 0..4 {
        execute(&tool, "ok").await;
    }
    in_time(sandboxes.close()).await;
    let count = || {
        let events = fake.events();
        events.iter().filter(|event| event.step == "drop").count()
    };
    eventually(|| count() == 4).await;
    assert_own_threads(&fake);
}

#[tokio::test]
async fn test_sandbox_survives_external_thread_holding_stale_reference() {
    let fake = usual();
    let sandboxes = fake.sandboxes();
    let tool = provider(&sandboxes, HyperlightOptions::default()).tool();
    execute(&tool, "ok").await;
    // The last owner goes away in another thread. The sandbox still ends in its own one.
    let is_done = Arc::new(AtomicBool::new(false));
    let done = Arc::clone(&is_done);
    let owner = thread::spawn(move || {
        drop((tool, sandboxes));
        done.store(true, Ordering::SeqCst);
    });
    eventually(|| is_done.load(Ordering::SeqCst)).await;
    owner.join().unwrap();
    eventually(|| fake.steps(1).last().is_some_and(|step| step == "drop")).await;
    assert_own_threads(&fake);
}
