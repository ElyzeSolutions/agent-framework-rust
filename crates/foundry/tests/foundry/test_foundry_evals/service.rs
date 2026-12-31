//! The connection, the settings and a whole run.

use agent_framework_core::Environment;
use agent_framework_core::types::{Content, Message, Role};
use agent_framework_evaluation::{EvalItem, Evaluator as _, RunStatus};
use agent_framework_foundry::evals::builtin;
use agent_framework_foundry::{FoundryChatClient, FoundryEvals, FoundryEvalsBuilder};
use serde_json::json;

use crate::evals::{Runs, asked, completed, evaluate, item, tool};
use crate::foundry::{ENDPOINT, Tokens};

/// The settings of a program that names no project object.
fn alone(variables: &[(&str, &str)]) -> FoundryEvalsBuilder {
    let known = Environment::empty().with("FOUNDRY_PROJECT_ENDPOINT", ENDPOINT);
    let known = variables
        .iter()
        .fold(known, |known, (name, value)| known.with(*name, *value));
    let builder = FoundryEvals::builder().environment(known);
    builder.credential(Tokens::default())
}

fn chat(runs: &Runs, model: &str) -> FoundryChatClient {
    let builder = FoundryChatClient::builder().model(model);
    builder.project(runs.project()).build().unwrap()
}

mod test_foundry_evals {
    use super::*;

    #[test]
    fn test_auto_created_client_model_precedence() {
        let model = |builder: FoundryEvalsBuilder| builder.build().unwrap().model().to_owned();
        assert_eq!(model(alone(&[]).model("explicit-model")), "explicit-model");
        assert_eq!(model(alone(&[("FOUNDRY_MODEL", "env-model")])), "env-model");
        assert_eq!(model(alone(&[])), "gpt-4o");
        assert_eq!(model(alone(&[("FOUNDRY_MODEL", "")])), "gpt-4o");
    }

    #[test]
    fn test_injected_client_does_not_auto_create_chat_client() {
        let runs = Runs::good();
        let variables = Environment::empty().with("FOUNDRY_MODEL", "env-model");
        let builder = || FoundryEvals::builder().environment(variables.clone());
        // There is no address and no credential, so a new connection would fail.
        let builders = [
            builder()
                .client(&chat(&runs, "other"))
                .model("explicit-model"),
            builder().project(runs.project()).model("explicit-model"),
        ];
        for builder in builders {
            let evals = builder.build().unwrap();
            assert_eq!(evals.model(), "explicit-model");
            evaluate(&evals, &[item()]).unwrap();
        }
        assert_eq!(runs.names(1).len(), 3);
    }

    #[test]
    fn test_constructor_with_openai_client() {
        let evals = FoundryEvals::builder().client(&chat(&Runs::good(), "gpt-4o"));
        let evals = evals.build().unwrap();
        assert_eq!(evals.name(), "Microsoft Foundry");
        assert_eq!(evals.model(), "gpt-4o");
    }

    #[test]
    fn test_constructor_with_project_client() {
        let evals = FoundryEvals::builder().project(Runs::good().project());
        assert_eq!(
            evals.model("gpt-4o").build().unwrap().name(),
            "Microsoft Foundry"
        );
    }

    #[test]
    fn test_constructor_no_client_auto_creates_from_env() {
        assert!(alone(&[]).model("gpt-4o").build().is_ok());
        let nothing = FoundryEvals::builder().environment(Environment::empty());
        assert!(nothing.model("gpt-4o").build().is_err());
    }

    #[test]
    fn test_name_property() {
        let evals = Runs::good().evals().build().unwrap();
        assert_eq!(evals.name(), "Microsoft Foundry");
    }

    #[test]
    fn test_evaluators_passed_in_constructor() {
        let runs = Runs::good();
        let evals = runs.evals().evaluators(["relevance", "coherence"]);
        evaluate(&evals.build().unwrap(), &[item()]).unwrap();
        assert_eq!(runs.names(0), ["builtin.relevance", "builtin.coherence"]);
    }

    #[test]
    fn test_evaluate_calls_evals_api() {
        let score = json!({"name": "relevance", "score": 5, "reason": "Relevant response"});
        let found = json!({"id": "output_item_1", "status": "pass", "results": [score]});
        let runs = Runs::new([completed(2)], [json!({"data": [found]})]);
        let evals = runs.evals().evaluator(builtin::RELEVANCE).build().unwrap();
        let items = [asked("Hello", "Hi there!"), asked("Weather?", "Sunny.")];
        let results = evaluate(&evals, &items).unwrap();
        assert_eq!(results.status, RunStatus::COMPLETED);
        assert_eq!((&*results.eval_id, &*results.run_id), ("eval_1", "run_1"));
        let url = results.report_url.as_deref();
        assert_eq!(url, Some("https://ai.azure.com/run_1"));
        assert!(results.all_passed());
        assert_eq!((results.passed(), results.failed()), (2, 0));
        let [item] = results.items.as_slice() else {
            panic!("one item: {results:?}");
        };
        assert_eq!(
            (&*item.item_id, item.status.as_str()),
            ("output_item_1", "pass")
        );
        assert_eq!(item.scores.len(), 1);
        assert_eq!(item.scores[0].name, "relevance");
        assert!((item.scores[0].score - 5.0).abs() < f64::EPSILON);
        let definition = runs.definition();
        assert_eq!(definition["name"], "Agent Framework Eval");
        assert_eq!(definition["data_source_config"]["type"], "custom");
        assert_eq!(runs.source()["type"], "jsonl");
        assert_eq!(runs.rows().len(), 2);
        let paths: Vec<_> = runs.requests().into_iter().map(|it| it.path).collect();
        let run = "openai/v1/evals/eval_1/runs/run_1";
        let expected = [
            "openai/v1/evals".to_owned(),
            "openai/v1/evals/eval_1/runs".to_owned(),
            run.to_owned(),
            format!("{run}/output_items"),
        ];
        assert_eq!(paths, expected);
    }

