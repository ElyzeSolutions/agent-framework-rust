//! The policy asks a person about a call that is against the rules.

use agent_framework_ag_ui::ApprovalThread;
use agent_framework_agent::ChatAgent;
use agent_framework_core::types::Content;
use agent_framework_security::{LabelTracker, PolicyEnforcer, SecureAgent};
use agent_framework_testkit::{FakeClient, say, tool};
use serde_json::{Value, json};

use crate::support::*;

/// `_build_fides_policy_approval_endpoint`: the agent read something from outside, and wants a guarded tool then.
struct Asking {
    host: Host,
    ran: Ran,
    questions: Vec<Value>,
}

impl Asking {
    async fn new(thread: &str, names: &[(&str, &str)]) -> Self {
        let ran = Ran::default();
        let guarded: Vec<Content> = names.iter().map(|(name, id)| wants(name, id)).collect();
        let client = FakeClient::new([
            calls(vec![wants("fetch_external", "call-fetch")]),
            calls(guarded),
            say("done").into(),
            say("done").into(),
        ]);
        let tracker = LabelTracker::new().show_untrusted();
        let policy = PolicyEnforcer::new().allow_untrusted(["fetch_external"]);
        let fetch = tool("fetch_external", &[], |_| "untrusted content".to_owned());
        let agent = ChatAgent::builder(client)
            .name("fides-approval-agent")
            .instructions("Test FIDES approval cleanup")
            .tools(vec![
                fetch,
                ran.tool("guarded_action", &[], "guarded result"),
                ran.tool("guarded_action_two", &[], "guarded result two"),
            ])
            .provider(SecureAgent::new(tracker, policy.ask_person()));
        let host = Host::new(agent.build().unwrap(), thread);
        let questions = questions(&host.say("Run guarded action").await);
        assert_eq!(questions.len(), names.len());
        Self {
            host,
            ran,
            questions,
        }
    }

    async fn one(thread: &str) -> Self {
        Self::new(thread, &[("guarded_action", "call-guarded")]).await
    }

    fn ids(&self) -> Vec<Value> {
        self.questions.iter().map(|it| it["id"].clone()).collect()
    }

    /// The policy waits for exactly these questions. Then somebody else asks something too.
    async fn add_other(&self) {
        let ids = self.ids();
        assert_eq!(self.host.waiting().await, sorted(&ids));
        let first = ids[0].as_str().unwrap().to_owned();
        let add = move |waiting: &mut Value| {
            let mut other = waiting[&first].clone();
            other["request_id"] = json!("unrelated-occurrence");
            waiting["unrelated-occurrence"] = other;
        };
        self.edit(add).await;
    }

    async fn edit(&self, change: impl FnOnce(&mut Value)) {
        let edit = |stored: &mut agent_framework_ag_ui::ThreadSnapshot| {
            let state = stored.session_state.as_mut().unwrap();
            change(&mut state[SECURE]["pending_policy_approvals"]);
        };
        self.host.edit(edit).await;
    }
}

fn sorted(ids: &[Value]) -> Vec<String> {
    let mut ids: Vec<String> = ids
        .iter()
        .map(|it| it.as_str().unwrap().to_owned())
        .collect();
    ids.sort();
    ids
}

#[tokio::test]
async fn test_endpoint_fides_non_grant_cleans_authenticated_fixed_scope_only() {
    for is_cancelled in [false, true] {
        let it = Asking::one("thread-fides-cleanup").await;
        it.add_other().await;
        let id = it.ids().remove(0);
        let unknown = it.host.resume(&[cancel(&json!("unknown-approval"))]).await;
        assert_eq!(codes(&unknown), json!(["APPROVAL_RESUME_NOT_FOUND"]));
        let both = sorted(&[id.clone(), json!("unrelated-occurrence")]);
        assert_eq!(it.host.waiting().await, both);

        let answer = if is_cancelled {
            cancel(&id)
        } else {
            decide(&id, false)
        };
        assert_eq!(codes(&it.host.resume(&[answer]).await), json!([]));
        assert_eq!(it.host.waiting().await, ["unrelated-occurrence"]);
        assert_eq!(it.ran.all(), [""; 0]);
    }
}

