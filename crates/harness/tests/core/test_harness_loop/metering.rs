//! What a budget counts, and what it cannot count.

use super::approvals::{asks, request};
use super::budget::{both, limited, near, prices, reason, report, total, with_usage};
use super::{Seen, alone, looping};
use crate::talk::{Talk, approvals, empty_call, streamed_approvals};
use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, Content, ErrorKind, JsonMap, MergeMode, Message, Role,
    UsageDetails,
};
use agent_framework_core::{
    AgentContext, AgentExt as _, AgentStream, MiddlewareSet, Tool, ToolContext, ToolError, from_fn,
};
use agent_framework_harness::looping::{AgentLoop, Judge, LoopBudget, Pricing};
use agent_framework_testkit::{FakeClient, answer, tool, update};
use serde_json::json;
use std::time::Duration;

#[tokio::test]
async fn test_loop_budget_rejects_unusable_metering() {
    let tokens = LoopBudget {
        max_tokens: Some(10),
        ..LoopBudget::default()
    };
    let no_total = UsageDetails::new().with(UsageDetails::TOTAL, None);
    let cost = LoopBudget {
        max_cost: Some(1.0),
        prices: Some(prices(1.0)),
        ..LoopBudget::default()
    };
    let only_prices = LoopBudget {
        prices: Some(prices(1.0)),
        ..LoopBudget::default()
    };
    let no_number = LoopBudget {
        prices: Some(Pricing::function(|_| f64::NAN)),
        ..LoopBudget::default()
    };
    let too_many = both(1, 2).with(UsageDetails::CACHE_READ, 2);
    let (invalid, value) = (ErrorKind::AgentInvalidResponse, ErrorKind::InvalidValue);
    let cases = [
        (no_total, tokens.clone(), invalid, "max_tokens"),
        (UsageDetails::new(), tokens, invalid, "max_tokens"),
        (total(20), cost, invalid, "max_cost"),
        (too_many, only_prices, invalid, "subsets"),
        (total(1), no_number, value, "cost of a round"),
    ];
    for (usage, budget, kind, text) in cases {
        for is_streamed in [false, true] {
            let talk = looping(limited(budget.clone()), &[]).streamed(is_streamed);
            talk.then(with_usage("pass", usage.clone()));
            let error = alone(&talk, "start").await.end.unwrap_err();
            assert_eq!(error.kind(), kind);
            assert!(error.to_string().contains(text), "{error}");
            assert_eq!(talk.client.calls(), 1);
        }
    }
}

#[tokio::test]
async fn test_loop_budget_optionally_adds_meter_status_to_next_iteration() {
    for case in 0..4 {
        let (is_streamed, tells_model) = (case & 1 != 0, case & 2 != 0);
        let seen = Seen::default();
        let sees = seen.clone();
        let captures = from_fn(move |context: &mut AgentContext, next| {
            let input = context.request.input.iter();
            let input = input.filter(|message| message.role == Role::USER);
            sees.add(input.map(Message::text).collect::<Vec<_>>());
            Box::pin(async move { next.run(context).await })
        });
        let budget = LoopBudget {
            max_tokens: Some(60),
            max_cost: Some(1.0),
            spent_tokens: 5,
            spent_cost: 0.1,
            prices: Some(prices(1_000.0)),
            tells_model,
            ..LoopBudget::default()
        };
        let middleware = MiddlewareSet::new()
            .with_agent(limited(budget).max_rounds(2))
            .with_agent(captures);
        let talk = Talk::build(|agent| agent.middleware(middleware)).streamed(is_streamed);
        for text in ["first", "second"] {
            talk.then(with_usage(text, both(10, 10)));
        }
        let played = alone(&talk, "start").await;
        let mut inputs = seen.all();
        assert_eq!(inputs[0], ["start"]);
        inputs[1].retain(|text| text.starts_with("Loop budget:"));
        assert_eq!(inputs[1].len(), usize::from(tells_model));
        let start = "Loop budget: tokens 25 / 60; estimated cost 0.12 / 1;";
        for status in &inputs[1] {
            assert!(status.starts_with(start), "{status}");
        }
        assert_eq!(report(&played).run_tokens, Some(40));
        near(report(&played).run_cost, 0.04);
    }
}

#[tokio::test]
async fn test_loop_budget_preserves_completed_approval_without_required_usage() {
    for is_streamed in [false, true] {
        let judge = FakeClient::default();
        let agent_loop = AgentLoop::judged_by(Judge::new(judge.clone()))
            .max_rounds(1)
            .budget(LoopBudget {
                max_tokens: Some(1),
                max_duration: Some(Duration::from_secs(5)),
                ..LoopBudget::default()
            });
        let talk = looping(agent_loop, &[]).streamed(is_streamed);
        talk.then(asks());
        let played = alone(&talk, "approve this").await;
        if is_streamed {
            assert_eq!(streamed_approvals(&played).len(), 1);
        }
        assert_eq!(approvals(&played).len(), 1);
        assert_eq!((talk.client.calls(), judge.calls()), (1, 0));
        assert_eq!(report(&played).run_tokens, None);
        assert_eq!(reason(&played), None);
    }
}

