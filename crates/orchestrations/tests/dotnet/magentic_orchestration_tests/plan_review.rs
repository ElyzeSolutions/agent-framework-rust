//! A person looks at the plan.

use std::sync::Arc;

use agent_framework_orchestrations::{MagenticPlanReviewRequest, MagenticPlanReviewResponse};
use agent_framework_testkit::ScriptedAgent;
use agent_framework_workflows::{
    CheckpointStorage, InMemoryCheckpointStorage, RequestInfo, Workflow, WorkflowEvent, WorkflowRun,
};

use crate::common::{done, outputs, pairs, streamed};
use crate::magentic::{ledger, replay, satisfied, shown, team, warnings, work};

fn review(events: &[WorkflowEvent]) -> (RequestInfo, MagenticPlanReviewRequest) {
    let mut events = events.iter().rev();
    let request = events.find_map(|event| match event {
        WorkflowEvent::Request(request) => Some(request.clone()),
        _ => None,
    });
    let request = request.unwrap();
    let question = request.data.get().unwrap();
    (request, question)
}

/// A program that starts again for each answer.
struct Restarts {
    manager: Arc<ScriptedAgent>,
    storage: Arc<InMemoryCheckpointStorage>,
    stalls: usize,
}

impl Restarts {
    fn new(manager: Arc<ScriptedAgent>, stalls: usize) -> Self {
        Self {
            manager,
            storage: Arc::default(),
            stalls,
        }
    }

    fn workflow(&self) -> Workflow {
        let storage: Arc<InMemoryCheckpointStorage> = Arc::clone(&self.storage);
        let builder = team(&self.manager)
            .plan_review(true)
            .max_stalls(self.stalls);
        builder.checkpoints(storage).build().unwrap()
    }

    async fn answer(
        &self,
        request: &RequestInfo,
        answer: MagenticPlanReviewResponse,
    ) -> Vec<WorkflowEvent> {
        let last = self.storage.latest("Magentic").await.unwrap().unwrap();
        let run = self.workflow().resume().checkpoint(&*last.checkpoint_id);
        streamed(run.answer(&*request.request_id, answer)).await
    }
}

#[tokio::test]
async fn plan_review_multiple_revisions_async() {
    let manager = replay([
        "Initial facts",
        "Initial plan - too vague",
        "Revised facts v2",
        "Revised plan v2",
        "Revised facts v3",
        "Revised plan v3",
        &satisfied(),
        "Completed after multiple revisions",
    ]);
    let program = Restarts::new(Arc::clone(&manager), 3);
    let mut events = streamed(program.workflow().run("Execute task".to_owned())).await;
    for (plan, change) in [
        ("Initial plan", "Too vague, add more detail"),
        ("Revised plan v2", "Still needs more work on step 3"),
    ] {
        let (request, question) = review(&events);
        assert!(question.plan.text().contains(plan));
        events = program.answer(&request, question.revise(change)).await;
        assert_eq!(shown(&events), ["replan"]);
        let asked = manager.requests().pop().unwrap().input;
        assert!(asked.iter().any(|message| message.text() == change));
    }
    let (request, question) = review(&events);
    assert!(question.plan.text().contains("Revised plan v3"));
    let events = program.answer(&request, question.approve()).await;
    let expected = pairs(&[(
        "magentic_orchestrator",
        "Completed after multiple revisions",
    )]);
    assert_eq!(outputs(&events), expected);
}

#[tokio::test]
async fn plan_review_on_stall_replan_async() {
    let manager = replay([
        "Initial facts",
        "Initial plan",
        &ledger(false, true, true, "Worker", "Keep trying"),
        "Fresh facts",
        "Fresh plan",
        &satisfied(),
        "Recovered",
    ]);
    let program = Restarts::new(manager, 0);
    let events = streamed(program.workflow().run("Do task".to_owned())).await;
    let (request, question) = review(&events);
    assert!(!question.is_stalled && question.current_progress.is_none());
    let events = program.answer(&request, question.approve()).await;
    let (request, question) = review(&events);
    assert!(question.plan.text().contains("Fresh plan"));
    assert!(question.is_stalled);
    assert!(question.current_progress.unwrap().is_in_loop.answer);
    let answer = MagenticPlanReviewResponse::approve();
    let events = program.answer(&request, answer).await;
    assert_eq!(
        outputs(&events),
        pairs(&[("magentic_orchestrator", "Recovered")])
    );
}

/// As in Python, the workflow as an agent refuses such a message. The workflow itself ignores it.
#[tokio::test]
async fn plan_review_pending_ignores_unrelated_turns_async() {
    for (is_streamed, revise) in [(false, false), (true, false), (false, true), (true, true)] {
        let mut answers = vec!["Task facts".to_owned(), "Task plan".to_owned()];
        if revise {
            answers.extend(["Updated facts".to_owned(), "Updated plan".to_owned()]);
        }
        let planning = answers.len();
        answers.extend([work("Complete the task"), satisfied(), "The end".to_owned()]);
        let manager = replay(answers);
        let read = |run: WorkflowRun| async move {
            if is_streamed {
                streamed(run).await
            } else {
                done(run).await.events().to_vec()
            }
        };
        let program = Restarts::new(Arc::clone(&manager), 3);
        let events = read(program.workflow().run("Complete the task".to_owned())).await;
        let (mut request, question) = review(&events);
        if revise {
            let events = program
                .answer(&request, question.revise("Add detail"))
                .await;
            let (second, _) = review(&events);
            assert_ne!(second.request_id, request.request_id);
            request = second;
        }
        let last = program.storage.latest("Magentic").await.unwrap().unwrap();
        let workflow = program.workflow();
        read(workflow.resume().checkpoint(&*last.checkpoint_id)).await;
        let events = read(workflow.run("Additional context".to_owned())).await;
        assert!(warnings(&events)[0].contains("waits for the review of its plan"));
        assert_eq!(manager.runs(), planning);
        let answer = MagenticPlanReviewResponse::approve();
        let events = read(workflow.resume().answer(&*request.request_id, answer)).await;
        assert_eq!(
            outputs(&events),
            pairs(&[("magentic_orchestrator", "The end")])
        );
        assert_eq!(manager.runs(), planning + 3);
        let heard = manager.requests().pop().unwrap().input;
        assert!(heard.iter().all(|one| one.text() != "Additional context"));
    }
}
