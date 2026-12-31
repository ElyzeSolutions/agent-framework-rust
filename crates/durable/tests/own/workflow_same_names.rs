//! Two workflows with one name. The scheduler finds the code of a run and of a step only by its name.

use agent_framework_core::types::Result;
use agent_framework_durable::{DurableWorkflow, Tasks};
use agent_framework_workflows::{Context, Executor, SubWorkflow, Workflow, WorkflowBuilder};

use crate::bench::{Shop, pass, single, sink};

/// A workflow `review` that gives this text. Its graph is the same for each text.
fn review(says: &'static str) -> Workflow {
    let run = move |_: String, ctx: Context<(), String>| async move {
        ctx.output(says.to_owned());
        Ok(())
    };
    single("review", &Executor::function("say", run).unwrap())
}

/// `outer` with one workflow at the executor `left` and one at `right`.
fn pair(left: &Workflow, right: &Workflow) -> Workflow {
    let (first, end) = (pass("first"), sink("end"));
    let left = SubWorkflow::new("left", left).build().unwrap();
    let right = SubWorkflow::new("right", right).build().unwrap();
    let build = WorkflowBuilder::new(&first)
        .name("outer")
        .output_from([&end]);
    let build = build.edge(&first, &left).edge(&first, &right);
    let build = build.edge(&left, &end).edge(&right, &end);
    build.build().unwrap()
}

fn register(tasks: &mut Tasks, make: impl Fn() -> Workflow + Send + Sync + 'static) -> Result<()> {
    DurableWorkflow::new(move || Ok(make()))?.register(tasks)
}

#[test]
fn two_inner_workflows_with_one_name_and_other_code_are_refused() {
    let mut tasks = Tasks::new();
    let make = || pair(&review("left"), &review("right"));
    let error = register(&mut tasks, make).unwrap_err();
    assert!(error.message().contains("'review'"), "{error}");
    assert_eq!(tasks.names(), Tasks::new().names());
}

#[tokio::test]
async fn one_inner_workflow_can_stand_at_two_places() {
    let shop = Shop::new("outer", || {
        let both = review("both");
        pair(&both, &both)
    });
    let run = shop.client.start("go").await.unwrap();
    assert_eq!(shop.texts(&run).await, ["both", "both"]);
    shop.close().await;
}

/// The code of the first one would run for both.
#[test]
fn two_outer_workflows_cannot_bring_two_inner_ones_with_one_name() {
    let outer = |name: &'static str, says: &'static str| {
        move || {
            let inner = SubWorkflow::new("inner", &review(says)).build().unwrap();
            single(name, &inner)
        }
    };
    let mut tasks = Tasks::new();
    register(&mut tasks, outer("orders", "an order")).unwrap();
    let before = tasks.names();
    let error = register(&mut tasks, outer("returns", "a return")).unwrap_err();
    assert!(error.message().contains("'review'"), "{error}");
    assert_eq!(tasks.names(), before);

    // The author knows that both come from the same code.
    let make = outer("returns", "an order");
    let form = DurableWorkflow::new(move || Ok(make())).unwrap();
    let typo = form.clone().sharing("revue").register(&mut tasks);
    assert!(typo.unwrap_err().message().contains("'revue'"));
    assert_eq!(tasks.names(), before);
    form.sharing("review").register(&mut tasks).unwrap();
    let names = tasks.names().orchestrations.into_iter();
    let names: Vec<String> = names.map(|one| one.name).collect();
    assert_eq!(names.len(), 3, "{names:?}");
}

/// The word of the author does not count for a workflow with another graph.
#[test]
fn a_shared_workflow_has_the_same_graph() {
    let mut tasks = Tasks::new();
    register(&mut tasks, || single("review", &pass("one"))).unwrap();
    let other = DurableWorkflow::new(|| Ok(single("review", &pass("two")))).unwrap();
    let error = other.sharing("review").register(&mut tasks).unwrap_err();
    assert!(error.message().contains("'review'"), "{error}");
}
