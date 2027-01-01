//! Checks at their borders.

use std::fmt;
use std::sync::Arc;
use std::time::{Duration, Instant};

use agent_framework_core::StopToken;
use agent_framework_core::types::{Error, ErrorKind, FunctionCall, Message, Result, Role};
use agent_framework_evaluation::{
    Check, CheckResult, EvalContext, EvalItem, EvalItemResult, EvalNotPassed, EvalResults,
    EvalScoreResult, Evaluator, Evaluators, ExpectedToolCall, Gate, ItemStatus, LocalEvaluator,
    tool_call_args_match,
};
use serde_json::{Value, json};
use tokio::sync::Barrier;
use tokio::time::{sleep, timeout};

const LIMIT: Duration = Duration::from_secs(10);

fn items(count: usize) -> Vec<EvalItem> {
    let turn = [Message::user("Q"), Message::assistant("A")];
    vec![EvalItem::new(turn.into()); count]
}

#[derive(Debug, PartialEq)]
struct Offline;

impl fmt::Display for Offline {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the judge is offline")
    }
}

impl std::error::Error for Offline {}

#[tokio::test]
async fn an_error_of_a_check_is_no_bad_answer() {
    let check = Check::from_async("judge", async |_| Err::<bool, _>(Error::other(Offline)));
    let local = LocalEvaluator::new([check]);
    let run = local.evaluate(&items(1), &EvalContext::default()).await;
    assert_eq!(run.unwrap_err().downcast_ref::<Offline>(), Some(&Offline));
}

#[tokio::test]
async fn a_judge_can_write_its_numbers_as_text() {
    let run = |value: Value| async move {
        let check = Check::new("judge", move |_| value.clone());
        check.run(&items(1)[0]).await
    };
    let result = run(json!({"score": " 0.7 ", "threshold": "0.9"}))
        .await
        .unwrap();
    assert!(!result.passed);
    let result = run(json!({"score": "NaN"})).await.unwrap();
    assert!(!result.passed, "no number is no good score");
    let result = run(json!({"passed": 1, "reason": {"why": "ok"}}))
        .await
        .unwrap();
    assert!(result.passed);
    assert_eq!(result.reason, r#"{"why":"ok"}"#);
    let error = run(json!({"score": 1, "threshold": "high"}))
        .await
        .unwrap_err();
    assert!(
        error.message().contains("non-numeric 'threshold'"),
        "{error}"
    );
}

#[tokio::test]
async fn a_result_without_a_reason_has_no_sample() {
    let check = Check::new("quiet", |_| CheckResult::new(true, ""));
    let local = LocalEvaluator::new([check]);
    let results = local
        .evaluate(&items(1), &EvalContext::default())
        .await
        .unwrap();
    assert_eq!(results.items[0].scores[0].sample, None);
}

/// A check that ends only when another one waits beside it.
fn meets(name: &str, barrier: &Arc<Barrier>) -> Check {
    let barrier = Arc::clone(barrier);
    Check::from_async(name, move |_| {
        let barrier = Arc::clone(&barrier);
        async move {
            barrier.wait().await;
            true
        }
    })
}

#[tokio::test]
async fn checks_of_an_item_and_evaluators_run_side_by_side() {
    let barrier = Arc::new(Barrier::new(4));
    let pair = |one, two| LocalEvaluator::new([meets(one, &barrier), meets(two, &barrier)]);
    let all = Evaluators::default()
        .evaluator(pair("a", "b"))
        .evaluator(pair("c", "d"));
    let (items, context) = (items(2), EvalContext::new("run"));
    let results = timeout(LIMIT, all.evaluate(&items, &context))
        .await
        .unwrap()
        .unwrap();
    assert!(results.iter().all(EvalResults::all_passed));
}

#[tokio::test]
async fn a_stop_ends_a_check_that_waits() {
    let stop = StopToken::new();
    let context = EvalContext::new("run").with_stop(&stop);
    let local = LocalEvaluator::new([Check::from_async("slow", async |_| {
        sleep(LIMIT * 10).await;
        true
    })]);
    let items = items(1);
    let ends = async {
        sleep(Duration::from_millis(10)).await;
        stop.stop("enough");
    };
    let run = async { tokio::join!(local.evaluate(&items, &context), ends).0 };
    let error = timeout(LIMIT, run).await.unwrap().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Cancelled);
    assert!(error.message().contains("enough"));
}

