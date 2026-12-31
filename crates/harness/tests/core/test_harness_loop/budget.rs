//! The limits for tokens and cost.

use super::turn_end::Ends;
use super::{Seen, alone, always, looping};
use crate::talk::Talk;
use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{
    AgentResponse, ChatResponse, Content, ErrorKind, MergeMode, UsageDetails,
};
use agent_framework_core::{MiddlewareSet, Session};
use agent_framework_harness::looping::{
    AgentLoop, EXIT_REASON, Judge, LoopBudget, LoopReport, Prices, Pricing,
};
use agent_framework_testkit::{AgentPlayed, FakeClient, say, update};
use std::time::Duration;

pub fn near(found: Option<f64>, expected: f64) {
    let found = found.unwrap();
    let is_near = (found - expected).abs() < 1e-9;
    assert!(is_near, "{found} is not {expected}");
}

pub fn report(played: &AgentPlayed) -> LoopReport {
    LoopReport::of(played.response()).unwrap()
}

pub fn reason(played: &AgentPlayed) -> Option<&str> {
    let properties = &played.response().additional_properties;
    properties.get(EXIT_REASON)?.as_str()
}

pub fn limited(budget: LoopBudget) -> AgentLoop {
    AgentLoop::new(always).budget(budget)
}

pub fn total(count: i64) -> UsageDetails {
    UsageDetails::new().with(UsageDetails::TOTAL, count)
}

pub fn both(input: i64, output: i64) -> UsageDetails {
    UsageDetails::new()
        .with(UsageDetails::INPUT, input)
        .with(UsageDetails::OUTPUT, output)
}

pub fn with_usage(text: &str, usage: UsageDetails) -> ChatResponse {
    let mut answer = say(text);
    answer.usage_details = Some(usage);
    answer
}

/// Prices with this default.
pub fn prices(default: f64) -> Pricing {
    let prices = Prices {
        default,
        ..Prices::default()
    };
    prices.into()
}

/// The types refuse a negative count, an endless time, two kinds of prices and a price without a default.
#[tokio::test]
async fn test_loop_budget_rejects_invalid_configuration() {
    let refused = [
        LoopBudget {
            max_cost: Some(1.0),
            ..LoopBudget::default()
        },
        LoopBudget {
            max_cost: Some(f64::INFINITY),
            prices: Some(prices(1.0)),
            ..LoopBudget::default()
        },
        LoopBudget {
            spent_cost: f64::NAN,
            ..LoopBudget::default()
        },
        LoopBudget {
            prices: Some(prices(-1.0)),
            ..LoopBudget::default()
        },
        LoopBudget {
            prices: Some(Pricing::PerMillion(Prices {
                cache_read: Some(f64::NAN),
                ..Prices::default()
            })),
            ..LoopBudget::default()
        },
    ];
    for budget in refused {
        let agent_loop = limited(budget.clone());
        let error = agent_loop.check().unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue, "{budget:?}");
        let talk = looping(agent_loop, &[]);
        alone(&talk, "start").await.end.unwrap_err();
        assert_eq!(talk.client.calls(), 0);
    }
}

#[tokio::test]
async fn test_loop_budget_exhausted_seed_skips_dispatch() {
    let cases = [
        (
            LoopBudget {
                max_tokens: Some(10),
                spent_tokens: 10,
                ..LoopBudget::default()
            },
            "token_budget_exceeded",
        ),
        (
            LoopBudget {
                max_cost: Some(2.0),
                spent_cost: 2.0,
                prices: Some(prices(1.0)),
                ..LoopBudget::default()
            },
            "cost_budget_exceeded",
        ),
        (
            LoopBudget {
                max_duration: Some(Duration::ZERO),
                max_tokens: Some(0),
                ..LoopBudget::default()
            },
            "time_budget_exceeded",
        ),
    ];
    for (budget, expected) in cases {
        for is_streamed in [false, true] {
            let once = Ends::once();
            let middleware = MiddlewareSet::new().with_agent(limited(budget.clone()));
            let talk = Talk::build(|agent| agent.middleware(middleware).provider(once.clone()));
            let played = alone(&talk.streamed(is_streamed), "start").await;
            assert_eq!(played.updates, []);
            assert_eq!(once.count(), 0);
            let answer = played.response();
            assert_eq!(answer.messages, []);
            assert_eq!(answer.usage_details, None);
            assert_eq!(reason(&played), Some(expected));
            let report = report(&played);
            assert_eq!(report.current_tokens, budget.spent_tokens);
            near(Some(report.current_cost), budget.spent_cost);
            assert_eq!(report.run_tokens, Some(0));
        }
    }
}

