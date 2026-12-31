//! The results of the agents of a workflow, and of the workflow itself.

use agent_framework_core::types::Message;
use agent_framework_evaluation::RunStatus;
use agent_framework_testkit::tool;
use agent_framework_workflows::WorkflowEvent;
use agent_framework_workflows::evaluation::{
    WorkflowCase, WorkflowEvaluation, agent_items, overall_item,
};

use crate::scored::{Recorder, Speaker, chain, completed, done, invoked, output};

/// An agent that gave one answer to one question.
fn turn(id: &str, question: &str, answer: &str) -> [WorkflowEvent; 2] {
    let answer = vec![Message::assistant(answer)];
    [
        invoked(id, question.to_owned()),
        completed(id, done(id, answer, &[question])),
    ]
}

fn start(question: &str) -> [WorkflowEvent; 2] {
    [
        invoked("input-conversation", question.to_owned()),
        completed("input-conversation", Vec::new()),
    ]
}

fn said(text: &str) -> WorkflowEvent {
    output(vec![Message::assistant(text)])
}

mod test_extract_agent_eval_data {
    use super::*;

    #[test]
    fn test_extracts_single_agent() {
        let items = agent_items(&turn("planner", "Plan a trip", "Plan is ready"), None).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items["planner"].len(), 1);
        assert_eq!(items["planner"][0].query(), "Plan a trip");
        assert_eq!(items["planner"][0].response(), "Plan is ready");
        assert_eq!(items["planner"][0].conversation().len(), 2);
    }

    #[test]
    fn test_extracts_multiple_agents() {
        let mut events = turn("planner", "Plan a trip", "Plan done").to_vec();
        events.extend(turn("booker", "Book flight", "Booked!"));
        let items = agent_items(&events, None).unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items["planner"][0].response(), "Plan done");
        assert_eq!(items["booker"][0].query(), "Book flight");
        assert_eq!(items["booker"][0].response(), "Booked!");
    }

    #[test]
    fn test_skips_internal_executors() {
        let mut events = Vec::new();
        // Also an answer of an agent does not count here.
        for name in ["input-conversation", "End", "end-conversation", "_internal"] {
            events.extend(turn(name, "hello", "hello"));
        }
        events.extend(turn("planner", "Go", "Done"));
        let items = agent_items(&events, None).unwrap();
        assert_eq!(items.keys().collect::<Vec<_>>(), ["planner"]);
    }

    #[test]
    fn test_resolves_agent_from_workflow() {
        let agent = Speaker::new("my-agent", "", vec![tool("search", &[], |_| String::new())]);
        let events = turn("my-agent", "Do it", "Done");
        let items = agent_items(&events, Some(&chain(&[&agent]))).unwrap();
        assert_eq!(items.len(), 1);
        let tools = &items["my-agent"][0].tools;
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].name(), "search");
    }
}

mod test_extract_overall_query {
    use super::*;

    #[test]
    fn test_extracts_string_query() {
        let events = [invoked("input", "Plan a trip".to_owned()), said("Done")];
        let item = overall_item(&events).unwrap().unwrap();
        assert_eq!(item.query(), "Plan a trip");
    }

    #[test]
    fn test_extracts_message_query() {
        let question = vec![Message::user("What's the weather?")];
        let events = [invoked("input", question), said("Sunny")];
        let item = overall_item(&events).unwrap().unwrap();
        assert_eq!(item.query(), "What's the weather?");
    }

    #[test]
    fn test_returns_none_for_empty() {
        assert!(overall_item(&[]).unwrap().is_none());
    }
}

mod test_evaluate_workflow {
    use std::sync::atomic::Ordering;

    use agent_framework_core::types::ErrorKind;

    use super::*;

    /// A workflow that is only a name for finished runs.
    fn any() -> agent_framework_workflows::Workflow {
        chain(&[&Speaker::new("agent", "", Vec::new())])
    }

