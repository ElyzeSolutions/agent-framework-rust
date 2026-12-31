//! Who can answer what, and what a changed workflow does with an old checkpoint.

use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use agent_framework_core::types::ErrorKind;
use agent_framework_workflows::{
    CheckpointStorage as _, Context, Executor, FunctionWorkflow, InMemoryCheckpointStorage,
    RunContext, Selection, Step, SubWorkflow, SubWorkflowRequest, Workflow, WorkflowBuilder,
};

#[tokio::test]
async fn future_question_cannot_be_answered_in_advance() {
    let wf = FunctionWorkflow::builder("review", |n: i64, run: RunContext| async move {
        let price: i64 = run.ask_with_id("price", n).await?;
        run.ask_with_id::<_, bool>("approve", price).await
    })
    .build();
    let first = wf.run(1_i64).await.unwrap();
    assert_eq!(first.requests().len(), 1);
    let result = wf
        .resume()
        .answer("price", 100_i64)
        .answer("approve", true)
        .await;
    assert!(result.is_err(), "{result:?}");
}

fn asking(name: &str) -> Workflow {
    let start = Executor::builder("ask")
        .on(|q: String, ctx: Context| async move {
            ctx.ask_with_id::<_, bool>("id", q);
            Ok(())
        })
        .on_answer(
            |q: String, yes: bool, ctx: Context<(), String>| async move {
                if yes {
                    ctx.output(q);
                }
                Ok(())
            },
        )
        .build()
        .unwrap();
    WorkflowBuilder::new(&start).name(name).build().unwrap()
}

#[tokio::test]
async fn one_request_cannot_run_the_handler_twice() {
    let wf = asking("review");
    wf.run("charge".to_owned()).await.unwrap();
    if let Ok(done) = wf.resume().answer("id", true).answer("id", true).await {
        assert_eq!(done.outputs::<String>(), ["charge"]);
    }
}

#[tokio::test]
async fn open_id_cannot_be_reassigned() {
    let wf = asking("review");
    wf.run("first".to_owned()).await.unwrap();
    let _second = wf.run("second".to_owned()).await;
    let done = wf.resume().answer("id", true).await.unwrap();
    assert_eq!(done.outputs::<String>(), ["first"]);
}

#[tokio::test]
async fn checkpoint_belongs_to_named_workflow() {
    let a = asking("purchase");
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    a.run("private".to_owned())
        .storage(Arc::<InMemoryCheckpointStorage>::clone(&storage))
        .await
        .unwrap();
    let id = a.last_checkpoint_id().unwrap();
    let result = asking("refund")
        .resume()
        .checkpoint(id)
        .storage(storage)
        .answer("id", true)
        .await;
    assert!(result.is_err(), "{result:?}");
}

fn forward(id: &str) -> Executor {
    Executor::function(id, |s: String, ctx: Context<String>| async move {
        ctx.send(s);
        Ok(())
    })
    .unwrap()
}

#[tokio::test]
async fn failed_target_stops_large_fan_out() {
    let start = forward("start");
    let mut nodes = vec![
        Executor::function("blocked", |_: String, _: Context| async {
            std::future::pending().await
        })
        .unwrap(),
        Executor::function("failed", |_: String, _: Context| async {
            Err("offline".into())
        })
        .unwrap(),
    ];
    nodes.extend((0..32).map(|i| forward(&format!("node{i}"))));
    let wf = WorkflowBuilder::new(&start)
        .fan_out(&start, &nodes)
        .build()
        .unwrap();
    let result = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        wf.run("go".to_owned()).into_future(),
    )
    .await;
    assert!(result.expect("target error was never delivered").is_err());
}

