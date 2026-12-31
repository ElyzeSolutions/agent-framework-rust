//! An agent that takes a part of a conversation gets each message one time.

use agent_framework_core::types::{AgentResponse, Message};
use agent_framework_testkit::FakeClient;
use agent_framework_workflows::{
    AgentExecutor, AgentExecutorResponse, Context, Executor, Workflow, WorkflowBuilder,
};
use serde_json::{Value, json};

use crate::bench::{
    Bench, agent, answer_of, branch, different, history, model, seen, wire_ids, wire_texts, with_id,
};

/// An agent that takes the messages at these places.
fn selecting(
    id: &str,
    client: &FakeClient,
    places: impl Fn(usize) -> Vec<usize> + Send + Sync + 'static,
) -> Executor {
    let select = move |messages: Vec<Message>| {
        let places = places(messages.len()).into_iter();
        places.map(|place| messages[place].clone()).collect()
    };
    let executor = AgentExecutor::new(agent(id, client)).id(id).filter(select);
    executor.build().unwrap()
}

/// The seed gives two equal messages to the agent, and later again behind another executor.
fn selection(client: &FakeClient, id: Option<&str>, copies: usize, is_reverse: bool) -> Workflow {
    let seed = history("seed", vec![with_id("equal", id), with_id("equal", id)]);
    let later = branch("later");
    let sink = selecting("sink", client, move |count| {
        let sources: &[usize] = match (count, is_reverse) {
            (2, _) => &[0, 1],
            (_, true) => &[1, 0],
            (_, false) => &[1],
        };
        let sources = sources.iter();
        sources
            .flat_map(|place| std::iter::repeat_n(*place, copies))
            .collect()
    });
    let build = WorkflowBuilder::new(&seed)
        .name("selection")
        .output_from([&sink]);
    let build = build.fan_out(&seed, [&sink, &later]).edge(&later, &sink);
    build.build().unwrap()
}

#[tokio::test]
async fn test_known_selected_occurrences_are_not_redelivered_after_filtering() {
    for id in [None, Some("same-id")] {
        for copies in [1, 2] {
            for is_reverse in [false, true] {
                let core = model(&["one", "two"]);
                let workflow = selection(&core, id, copies, is_reverse);
                workflow.run("go".to_owned()).await.unwrap();
                assert_eq!(core.calls(), 2);

                let client = model(&["one", "two"]);
                let kept = client.clone();
                let mut bench = Bench::new(move || selection(&kept, id, copies, is_reverse));
                bench.run("selection", "root", json!("go")).await;
                let [(_, first), (_, second)] = &*bench.asked else {
                    panic!("two requests: {:?}", bench.asked);
                };
                assert_eq!(wire_texts(first), vec!["equal"; 2 * copies]);
                assert_eq!(different(wire_ids(first)), 2 * copies);
                assert_eq!(second["contextMessages"], json!([]));
                assert_eq!(wire_ids(second), [""; 0]);
                for call in seen(&client) {
                    let equal = call.iter().filter(|text| text.ends_with(":equal"));
                    assert_eq!(equal.count(), 2 * copies);
                }
            }
        }
    }
}

/// Sends the same conversation so many times to the agents.
fn again(id: &str, talk: Vec<Message>, times: usize) -> Executor {
    let run = move |_: String, ctx: Context<AgentExecutorResponse>| {
        for _ in 0..times {
            ctx.send(answer_of(
                "source",
                AgentResponse::new(talk.clone()),
                talk.clone(),
            ));
        }
        async { Ok(()) }
    };
    Executor::function(id, run).unwrap()
}

#[tokio::test]
async fn test_equal_new_emissions_never_share_selection_copy_receipts() {
    for id in [None, Some("same-id")] {
        let client = model(&["one", "two", "three"]);
        let mut bench = Bench::new(move || {
            let seed = again("seed", vec![with_id("equal", id)], 3);
            let sink = selecting("sink", &client, |_| vec![0, 0]);
            let build = WorkflowBuilder::new(&seed).name("new");
            build.edge(&seed, &sink).build().unwrap()
        });
        bench.run("new", "root", json!("go")).await;
        assert_eq!(bench.asked.len(), 3);
        for (_, request) in &bench.asked {
            assert_eq!(different(wire_ids(request)), 2);
        }
        let all = bench
            .asked
            .iter()
            .flat_map(|(_, request)| wire_ids(request));
        assert_eq!(different(all), 6);
    }
}

#[tokio::test]
async fn test_two_output_slots_of_same_object_keep_distinct_emission_ids() {
    let client = model(&["one"]);
    let mut bench = Bench::new(move || {
        let same = with_id("equal", Some("same-id"));
        let seed = history("seed", vec![same.clone(), same]);
        let sink = crate::bench::node("sink", &client);
        let build = WorkflowBuilder::new(&seed).name("slots");
        build.edge(&seed, &sink).build().unwrap()
    });
    bench.run("slots", "root", json!("go")).await;
    let [(_, request)] = &*bench.asked else {
        panic!("one request: {:?}", bench.asked);
    };
    assert_eq!(wire_texts(request), ["equal", "equal"]);
    assert_eq!(different(wire_ids(request)), 2);
}