#[test]
fn a_test_can_give_the_error_of_a_gate_on() {
    let check = || -> Result<()> { Ok(EvalResults::new("Local").ensure_passed()?) };
    let error = check().unwrap_err();
    assert!(error.downcast_ref::<EvalNotPassed>().is_some());
}

/// Each turn is an item with the whole conversation before it. The messages are not copied for it.
#[test]
fn the_items_of_a_long_conversation_share_its_messages() {
    let turns = 50_000;
    let turn = || [Message::user("Q"), Message::assistant("A")];
    let conversation: Vec<_> = (0..turns).flat_map(|_| turn()).collect();
    let start = Instant::now();
    let items = EvalItem::per_turn(conversation);
    assert_eq!(items.len(), turns);
    let last = items.last().unwrap();
    assert_eq!(last.conversation().len(), 2 * turns);
    assert_eq!(last.response(), "A");
    assert!(std::ptr::eq(
        items[0].conversation().as_ptr(),
        last.conversation().as_ptr()
    ));
    assert!(start.elapsed() < LIMIT);
}

#[tokio::test]
async fn no_evaluator_is_an_error_and_not_an_empty_success() {
    let run = Evaluators::default();
    let error = run
        .evaluate(&items(1), &EvalContext::default())
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
}

/// An endless score or limit says that something went wrong in the judge.
#[tokio::test]
async fn only_a_finite_score_is_good() {
    for value in [
        json!({"score": "inf"}),
        json!({"score": "inf", "threshold": 0.5}),
        json!({"score": 1.0, "threshold": "-inf"}),
    ] {
        let given = value.clone();
        let check = Check::new("judge", move |_| given.clone());
        let result = check.run(&items(1)[0]).await;
        assert!(result.is_err() || !result.unwrap().passed, "{value}");
    }
    let results = |score| {
        let score = EvalScoreResult::new("judge", score);
        let item = EvalItemResult::new("item", ItemStatus::PASS).with_scores(vec![score]);
        EvalResults::from_items("Local", vec![item])
    };
    results(1.0).ensure(&Gate::score(0.5)).unwrap();
    for (score, minimum) in [(f64::INFINITY, 0.5), (1.0, f64::NEG_INFINITY)] {
        results(score).ensure(&Gate::score(minimum)).unwrap_err();
    }
}

/// As a number with a fraction, both large numbers would be the same.
#[tokio::test]
async fn large_numbers_are_compared_exactly() {
    let arguments = |id: &Value| json!({"id": id}).as_object().unwrap().clone();
    for (one, other, is_good) in [
        ("9007199254740993", "9007199254740992", false),
        ("9007199254740993", "9007199254740992.0", false),
        ("9007199254740992", "9007199254740992.0", true),
        ("3", "3.0", true),
        ("18446744073709551615", "18446744073709551616.0", false),
    ] {
        let [given, wanted] = [one, other].map(|number| serde_json::from_str(number).unwrap());
        let mut call = FunctionCall::new("call_1", "pay", "");
        call.arguments = Some(arguments(&given).into());
        let answer = Message::new(Role::ASSISTANT, vec![call.into()]);
        let expected = ExpectedToolCall::new("pay").with_arguments(arguments(&wanted));
        let item = EvalItem::new(vec![Message::user("Q"), answer]);
        let item = item.with_expected_tool_calls(vec![expected]);
        let result = tool_call_args_match().run(&item).await.unwrap();
        assert_eq!(result.passed, is_good, "{one} {other}");
    }
}
