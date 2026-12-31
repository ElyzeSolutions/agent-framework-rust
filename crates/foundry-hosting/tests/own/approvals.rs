//! A question to the user: one id, one answer, one time.

use agent_framework_core::types::{Content, FunctionCall, JsonMap};
use agent_framework_core::{Session, keys};
use agent_framework_foundry_hosting::{
    ApprovalReply, InvalidHostedRequest, RefusalKind, bind_approvals, close_approvals,
    issue_approvals, prune_approvals, unanswered_approvals,
};
use serde_json::{Value, json};

fn question(id: &str) -> Content {
    let call = FunctionCall {
        call_id: format!("call-{id}"),
        name: "delete".to_owned(),
        ..Default::default()
    };
    let call = Content::from(call);
    let request = json!({"type": "function_approval_request", "id": id, "function_call": call});
    serde_json::from_value(request).unwrap()
}

/// A session in which an agent asks these questions, in this order.
fn asking(ids: &[&str]) -> (Session, Vec<Content>) {
    let questions: Vec<Content> = ids.iter().copied().map(question).collect();
    let session = Session::new();
    ask(&session, &questions);
    (session, questions)
}

fn ask(session: &Session, questions: &[Content]) {
    let mut record = JsonMap::new();
    record.insert("pending_approval_requests".to_owned(), json!(questions));
    session.set(keys::APPROVALS, record);
}

fn id_of(content: &Content) -> String {
    content.as_approval_request().unwrap().id.clone()
}

fn yes(id: impl Into<String>) -> ApprovalReply {
    ApprovalReply {
        id: id.into(),
        approved: Some(true),
    }
}

fn refusal(session: &Session, replies: &[ApprovalReply]) -> (RefusalKind, String) {
    let error = bind_approvals(session, replies).unwrap_err();
    let refusal = InvalidHostedRequest::find(&error).unwrap();
    (refusal.kind(), refusal.message().to_owned())
}

/// A session after the way through a store.
fn stored(session: &Session) -> Session {
    serde_json::from_value(serde_json::to_value(session).unwrap()).unwrap()
}

#[test]
fn an_answer_means_the_question_of_the_session() {
    let (session, questions) = asking(&["b", "a"]);
    let issued = issue_approvals(&session, &questions).unwrap();
    let ids: Vec<String> = issued.iter().map(id_of).collect();
    assert!(
        ids.iter()
            .all(|id| id.starts_with("apr_") && id.len() == 36)
    );
    let shown = serde_json::to_string(&issued).unwrap();
    assert!(!shown.contains("_foundry"));

    let session = stored(&session);
    let no = ApprovalReply {
        id: ids[0].clone(),
        approved: Some(false),
    };
    let decisions = bind_approvals(&session, &[yes(&ids[1]), no]).unwrap();
    let read = |content: &Content| {
        let answer = content.as_approval_response().unwrap();
        (answer.id.clone(), answer.approved)
    };
    let decisions: Vec<_> = decisions.iter().map(read).collect();
    assert_eq!(decisions, [("a".to_owned(), true), ("b".to_owned(), false)]);
}

#[test]
fn other_answers_are_refused_and_change_nothing() {
    let (session, questions) = asking(&["a", "b"]);
    let issued = issue_approvals(&session, &questions).unwrap();
    let (a, b) = (id_of(&issued[0]), id_of(&issued[1]));
    let before = session.state().unwrap();
    let unknown = "An approval reply does not match a pending approval request.";
    for wrong in ["a", "apr_00000000000000000000000000000000", ""] {
        let (kind, text) = refusal(&session, &[yes(wrong), yes(&b)]);
        assert_eq!((kind, &*text), (RefusalKind::Continuation, unknown));
    }
    let (_, text) = refusal(&session, &[yes(&a), yes(&a)]);
    assert_eq!(text, "Duplicate approval replies are not allowed.");
    let (_, text) = refusal(&session, &[yes(&a)]);
    assert!(text.starts_with("Answer exactly the complete pending"));
    assert!(refusal(&session, &[]).1.starts_with("Answer exactly"));
    let unclear = ApprovalReply {
        id: a,
        approved: None,
    };
    let (kind, text) = refusal(&session, &[unclear, yes(&b)]);
    assert_eq!(kind, RefusalKind::Turn);
    assert_eq!(text, "An approval reply requires a boolean decision.");
    assert_eq!(session.state().unwrap(), before);
}

/// The agent can ask again with the same id of its own. The old answer must not run the new call.
#[test]
fn an_answer_to_an_earlier_question_does_not_count() {
    let (session, questions) = asking(&["a"]);
    let old = id_of(&issue_approvals(&session, &questions).unwrap()[0]);
    ask(&session, &questions);
    let new = id_of(&issue_approvals(&session, &questions).unwrap()[0]);
    assert_ne!(old, new);
    assert!(refusal(&session, &[yes(&old)]).1.contains("does not match"));
    assert_eq!(bind_approvals(&session, &[yes(&new)]).unwrap().len(), 1);

    session.remove(keys::APPROVALS);
    prune_approvals(&session).unwrap();
    assert!(refusal(&session, &[yes(&new)]).1.contains("does not match"));
    assert_eq!(
        session.state().unwrap()["_foundry_approval_aliases"],
        json!({})
    );
}

#[test]
fn open_questions_can_be_shown_again_in_the_order_of_the_agent() {
    let (session, questions) = asking(&["z", "a"]);
    let issued = issue_approvals(&session, &questions).unwrap();
    let again = unanswered_approvals(&stored(&session)).unwrap();
    let ids = |all: &[Content]| all.iter().map(id_of).collect::<Vec<_>>();
    assert_eq!(ids(&again), ids(&issued));
    assert_eq!(unanswered_approvals(&Session::new()).unwrap(), []);
}

#[test]
fn only_the_open_questions_go_out() {
    let (session, questions) = asking(&["a", "b"]);
    let texts = |emitted: &[Content]| {
        let error = issue_approvals(&session, emitted).unwrap_err();
        error.message().to_owned()
    };
    let twice = [
        questions[0].clone(),
        questions[0].clone(),
        questions[1].clone(),
    ];
    assert!(texts(&twice).contains("duplicate"));
    assert!(texts(&questions[..1]).contains("every unqueued"));
    assert!(texts(&[question("c")]).contains("without matching"));
    let mut changed = questions.clone();
    let request = changed[0].as_approval_request_mut().unwrap();
    let call = request.function_call.as_function_call_mut().unwrap();
    call.name = "other".to_owned();
    assert!(texts(&changed).contains("without matching"));
    let state = Value::Object(session.state().unwrap()).to_string();
    assert!(!state.contains("_foundry"));
}

/// A process that ends in the middle of a run must not leave a question that takes the same answer again.
#[test]
fn a_closed_copy_takes_no_answer() {
    let (session, questions) = asking(&["a"]);
    let id = id_of(&issue_approvals(&session, &questions).unwrap()[0]);
    let closed = stored(&close_approvals(&session).unwrap());
    let (kind, text) = refusal(&closed, &[yes(&id)]);
    assert_eq!(kind, RefusalKind::Continuation);
    assert!(text.contains("does not match"));
    assert_eq!(unanswered_approvals(&closed).unwrap(), []);
    // The run itself goes on with the open session.
    assert_eq!(bind_approvals(&session, &[yes(&id)]).unwrap().len(), 1);
}