#[tokio::test]
async fn test_endpoint_fides_mixed_cancel_and_reject_clean_each_authenticated_occurrence() {
    let two = [
        ("guarded_action", "call-guarded"),
        ("guarded_action_two", "call-guarded-two"),
    ];
    let it = Asking::new("thread-fides-mixed-non-grants", &two).await;
    it.add_other().await;
    let ids = it.ids();
    let answers = [cancel(&ids[0]), decide(&ids[1], false)];
    assert_eq!(codes(&it.host.resume(&answers).await), json!([]));
    assert_eq!(it.ran.all(), [""; 0]);
    assert_eq!(it.host.waiting().await, ["unrelated-occurrence"]);
}

#[tokio::test]
async fn test_endpoint_fides_malformed_legacy_non_grant_does_not_clean_policy_authority() {
    let it = Asking::one("thread-fides-malformed-legacy").await;
    let decision = json!({
        "id": it.ids()[0],
        "call_id": it.questions[0]["toolCallId"],
        "name": "guarded_action",
        "approved": "false",
        "arguments": {},
    });
    let message =
        json!({"id": "malformed-response", "role": "user", "function_approvals": [decision]});
    it.host.send(&json!({"messages": [message]})).await;
    assert_eq!(it.ran.all(), [""; 0]);
    assert_eq!(it.host.waiting().await, sorted(&it.ids()));
}

/// The question is too old. The person gets a new one, and the answer to the old one never counts.
#[tokio::test]
async fn test_endpoint_fides_replacement_rotates_lifecycle_generation() {
    let it = Asking::one("thread-fides-replacement-generation").await;
    let original = it.ids().remove(0);
    let key = original.as_str().unwrap().to_owned();
    it.edit(|waiting| waiting[&key]["created_at"] = json!(0.0))
        .await;
    let other = json!({"id": "other-input", "reason": "input_required", "message": "Choose another value."});
    it.host
        .edit(|stored| stored.interrupt.as_mut().unwrap().push(object(&other)))
        .await;

    let yes = |id: &Value| [decide(id, true)];
    let new = questions(&it.host.resume(&yes(&original)).await);
    assert_eq!(new.len(), 1);
    let replacement = new[0]["id"].clone();
    assert_ne!(replacement, original);
    assert_eq!(new[0]["toolCallId"], "call-guarded");
    assert_eq!(it.ran.all(), [""; 0]);
    let open = it.host.stored().await.interrupt.unwrap();
    let open: Vec<Value> = open.iter().map(|it| it["id"].clone()).collect();
    assert_eq!(
        sorted(&open),
        sorted(&[replacement.clone(), json!("other-input")])
    );
    let place = ApprovalThread::new(Some(SCOPE), &it.host.thread).unwrap();
    let state = json!(it.host.agent.approvals().session(&place).unwrap());
    let pending = list(&state["pending_approval_requests"]).iter();
    let pending: Vec<_> = pending
        .map(|it| (it["id"].clone(), it["function_call"]["id"].clone()))
        .collect();
    assert_eq!(pending, [(replacement.clone(), original.clone())]);

    let accepted = json!({"accepted": true}).to_string();
    let legacy = json!({"messages": [tool_message("old", "call-guarded", accepted)]});
    let events = it.host.send(&legacy).await;
    assert_eq!(codes(&events), json!(["APPROVAL_RESUME_INVALID"]));
    let events = it.host.resume(&yes(&original)).await;
    assert_eq!(codes(&events), json!(["APPROVAL_RESUME_NOT_FOUND"]));
    assert_eq!(it.ran.all(), [""; 0]);

    let events = it.host.resume(&yes(&replacement)).await;
    let expected = [("call-guarded".to_owned(), "guarded result".to_owned())];
    assert_eq!(results(&events), expected);
    assert_eq!(it.ran.all(), ["guarded_action"]);
}

#[tokio::test]
async fn test_endpoint_fides_approval_uses_backend_snapshot_provenance() {
    let it = Asking::one("thread-fides-approved-generation").await;
    let events = it.host.resume(&[decide(&it.ids()[0], true)]).await;
    let expected = [("call-guarded".to_owned(), "guarded result".to_owned())];
    assert_eq!(results(&events), expected);
    assert_eq!(it.ran.all(), ["guarded_action"]);
    assert_eq!(questions(&events), [json!(null); 0]);
    assert_eq!(it.host.waiting().await, [""; 0]);
}
