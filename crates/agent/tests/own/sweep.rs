//! A run ends at each of its steps, or its history cannot be written. No later request may have a call without its result, or a result
//! without its call, also when compaction hides messages.

use std::sync::Arc;

use agent_framework_agent::{ChatAgentBuilder, FileHistory, SessionHistory};
use agent_framework_compaction::{
    CompactionProvider, ContextWindowCompactionStrategy, SelectiveToolCallCompactionStrategy,
    SlidingWindowStrategy, SummarizationStrategy, TokenBudgetComposedStrategy,
    ToolResultCompactionStrategy, TruncationStrategy, from_groups,
};
use agent_framework_core::transcript::CharacterEstimate;
use agent_framework_core::{Compaction, CompactionStrategy};
use agent_framework_testkit::{
    FakeClient, HistorySweep, SweptPlace, TroubledHistory, WriteTroubles, check_forgotten_calls,
};

/// The history in the session.
fn in_session() -> SweptPlace {
    let troubles = WriteTroubles::default();
    let own = troubles.clone();
    SweptPlace::new(&troubles, move || {
        TroubledHistory::new(SessionHistory::new(), &own)
    })
    .in_session()
}

/// The same, and it does not load what compaction hid.
fn without_hidden() -> SweptPlace {
    let troubles = WriteTroubles::default();
    let own = troubles.clone();
    SweptPlace::new(&troubles, move || {
        TroubledHistory::new(SessionHistory::new().skip_excluded(), &own)
    })
    .in_session()
}

#[tokio::test]
async fn each_request_is_valid_with_a_history_in_the_session() {
    HistorySweep::new(async || in_session()).check().await;
}

#[tokio::test]
async fn each_request_is_valid_with_a_history_in_a_file() {
    let folder = tempfile::tempdir().unwrap();
    let place = async || {
        let troubles = WriteTroubles::default();
        let (own, folder) = (troubles.clone(), folder.path().to_owned());
        SweptPlace::new(&troubles, move || {
            TroubledHistory::new(FileHistory::new(&folder).unwrap(), &own)
        })
    };
    HistorySweep::new(place).check().await;
}

#[tokio::test]
async fn calls_that_nobody_answered_are_in_no_request() {
    check_forgotten_calls(async || in_session()).await;
}

type Strategy = Arc<dyn CompactionStrategy>;

/// Sweeps with the strategy before each model call, and with it around each run.
async fn sweep(strategy: impl Fn() -> Strategy + Clone + 'static) {
    let in_run = strategy.clone();
    let in_run = move |agent: ChatAgentBuilder| {
        agent.compaction(Compaction {
            strategy: Some(in_run()),
            tokenizer: None,
        })
    };
    let around = move |agent: ChatAgentBuilder| {
        let provider = CompactionProvider::new();
        let provider = provider.with_before(strategy()).with_after(strategy());
        agent.provider(provider)
    };
    let places: [fn() -> SweptPlace; 2] = [in_session, without_hidden];
    for place in places {
        let place = async || place();
        HistorySweep::new(place).agent(in_run.clone()).check().await;
        HistorySweep::new(place).agent(around.clone()).check().await;
    }
}

// Each strategy has a test of its own, so that they run beside each other.

#[tokio::test]
async fn truncation_separates_no_pair() {
    sweep(|| Arc::new(TruncationStrategy::new(4, 2).unwrap())).await;
}

#[tokio::test]
async fn truncation_by_turn_separates_no_pair() {
    sweep(|| Arc::new(TruncationStrategy::new(3, 3).unwrap().by_turn())).await;
}

#[tokio::test]
async fn a_sliding_window_separates_no_pair() {
    sweep(|| Arc::new(SlidingWindowStrategy::new(2).unwrap())).await;
}

#[tokio::test]
async fn a_sliding_window_of_turns_separates_no_pair() {
    sweep(|| Arc::new(SlidingWindowStrategy::turns(1).unwrap())).await;
}

#[tokio::test]
async fn only_short_tool_results_separate_no_pair() {
    sweep(|| Arc::new(ToolResultCompactionStrategy::new(0))).await;
}

#[tokio::test]
async fn one_long_tool_result_separates_no_pair() {
    sweep(|| Arc::new(ToolResultCompactionStrategy::new(1))).await;
}

#[tokio::test]
async fn no_tool_calls_separate_no_pair() {
    sweep(|| Arc::new(SelectiveToolCallCompactionStrategy::new(0))).await;
}

#[tokio::test]
async fn one_tool_call_separates_no_pair() {
    sweep(|| Arc::new(SelectiveToolCallCompactionStrategy::new(1))).await;
}

#[tokio::test]
async fn a_summary_separates_no_pair() {
    sweep(|| {
        let strategy = SummarizationStrategy::new(Arc::new(FakeClient::default()));
        let strategy = strategy.with_target_count(1).unwrap();
        Arc::new(strategy.with_threshold(1))
    })
    .await;
}

#[tokio::test]
async fn a_token_budget_separates_no_pair() {
    sweep(|| {
        let inner: Vec<Strategy> = vec![Arc::new(ToolResultCompactionStrategy::new(1))];
        let counter = Arc::new(CharacterEstimate);
        Arc::new(TokenBudgetComposedStrategy::new(40, counter, inner))
    })
    .await;
}

#[tokio::test]
async fn a_context_window_separates_no_pair() {
    sweep(|| Arc::new(ContextWindowCompactionStrategy::new(120, 20).unwrap())).await;
}

/// A rule of a program can hide each group that it sees.
#[tokio::test]
async fn an_own_rule_separates_no_pair() {
    sweep(|| {
        Arc::new(from_groups("all but the last", |groups| {
            let places: Vec<_> = groups.visible().map(|group| group.index()).collect();
            for place in places.iter().rev().skip(1) {
                groups.exclude(*place, "test");
            }
        }))
    })
    .await;
}