#[tokio::test]
async fn test_selection_copy_receipts_are_isolated_per_target() {
    let clients = [model(&["one"]), model(&["two"])];
    let mut bench = Bench::new(move || {
        let seed = history("seed", vec![with_id("equal", None)]);
        let left = selecting("left", &clients[0], |_| vec![0, 0]);
        let right = selecting("right", &clients[1], |_| vec![0, 0]);
        let build = WorkflowBuilder::new(&seed).name("targets");
        build.fan_out(&seed, [&left, &right]).build().unwrap()
    });
    bench.run("targets", "root", json!("go")).await;
    let ids: Vec<Vec<&str>> = bench
        .asked
        .iter()
        .map(|(_, request)| wire_ids(request))
        .collect();
    let [left, right] = &*ids else {
        panic!("two requests: {ids:?}");
    };
    assert_eq!((left.len(), right.len()), (2, 2));
    // The message is the same one, and the second copy belongs to the agent that made it.
    assert_eq!(left[0], right[0]);
    assert_ne!(left[1], right[1]);
}

/// Joins the conversations of its sources.
fn gather(id: &str) -> Executor {
    let run = |priors: Vec<AgentExecutorResponse>, ctx: Context<AgentExecutorResponse>| {
        let talk = priors
            .into_iter()
            .flat_map(|prior| prior.full_conversation)
            .collect();
        ctx.send(answer_of("join", AgentResponse::default(), talk));
        async { Ok(()) }
    };
    Executor::function(id, run).unwrap()
}

/// The requests of an agent behind two branches with the same first message.
async fn joined(is_first: bool, places: fn(usize) -> Vec<usize>) -> Vec<Value> {
    let client = model(&["one", "two"]);
    let mut bench = Bench::new(move || {
        let seed = history("seed", vec![with_id("ancestor", Some("ancestor"))]);
        let (left, right, join) = (branch("left"), branch("right"), gather("join"));
        let sink = selecting("sink", &client, places);
        let build = WorkflowBuilder::new(&seed).name("branches");
        let build = if is_first {
            build.fan_out(&seed, [&sink, &left, &right])
        } else {
            build.fan_out(&seed, [&left, &right])
        };
        let build = build.fan_in([&left, &right], &join).edge(&join, &sink);
        build.build().unwrap()
    });
    bench.run("branches", "root", json!("go")).await;
    bench
        .asked
        .into_iter()
        .map(|(_, request)| request)
        .collect()
}

#[tokio::test]
async fn test_full_projection_of_shared_ancestor_copies_still_collapses_one_occurrence() {
    let requests = joined(false, |count| (0..count).collect()).await;
    let [request] = &*requests else {
        panic!("one request: {requests:?}");
    };
    assert_eq!(wire_texts(request), ["ancestor", "left", "right"]);
    assert_eq!(different(wire_ids(request)), 3);
}

#[tokio::test]
async fn test_registered_branch_join_does_not_redeliver_ancestor_when_one_slot_is_repeated() {
    let places = |count| {
        if count == 1 {
            vec![0, 0]
        } else {
            vec![0, 2, 0]
        }
    };
    let requests = joined(true, places).await;
    let [first, second] = &*requests else {
        panic!("two requests: {requests:?}");
    };
    assert_eq!(different(wire_ids(first)), 2);
    assert_eq!(wire_ids(second), [""; 0]);
    assert_eq!(second["contextMessages"], json!([]));
}

#[tokio::test]
async fn test_adding_repetition_does_not_turn_inherited_branch_slots_into_new_emissions() {
    // The two copies of the branches are one message. Only the third one is new.
    let requests = joined(
        true,
        |count| if count == 1 { vec![0] } else { vec![0, 2, 0] },
    )
    .await;
    let [first, second] = &*requests else {
        panic!("two requests: {requests:?}");
    };
    assert_eq!(wire_texts(second), ["ancestor"]);
    assert_ne!(wire_ids(first), wire_ids(second));
}

#[tokio::test]
async fn test_branch_aliases_keep_shared_ancestry_but_explicit_repetitions_have_stable_ranks() {
    let requests = joined(true, |count| {
        if count == 1 {
            vec![0, 0]
        } else {
            vec![0, 0, 0]
        }
    })
    .await;
    let [first, second] = &*requests else {
        panic!("two requests: {requests:?}");
    };
    assert_eq!(different(wire_ids(first)), 2);
    // The agent has two copies already.
    assert_eq!(wire_texts(second), ["ancestor"]);
    assert!(!wire_ids(first).contains(&wire_ids(second)[0]));
}

#[tokio::test]
async fn test_sdk_episode_replay_rebuilds_known_selection_receipts() {
    for copies in [1, 2] {
        let client = model(&["one", "two"]);
        let kept = client.clone();
        let mut bench = Bench::new(move || selection(&kept, Some("same-id"), copies, false));
        let mut turn = bench.start("selection", "root", json!("go")).await;
        while !turn.todo.is_empty() {
            // Each step comes to a worker that knows nothing.
            bench.same_after_restart("root", &turn).await;
            let results = [bench.perform("root", &turn.todo[0]).await];
            let mut results = Vec::from(results);
            for todo in turn.todo.iter().skip(1) {
                results.push(bench.perform("root", todo).await);
            }
            turn = bench.feed("root", results).await;
        }
        assert!(turn.end.is_some());
        assert_eq!(client.calls(), 2);
        assert_eq!(wire_ids(&bench.asked[0].1).len(), 2 * copies);
        assert_eq!(wire_ids(&bench.asked[1].1), [""; 0]);
    }
}