    #[test]
    fn test_evaluate_uses_default_evaluators() {
        let runs = Runs::good();
        evaluate(&runs.evals().build().unwrap(), &[item()]).unwrap();
        let expected = [
            "builtin.relevance",
            "builtin.coherence",
            "builtin.task_adherence",
        ];
        assert_eq!(runs.names(0), expected);
    }

    #[test]
    fn test_evaluate_uses_dataset_path() {
        let runs = Runs::good();
        let items = [asked("What's the weather?", "Sunny")];
        evaluate(&runs.evals().build().unwrap(), &items).unwrap();
        assert_eq!(runs.source()["type"], "jsonl");
        assert_eq!(runs.rows()[0]["query"], "What's the weather?");
    }

    #[test]
    fn test_evaluate_with_tool_items_uses_dataset_path() {
        let runs = Runs::good();
        let evals = runs.evals().evaluator(builtin::TOOL_CALL_ACCURACY);
        let item = item().with_tools([tool("my_tool")]);
        evaluate(&evals.build().unwrap(), &[item]).unwrap();
        assert_eq!(runs.source()["type"], "jsonl");
        let expected = json!([{
            "name": "my_tool",
            "description": "my_tool tool",
            "parameters": {"type": "object", "properties": {"city": {"type": "string"}}},
        }]);
        assert_eq!(runs.rows()[0]["tool_definitions"], expected);
    }

    #[test]
    fn test_evaluate_ground_truth_in_dataset() {
        let runs = Runs::good();
        let evals = runs.evals().evaluator(builtin::SIMILARITY);
        let item = asked("What is 2+2?", "4").with_expected_output("4");
        evaluate(&evals.build().unwrap(), &[item]).unwrap();
        assert_eq!(runs.source()["type"], "jsonl");
        assert_eq!(runs.rows()[0]["ground_truth"], "4");
        let schema = &runs.definition()["data_source_config"]["item_schema"];
        assert!(schema["properties"]["ground_truth"].is_object());
    }

    #[test]
    fn test_evaluate_image_content_in_dataset() {
        let url = "https://example.com/photo.jpg";
        let image = Content::uri(url, Some("image/jpeg")).unwrap();
        let question = vec![Content::text("Describe this image"), image];
        let question = Message::new(Role::USER, question);
        let answer = Message::assistant("A beautiful sunset over the ocean.");
        let runs = Runs::good();
        let items = [EvalItem::new(vec![question, answer])];
        evaluate(&runs.evals().build().unwrap(), &items).unwrap();
        let expected = json!([{"role": "user", "content": [
            {"type": "text", "text": "Describe this image"},
            {"type": "input_image", "image_url": url, "detail": "auto"},
        ]}]);
        assert_eq!(runs.rows()[0]["query_messages"], expected);
    }

    #[test]
    fn test_evaluate_with_project_client() {
        let runs = Runs::good();
        let results = evaluate(&runs.evals().build().unwrap(), &[item()]).unwrap();
        assert_eq!(results.status, RunStatus::COMPLETED);
    }
}

mod test_resolve_open_ai_client {
    use super::*;

    #[test]
    fn test_explicit_client() {
        let runs = Runs::good();
        let evals = FoundryEvals::builder().client(&chat(&runs, "gpt-4o"));
        evaluate(&evals.build().unwrap(), &[item()]).unwrap();
        assert_eq!(runs.requests().len(), 4);
    }

    #[test]
    fn test_project_client() {
        let runs = Runs::good();
        evaluate(&runs.evals().build().unwrap(), &[item()]).unwrap();
        assert_eq!(runs.requests().len(), 4);
    }

    /// In Rust the last call of the builder counts, as in each builder.
    #[test]
    fn test_explicit_takes_precedence() {
        let (used, other) = (Runs::good(), Runs::good());
        let evals = other.evals().client(&chat(&used, "gpt-4o"));
        evaluate(&evals.build().unwrap(), &[item()]).unwrap();
        assert_eq!(used.requests().len(), 4);
        assert_eq!(other.requests().len(), 0);
    }

    #[test]
    fn test_neither_raises() {
        let builder = FoundryEvals::builder().environment(Environment::empty());
        let error = builder.build().unwrap_err();
        assert!(
            error.message().contains("FOUNDRY_PROJECT_ENDPOINT"),
            "{error}"
        );
    }
}