#[tokio::test]
async fn reordered_join_rejects_old_checkpoint() {
    let [start, a, b] = ["start", "a", "b"].map(forward);
    let join = Executor::function("join", |_: Vec<String>, _: Context| async { Ok(()) }).unwrap();
    let make = |sources| {
        WorkflowBuilder::new(&start)
            .name("combine")
            .fan_out(&start, [&a, &b])
            .fan_in(sources, &join)
            .build()
            .unwrap()
    };
    let first = make([&a, &b]);
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    first
        .run("go".to_owned())
        .storage(Arc::<InMemoryCheckpointStorage>::clone(&storage))
        .await
        .unwrap();
    let all = storage.list("combine").await.unwrap();
    let id = all
        .iter()
        .find(|cp| cp.iteration_count == 2)
        .unwrap()
        .checkpoint_id
        .clone();
    assert!(
        make([&b, &a])
            .resume()
            .checkpoint(id)
            .storage(storage)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn cached_parent_does_not_skip_a_later_child_call() {
    let count = Arc::new(AtomicI64::new(0));
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let build = || {
        let counter = Arc::clone(&count);
        let issue = Step::new("issue", move |_: i64, _: RunContext| {
            let serial = counter.fetch_add(1, Ordering::SeqCst);
            async move { Ok(serial) }
        });
        FunctionWorkflow::builder("tickets", move |n: i64, run: RunContext| {
            let outside = issue.clone();
            let inside = issue.clone();
            async move {
                let parent =
                    Step::new("order", move |n: i64, ctx: RunContext| ctx.step(&inside, n));
                run.step(&parent, n).await?;
                let _: bool = run.ask_with_id("another", n).await?;
                run.step(&outside, n).await
            }
        })
        .checkpoints(Arc::<InMemoryCheckpointStorage>::clone(&storage))
        .build()
    };
    let first = build().run(1_i64).await.unwrap();
    assert_eq!(first.requests().len(), 1);
    assert_eq!(count.load(Ordering::SeqCst), 1);
    let cp = storage.latest("tickets").await.unwrap().unwrap();
    let result = build()
        .resume()
        .checkpoint(cp.checkpoint_id)
        .answer("another", true)
        .await
        .unwrap();
    assert_eq!(result.outputs::<i64>(), [1]);
    assert_eq!(count.load(Ordering::SeqCst), 2);
}

/// Two workflows inside of one, that ask with the same id. The first question keeps its place, and the second one is an error.
#[tokio::test]
async fn two_inner_workflows_cannot_share_an_id() {
    let start = forward("start");
    let step = |id: &str| {
        let inner = SubWorkflow::new(id, &asking("inner")).propagate_requests();
        inner.build().unwrap()
    };
    let (one, two) = (step("one"), step("two"));
    let build = WorkflowBuilder::new(&start).fan_out(&start, [&one, &two]);
    let error = build.build().unwrap().run("go".to_owned()).await;
    let error = error.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue, "{error}");
    assert!(error.to_string().contains("still open"), "{error}");
}

/// The executor that answers for a person keeps an old request. Its answer does not count for the next question.
#[tokio::test]
async fn a_late_answer_does_not_reach_the_next_question() {
    let kept = Arc::new(std::sync::Mutex::new(None));
    let inner = SubWorkflow::new("inner", &asking("inner")).build().unwrap();
    let judge = Executor::function(
        "judge",
        move |request: SubWorkflowRequest, ctx: Context<agent_framework_workflows::Any>| {
            // The second time this is the first question again.
            let first = kept.lock().unwrap().get_or_insert(request.clone()).clone();
            async move {
                ctx.send(first.answer(true)?);
                Ok(())
            }
        },
    )
    .unwrap();
    let show = Executor::function(
        "show",
        |text: String, ctx: Context<(), String>| async move {
            ctx.output(text);
            Ok(())
        },
    );
    let workflow = WorkflowBuilder::new(&inner)
        .edge(&inner, &judge)
        .edge(&judge, &inner)
        .edge(&inner, show.unwrap())
        .build()
        .unwrap();
    let first = workflow.run("buy bread".to_owned()).await.unwrap();
    assert_eq!(first.outputs::<String>(), ["buy bread"]);
    let second = workflow.run("buy a house".to_owned()).await.unwrap();
    assert_eq!(second.outputs::<String>(), Vec::<String>::new());
}

/// A selection gets the ids of the targets in their order, so another order is another graph.
#[test]
fn the_order_of_chosen_targets_is_in_the_signature() {
    let [start, a, b] = ["start", "a", "b"].map(forward);
    let sign = |targets: [&Executor; 2], selection: Option<Selection>| {
        let build = WorkflowBuilder::new(&start);
        let build = match selection {
            Some(selection) => build.fan_out_select(&start, targets, selection),
            None => build.fan_out(&start, targets),
        };
        build.build().unwrap().signature_hash().to_owned()
    };
    let first = || Some(Selection::new("first", |_: &String, ids| ids[..1].to_vec()));
    assert_ne!(sign([&a, &b], first()), sign([&b, &a], first()));
    assert_eq!(sign([&a, &b], None), sign([&b, &a], None));
}

/// Asks two times with one id, as a loop does.
#[tokio::test]
async fn one_answer_does_not_count_for_two_questions() {
    let workflow = FunctionWorkflow::builder("loop", |_: i64, run: RunContext| async move {
        let one: bool = run.ask_with_id("approve", 1_i64).await?;
        let two: bool = run.ask_with_id("approve", 1000_i64).await?;
        Ok(one && two)
    });
    let workflow = workflow.build();
    workflow.run(1_i64).await.unwrap();
    let error = workflow.resume().answer("approve", true).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue, "{error}");
    assert!(error.to_string().contains("another question"), "{error}");
}

/// The price changes between the question and the answer. The person agreed to the old one.
#[tokio::test]
async fn an_answer_does_not_count_for_a_changed_question() {
    let price = Arc::new(AtomicI64::new(100));
    let own = Arc::clone(&price);
    let workflow = FunctionWorkflow::builder("price", move |_: i64, run: RunContext| {
        let price = own.load(Ordering::SeqCst);
        async move { run.ask_with_id::<_, bool>("approve", price).await }
    });
    let workflow = workflow.build();
    workflow.run(1_i64).await.unwrap();
    price.store(5000, Ordering::SeqCst);
    let error = workflow.resume().answer("approve", true).await.unwrap_err();
    assert!(error.to_string().contains("changed"), "{error}");
    price.store(100, Ordering::SeqCst);
    let result = workflow.resume().answer("approve", true).await.unwrap();
    assert_eq!(result.outputs::<bool>(), [true]);
}

/// The same answer can come again with the next one. Another answer to a closed question is refused.
#[tokio::test]
async fn a_given_answer_does_not_change() {
    let workflow = FunctionWorkflow::builder("two", |_: i64, run: RunContext| async move {
        let one: bool = run.ask_with_id("one", 1_i64).await?;
        let two: bool = run.ask_with_id("two", 2_i64).await?;
        Ok(vec![one, two])
    });
    let workflow = workflow.build();
    workflow.run(1_i64).await.unwrap();
    workflow.resume().answer("one", false).await.unwrap();
    let run = workflow.resume().answer("one", true).answer("two", true);
    assert_eq!(run.await.unwrap_err().kind(), ErrorKind::InvalidValue);
    let run = workflow.resume().answer("one", false).answer("two", true);
    let result = run.await.unwrap();
    assert_eq!(result.outputs::<Vec<bool>>(), [[false, true]]);
}