#[tokio::test]
async fn test_loop_budget_keeps_measured_spend_before_unmetered_approval() {
    for case in 0..4 {
        let (is_streamed, is_function) = (case & 1 != 0, case & 2 != 0);
        let price = Pricing::function(|answer: &AgentResponse| {
            let usage = answer.usage_details.as_ref().unwrap();
            assert_eq!(usage.get(UsageDetails::INPUT), Some(2));
            1.0
        });
        let budget = LoopBudget {
            max_tokens: Some(10),
            max_cost: Some(2.0),
            prices: if is_function {
                Some(price)
            } else {
                Some(prices(1_000_000.0 / 3.0))
            },
            ..LoopBudget::default()
        };
        let talk = looping(limited(budget), &[]).streamed(is_streamed);
        talk.then(with_usage("first iteration", both(2, 1)))
            .then(asks());
        let played = alone(&talk, "start").await;
        assert_eq!(approvals(&played).len(), 1);
        assert_eq!(talk.client.calls(), 2);
        let report = report(&played);
        assert_eq!((report.run_tokens, report.run_cost), (None, None));
        assert_eq!(report.known_run_tokens, Some(3));
        near(report.known_run_cost, 1.0);
    }
}

#[tokio::test]
async fn test_streaming_loop_budget_releases_only_finalized_approval() {
    let budget = LoopBudget {
        max_duration: Some(Duration::from_secs(5)),
        ..LoopBudget::default()
    };
    let talk = looping(limited(budget), &[]).streamed(true);
    let arguments = json!({"path": "revised"});
    let call = crate::talk::call("call-1", "write_file", arguments);
    let revised = Content::approval_request("call-1", call);
    let part = |content| {
        let mut update = update(vec![content]);
        update.message_id = Some("approval".to_owned());
        update
    };
    let mut last = part(revised.clone());
    last.merge_mode = Some(MergeMode::Replace);
    talk.then(vec![part(request()), last]);
    let played = alone(&talk, "start").await;
    assert_eq!(streamed_approvals(&played), std::slice::from_ref(&revised));
    assert_eq!(approvals(&played), [revised]);
}

#[tokio::test]
async fn test_streaming_loop_budget_uses_explicit_finalized_zero_over_missing_stream_usage() {
    let zero = from_fn(|context: &mut AgentContext, _| {
        Box::pin(async move {
            let unknown = UsageDetails::new().with(UsageDetails::TOTAL, None);
            let update = AgentResponseUpdate::new(vec![Content::usage(unknown)]);
            let updates = futures_util::stream::iter([Ok(update)]);
            context.reply = Some(AgentStream::from_updates(updates, |_| {
                Ok(AgentResponse {
                    usage_details: Some(total(0)),
                    ..AgentResponse::default()
                })
            }));
            Ok(())
        })
    });
    let budget = LoopBudget {
        max_tokens: Some(10),
        ..LoopBudget::default()
    };
    let middleware = MiddlewareSet::new()
        .with_agent(limited(budget).max_rounds(1))
        .with_agent(zero);
    let talk = Talk::build(|agent| agent.middleware(middleware)).streamed(true);
    let played = alone(&talk, "start").await;
    assert_eq!(report(&played).run_tokens, Some(0));
    assert_eq!(reason(&played), Some("iteration_cap_reached"));
}

#[tokio::test]
async fn test_loop_budget_keeps_unreported_counts_unknown_across_function_rounds() {
    let usage = |input: Option<i64>, output: Option<i64>| {
        UsageDetails::new()
            .with(UsageDetails::INPUT, input)
            .with(UsageDetails::OUTPUT, output)
            .with(UsageDetails::TOTAL, None)
    };
    for is_streamed in [false, true] {
        let run = async |first, last| {
            let budget = LoopBudget {
                max_tokens: Some(1_000),
                ..LoopBudget::default()
            };
            let lookup = tool("lookup", &[], |_| "value".to_owned());
            let talk = Talk::new(lookup, limited(budget).max_rounds(1)).streamed(is_streamed);
            let mut call = answer(vec![empty_call("call-1", "lookup")]);
            call.usage_details = Some(first);
            talk.then(call).then(with_usage("done", last));
            alone(&talk, "start").await
        };
        let measured = run(usage(Some(100), Some(20)), usage(Some(10), Some(5))).await;
        assert_eq!(report(&measured).run_tokens, Some(135));
        let error = run(usage(None, None), usage(None, None)).await;
        let error = error.end.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::AgentInvalidResponse);
        assert!(error.to_string().contains("Cannot evaluate max_tokens"));
    }
}

#[tokio::test]
async fn test_loop_budget_does_not_count_child_usage_from_custom_tool() {
    for is_streamed in [false, true] {
        let child = FakeClient::new([with_usage("child answer", total(900))]);
        let child = ChatAgent::builder(child).build().unwrap();
        let seen = Seen::default();
        let sees = seen.clone();
        let run = move |_: JsonMap, _: ToolContext| {
            let (child, sees) = (child.clone(), sees.clone());
            async move {
                let answer = child.run("subtask").await.unwrap();
                sees.add(answer.usage_details.clone());
                Ok::<_, ToolError>(answer.text())
            }
        };
        let delegate = Tool::with_schema("delegate", "", json!({"type": "object"}), run);
        let budget = LoopBudget {
            max_tokens: Some(10),
            ..LoopBudget::default()
        };
        let talk = Talk::new(delegate, limited(budget)).streamed(is_streamed);
        let mut call = answer(vec![empty_call("call-child", "delegate")]);
        call.usage_details = Some(total(5));
        talk.then(call).then(with_usage("parent answer", total(5)));
        let played = alone(&talk, "start").await;
        assert_eq!(seen.all(), [Some(total(900))]);
        assert_eq!(talk.client.calls(), 2);
        assert_eq!(report(&played).run_tokens, Some(10));
        assert_eq!(reason(&played), Some("token_budget_exceeded"));
    }
}
