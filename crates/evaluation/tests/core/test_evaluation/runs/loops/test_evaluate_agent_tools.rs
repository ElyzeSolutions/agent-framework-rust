use agent_framework_core::types::{
    ChatResponseUpdate, ContinuationToken, FinishReason, OperationState,
};
use agent_framework_harness::HarnessBuilder;
use agent_framework_testkit::{Reply, answer, say, update};

use super::*;

#[tokio::test]
async fn test_stream_tool_metadata_preserves_continuation() {
    let token = json!({"response_id": "response_1"});
    let token = ContinuationToken(token.as_object().unwrap().clone());
    let states = [
        None,
        Some(OperationState::InProgress),
        Some(OperationState::Terminal),
    ];
    for state in states {
        for is_harness in [false, true] {
            let is_over = state == Some(OperationState::Terminal);
            let mut first = update(vec![Content::text("Working")]);
            first.continuation_token = Some(token.clone());
            first.operation_state = state.map(|_| OperationState::InProgress);
            let mut updates = vec![first];
            if is_over {
                updates.push(ChatResponseUpdate {
                    finish_reason: Some(FinishReason::STOP),
                    operation_state: state,
                    ..ChatResponseUpdate::default()
                });
            }
            let client = FakeClient::new([Reply::Updates(updates)]);
            let agent = if is_harness {
                let harness = HarnessBuilder::new(client).without_compaction();
                let harness = harness.without_todo().without_modes();
                let harness = harness.without_file_memory().without_web_search();
                harness.build().unwrap()
            } else {
                ChatAgent::builder(client).build().unwrap()
            };
            let answered = in_session(&agent, true).await;
            let [_, last, joined] = &answered.all[..] else {
                panic!("a stream has three forms");
            };
            for result in [last, joined] {
                let expected = (!is_over).then_some(&token);
                assert_eq!(result.continuation_token.as_ref(), expected);
                assert_eq!(result.operation_state, state);
                assert_eq!(result.text(), "Working");
                assert_eq!(result.messages.len(), 1);
                assert_eq!(result.additional_properties[TOOL_DEFINITIONS], json!({}));
            }
        }
    }
}

#[tokio::test]
async fn test_loop_aggregation_uses_latest_same_name_description() {
    let tools = changing(|run| {
        let version = format!("Version {run}");
        vec![
            says("search", &version, no_arguments(), ""),
            says(&format!("iteration_{run}"), "", no_arguments(), ""),
        ]
    });
    let agent = looping(FakeClient::default(), tools, times(2));
    for answer in in_session(&agent, false).await.all {
        let item = item(&answer).unwrap();
        assert_eq!(names(&item.tools), ["iteration_1", "iteration_2", "search"]);
        assert_eq!(named(&item, "search").spec().description, "Version 2");
    }
}

/// The third run has the schema of the second one. The change before it still counts.
#[tokio::test]
async fn test_loop_rejects_called_tool_with_changing_schema() {
    for is_streamed in [false, true] {
        let tools = changing(|run| vec![says("search", "", only(run.min(2)), "Found")]);
        let replies = [1, 2, 3].into_iter().flat_map(|run: usize| {
            let arguments = json!({"value": run.min(2)});
            let search = call(&format!("call_{run}"), "search", &arguments);
            [answer(vec![search]), say("Done")]
        });
        let agent = looping(FakeClient::new(replies), tools, times(3));
        let answered = in_session(&agent, is_streamed).await;
        // The answer of a stream is the one of the last run. Its updates have all runs.
        let whole = if is_streamed {
            let joined = answered.all.last().unwrap();
            vec![saved(joined), joined.clone()]
        } else {
            answered.all
        };
        for answer in whole {
            let contents = answer.messages.iter().flat_map(|message| &message.contents);
            let calls = contents.filter_map(Content::as_function_call);
            let values: Vec<Value> = calls
                .map(|call| call.arguments_map()["value"].clone())
                .collect();
            assert_eq!(values, [json!(1), json!(2), json!(2)]);
            assert_changed(&answer, "search");
        }
    }
}

#[tokio::test]
async fn test_streaming_loop_updates_retain_previous_tool_definitions() {
    for ends_without_tools in [false, true] {
        let tools = changing(move |run| {
            if ends_without_tools && run == 2 {
                return Vec::new();
            }
            let version = format!("Version {run}");
            vec![
                says(&format!("iteration_{run}"), "", no_arguments(), "Done"),
                says("search", &version, only(run), "Found"),
            ]
        });
        let first = call("call_1", "iteration_1", &json!({}));
        let replies = [answer(vec![first]), say("First done"), say("Second done")];
        let agent = looping(FakeClient::new(replies), tools, times(2));
        let answered = in_session(&agent, true).await;
        let [_, last, joined] = &answered.all[..] else {
            panic!("a stream has three forms");
        };

        let all = item(joined).unwrap();
        let (expected, version) = if ends_without_tools {
            (vec!["iteration_1", "search"], 1)
        } else {
            (vec!["iteration_1", "iteration_2", "search"], 2)
        };
        assert_eq!(names(&all.tools), expected);
        let search = named(&all, "search").spec();
        assert_eq!(search.description, format!("Version {version}"));
        assert_eq!(*search.parameters, only(version));
        let called: Vec<_> = all.tool_calls().map(|call| call.name.clone()).collect();
        assert_eq!(called, ["iteration_1"]);

        assert_eq!(last.text(), "Second done");
        let expected: &[&str] = if ends_without_tools {
            &[]
        } else {
            &["iteration_2", "search"]
        };
        assert_eq!(names(&item(last).unwrap().tools), expected);
    }
}

#[tokio::test]
async fn test_loop_response_retains_skill_tools() {
    for is_only_last in [false, true] {
        let (skills, _) = Skills::new();
        let client = FakeClient::default();
        let twice = times(2);
        let twice = if is_only_last {
            twice.only_last_answer()
        } else {
            twice
        };
        let agent = looping(client.clone(), skills, twice);
        for answer in run(&agent, "Test", false).await.all {
            assert_eq!(names(&item(&answer).unwrap().tools), SKILL_TOOLS);
        }
        assert_eq!(client.calls(), 2);
    }
}