/// One run with a budget that knows what earlier runs used.
async fn run_seeded(
    client: &FakeClient,
    budget: &LoopBudget,
    only_last: bool,
    streamed: bool,
) -> AgentPlayed {
    let mut agent_loop = limited(budget.clone());
    if only_last {
        agent_loop = agent_loop.only_last_answer();
    }
    let agent = ChatAgent::builder(client.clone()).build();
    let talk = Talk {
        client: client.clone(),
        agent: agent.unwrap(),
        session: Session::new(),
        is_streamed: streamed,
    };
    let played = talk.run_with("start", |request| {
        request.session = None;
        request.middleware = MiddlewareSet::new().with_agent(agent_loop);
    });
    played.await
}

#[tokio::test]
async fn test_loop_budget_counts_final_iterations_once_and_supports_reseeding() {
    let usage = both(100, 20)
        .with(UsageDetails::CACHE_READ, 40)
        .with(UsageDetails::CACHE_CREATION, 10)
        .with(UsageDetails::REASONING, 5);
    let cost = f64::from(50 * 10 + 15 * 50 + 40 + 10 * 10 + 5 * 10) / 1_000_000.0;
    for case in 0..4 {
        let (is_streamed, is_only_last) = (case & 1 != 0, case & 2 != 0);
        let client = FakeClient::default();
        let mut budget = LoopBudget {
            max_tokens: Some(250),
            spent_tokens: 10,
            spent_cost: 1.0,
            prices: Some(Pricing::PerMillion(Prices {
                default: 10.0,
                output: Some(50.0),
                cache_read: Some(1.0),
                ..Prices::default()
            })),
            ..LoopBudget::default()
        };
        for rounds in [2_u32, 1] {
            for number in 0..rounds {
                let first = Content::usage(UsageDetails::new().with(UsageDetails::INPUT, 1));
                let mut text = update(vec![Content::text(format!("pass {number}")), first]);
                text.model = Some(format!("deployment-{number}"));
                let last = Content::usage(usage.clone()).with_merge_mode(MergeMode::Replace);
                drop(client.clone().then(vec![text, update(vec![last])]));
            }
            let played = run_seeded(&client, &budget, is_only_last, is_streamed).await;
            let answer = played.response();
            let model = format!("deployment-{}", rounds - 1);
            assert_eq!(answer.model.as_deref(), Some(model.as_str()));
            let counted = if is_streamed || is_only_last {
                1
            } else {
                rounds
            };
            let input = answer.usage_details.as_ref().unwrap();
            assert_eq!(
                input.get(UsageDetails::INPUT),
                Some(i64::from(100 * counted))
            );
            let report = report(&played);
            assert_eq!(report.current_tokens, budget.spent_tokens);
            near(Some(report.current_cost), budget.spent_cost);
            assert_eq!(report.run_tokens, Some(u64::from(120 * rounds)));
            near(report.run_cost, f64::from(rounds) * cost);
            assert_eq!(reason(&played), Some("token_budget_exceeded"));
            budget.max_tokens = Some(370);
            budget.spent_tokens += report.run_tokens.unwrap();
            budget.spent_cost += report.run_cost.unwrap();
        }
        assert_eq!(client.calls(), 3);
    }
}

#[tokio::test]
async fn test_loop_budget_prices_iteration_models_and_skips_judge_at_limit() {
    for is_streamed in [false, true] {
        let seen = Seen::default();
        let sees = seen.clone();
        let price = Pricing::function(move |answer: &AgentResponse| {
            assert_eq!(answer.usage_details, Some(total(1)));
            let model = answer.model.clone().unwrap();
            let price = if model == "cheap" { 0.25 } else { 0.75 };
            sees.add(model);
            price
        });
        let judge = FakeClient::new([say("VERDICT: MORE")]);
        let agent_loop = AgentLoop::judged_by(Judge::new(judge.clone()))
            .max_rounds(2)
            .budget(LoopBudget {
                max_cost: Some(1.0),
                prices: Some(price),
                ..LoopBudget::default()
            });
        let talk = looping(agent_loop, &[]).streamed(is_streamed);
        for model in ["cheap", "expensive"] {
            let mut answer = with_usage("pass", total(1));
            answer.model = Some(model.to_owned());
            talk.then(answer);
        }
        let played = alone(&talk, "start").await;
        assert_eq!(seen.all(), ["cheap", "expensive"]);
        assert_eq!(judge.calls(), 1);
        assert_eq!(reason(&played), Some("cost_budget_exceeded"));
        near(report(&played).run_cost, 1.0);
    }
}

#[tokio::test]
async fn test_loop_budget_does_not_infer_a_missing_model() {
    for is_streamed in [false, true] {
        let seen = Seen::default();
        let sees = seen.clone();
        let price = Pricing::function(move |answer: &AgentResponse| {
            sees.add(answer.model.clone());
            0.125
        });
        let budget = LoopBudget {
            prices: Some(price),
            ..LoopBudget::default()
        };
        let talk = looping(limited(budget).max_rounds(1), &[]).streamed(is_streamed);
        let played = alone(&talk, "start").await;
        assert_eq!(seen.all(), [None]);
        assert_eq!(report(&played).run_tokens, None);
        near(report(&played).run_cost, 0.125);
    }
}