    #[tokio::test]
    async fn test_post_hoc_with_workflow_result() {
        let mut events = start("Write about Paris").to_vec();
        events.extend(turn("writer", "Write about Paris", "Draft written"));
        events.extend(turn("reviewer", "Review: Draft written", "Looks good!"));
        events.push(said("Final reviewed output"));
        let workflow = any();
        let results = WorkflowEvaluation::new(&workflow, [WorkflowCase::finished(events)])
            .evaluator(Recorder::default())
            .only_agents()
            .run()
            .await
            .unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].status, RunStatus::COMPLETED);
        assert_eq!(results[0].counts, None);
        assert!(results[0].all_passed());
        let agents: Vec<_> = results[0].sub_results.keys().collect();
        assert_eq!(agents, ["reviewer", "writer"]);
    }

    #[tokio::test]
    async fn test_with_queries_runs_workflow() {
        let agent = Speaker::new("agent", "Response", Vec::new());
        let recorder = Recorder::default();
        let results = WorkflowEvaluation::new(&chain(&[&agent]), ["Test query"])
            .evaluator(recorder.clone())
            .only_agents()
            .run()
            .await
            .unwrap();
        assert_eq!(agent.runs.load(Ordering::SeqCst), 1);
        assert_eq!(results[0].sub_results["agent"].passed(), 1);
        let item = &recorder.runs()[0].1[0];
        assert_eq!(
            (item.query(), item.response()),
            ("Test query".to_owned(), "Response".to_owned())
        );
    }

    #[tokio::test]
    async fn test_overall_plus_per_agent() {
        let mut events = start("Plan trip").to_vec();
        events.extend(turn("planner", "Plan trip", "Plan done"));
        events.push(said("Trip planned!"));
        let recorder = Recorder::default();
        let workflow = any();
        let results = WorkflowEvaluation::new(&workflow, [WorkflowCase::finished(events)])
            .evaluator(recorder.clone())
            .name("Trip")
            .run()
            .await
            .unwrap();
        assert_eq!(results[0].sub_results["planner"].passed(), 1);
        assert_eq!(results[0].status, RunStatus::COMPLETED);
        assert_eq!(results[0].passed(), 1);
        let runs = recorder.runs();
        let names: Vec<_> = runs.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["Trip — planner", "Trip — overall"]);
        assert_eq!(runs[1].1[0].query(), "Plan trip");
        assert_eq!(runs[1].1[0].response(), "Trip planned!");
    }

    #[tokio::test]
    async fn test_no_result_or_queries_raises() {
        let workflow = any();
        let none: [WorkflowCase; 0] = [];
        let evaluation = WorkflowEvaluation::new(&workflow, none).evaluator(Recorder::default());
        let error = evaluation.run().await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
        assert!(error.to_string().contains("Provide either"), "{error}");
    }

    #[tokio::test]
    async fn test_per_agent_only() {
        let events = turn("agent-a", "Do stuff", "Done").to_vec();
        let recorder = Recorder::default();
        let workflow = any();
        let results = WorkflowEvaluation::new(&workflow, [WorkflowCase::finished(events)])
            .evaluator(recorder.clone())
            .only_agents()
            .run()
            .await
            .unwrap();
        assert_eq!(results[0].sub_results["agent-a"].passed(), 1);
        assert_eq!(recorder.runs().len(), 1);
    }

    #[tokio::test]
    async fn test_overall_eval_excludes_tool_evaluators() {
        // An evaluator decides with the tools of an item what it measures.
        let weather = tool("get_weather", &[], |_| String::new());
        let agent = Speaker::new("researcher", "Weather is sunny", vec![weather]);
        let recorder = Recorder::default();
        WorkflowEvaluation::new(&chain(&[&agent]), ["What's the weather?"])
            .evaluator(recorder.clone())
            .run()
            .await
            .unwrap();
        let runs = recorder.runs();
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].1[0].tools.len(), 1);
        assert!(runs[1].0.ends_with("overall"));
        assert_eq!(runs[1].1[0].tools.len(), 0);
    }

    #[tokio::test]
    async fn test_per_agent_excludes_tool_evaluators_when_no_tools() {
        let weather = tool("get_weather", &[], |_| String::new());
        let researcher = Speaker::new("researcher", "Weather is sunny", vec![weather]);
        let planner = Speaker::new("planner", "Trip planned", Vec::new());
        let recorder = Recorder::default();
        WorkflowEvaluation::new(&chain(&[&researcher, &planner]), ["Check weather"])
            .evaluator(recorder.clone())
            .only_agents()
            .run()
            .await
            .unwrap();
        let runs = recorder.runs();
        let tools: Vec<_> = runs.iter().map(|(_, items)| items[0].tools.len()).collect();
        assert!(runs[0].0.ends_with("planner"));
        assert_eq!(tools, [0, 1]);
    }

    #[tokio::test]
    async fn test_expected_output_stamps_overall_items() {
        let agent = Speaker::new("agent", "Final answer", Vec::new());
        let recorder = Recorder::default();
        let case = WorkflowCase::from("Test query").expect_output("Expected answer");
        let results = WorkflowEvaluation::new(&chain(&[&agent]), [case])
            .evaluator(recorder.clone())
            .run()
            .await
            .unwrap();
        assert_eq!(results[0].status, RunStatus::COMPLETED);
        let runs = recorder.runs();
        assert_eq!(runs[0].1[0].expected_output, None);
        let expected = runs[1].1[0].expected_output.as_deref();
        assert_eq!(expected, Some("Expected answer"));
    }

    #[tokio::test]
    async fn test_expected_output_with_num_repetitions() {
        let agent = Speaker::new("agent", "Final answer", Vec::new());
        let recorder = Recorder::default();
        let case = WorkflowCase::from("Test query").expect_output("Expected answer");
        WorkflowEvaluation::new(&chain(&[&agent]), [case])
            .evaluator(recorder.clone())
            .repetitions(2)
            .run()
            .await
            .unwrap();
        assert_eq!(agent.runs.load(Ordering::SeqCst), 2);
        let runs = recorder.runs();
        let (_, items) = &runs[1];
        assert_eq!(items.len(), 2);
        for item in items {
            assert_eq!(item.expected_output.as_deref(), Some("Expected answer"));
        }
    }
}
