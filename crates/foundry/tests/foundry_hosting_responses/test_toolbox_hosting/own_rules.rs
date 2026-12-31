//! Rules of the program for approvals.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_foundry::FoundryToolbox;
use agent_framework_foundry::toolbox::metadata_needs_approval;
use agent_framework_mcp::{ApprovalRule, McpServer};

use crate::support::{DOCS, docs, echo, named, with_prompts};
use crate::toolboxes::{Remote, invoke, of, ruled, rules};

#[tokio::test]
async fn test_callable_approval_policy_is_composable_without_a_subclass() {
    let remote = Remote::start().await;
    echo(&remote);
    remote.set_tools([docs("always")]);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let is_needed = Arc::new(AtomicBool::new(true));
    let (notes, answer) = (Arc::clone(&seen), Arc::clone(&is_needed));
    let server = McpServer::http("ordinary", remote.endpoint("weather"));
    let server = server.load_prompts(true).tool_name_prefix("local");
    let server = server.approval(ApprovalRule::decide(move |tool| {
        notes.lock().unwrap().push(tool.remote_name().to_owned());
        answer.load(Ordering::Relaxed)
    }));
    let server = server.build().unwrap();
    let ann = of("ann", "1");
    let local = format!("local_{DOCS}");
    for expected in [true, false] {
        is_needed.store(expected, Ordering::Relaxed);
        seen.lock().unwrap().clear();
        server.reload(&ann).await.unwrap();
        let tools = server.tools(&ann, None).await.unwrap();
        let both = [(&*local, expected), ("local_request-prompt", expected)];
        assert_eq!(rules(&tools), both);
        // It is asked for each one, and it sees the name of the server.
        let mut seen = seen.lock().unwrap().clone();
        seen.dedup();
        assert_eq!(seen, [DOCS, "request-prompt"]);
    }
}

#[tokio::test]
async fn test_callable_approval_errors_preserve_previous_snapshot() {
    for name in ["learn___second", "request-prompt"] {
        let remote = Remote::start().await;
        echo(&remote);
        let second = ruled("learn___second", "never".into());
        remote.set_tools([docs("never"), second]);
        let fails = Arc::new(AtomicBool::new(false));
        let is_broken = Arc::clone(&fails);
        let toolbox = remote
            .builder()
            .approval(ApprovalRule::try_decide(move |tool| {
                if tool.remote_name() == name && is_broken.load(Ordering::Relaxed) {
                    return Err(Error::new(ErrorKind::InvalidValue, "policy failed"));
                }
                Ok(false)
            }));
        let toolbox = toolbox.server(|server| server.load_prompts(true));
        let toolbox = toolbox.build().unwrap();
        let ann = of("ann", "1");
        let old = toolbox.tools(&ann, None).await.unwrap();
        fails.store(true, Ordering::Relaxed);
        // There is no list with some new rules and some old ones.
        let error = toolbox.reload(&ann).await.unwrap_err();
        assert_eq!(error.message(), "policy failed");
        fails.store(false, Ordering::Relaxed);
        let new = toolbox.tools(&ann, None).await.unwrap();
        assert_eq!(rules(&new), rules(&old));
        invoke(&named(&old, DOCS), &ann).await.unwrap();
    }
}

#[tokio::test]
async fn test_caller_can_wrap_the_foundry_metadata_policy() {
    let remote = Remote::start().await;
    echo(&remote);
    remote.set_tools([docs("never")]);
    let ann = of("ann", "1");
    let both = async |toolbox: &FoundryToolbox| {
        let tools = toolbox.tools(&ann, None).await.unwrap();
        [DOCS, "request-prompt"].map(|name| named(&tools, name).spec().needs_approval)
    };
    assert_eq!(both(&with_prompts(&remote)).await, [false, false]);
    let count = Arc::new(AtomicUsize::new(0));
    for is_strict in [false, true] {
        let count = Arc::clone(&count);
        let toolbox = remote
            .builder()
            .approval(ApprovalRule::try_decide(move |tool| {
                count.fetch_add(1, Ordering::Relaxed);
                Ok(metadata_needs_approval(tool)? || is_strict)
            }));
        let toolbox = toolbox.server(|server| server.load_prompts(true));
        let toolbox = toolbox.build().unwrap();
        assert_eq!(both(&toolbox).await, [is_strict; 2]);
    }
    assert!(count.load(Ordering::Relaxed) >= 4);
}
