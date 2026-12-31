//! Workflows and agents in files.

mod test_workflow_factory_from_path {
    use agent_framework_declarative::WorkflowFactory;
    use agent_framework_testkit::in_time;
    use serde_json::json;
    use tempfile::tempdir;

    use crate::support::flow::Flow;

    #[tokio::test]
    async fn test_nonexistent_file_raises() {
        let path = tempdir().unwrap().path().join("nonexistent.yaml");
        let error = in_time(WorkflowFactory::new().workflow_from_file(&path)).await;
        let error = error.unwrap_err().to_string();
        assert!(error.contains("Workflow YAML file not found"), "{error}");
    }

    #[tokio::test]
    async fn test_load_from_file() {
        let folder = tempdir().unwrap();
        let path = folder.path().join("Workflow.yaml");
        std::fs::write(&path, "name: file-workflow\nactions:\n  - kind: SetValue\n    path: Local.loaded\n    value: true\n").unwrap();
        let workflow = in_time(WorkflowFactory::new().workflow_from_file(&path)).await;
        assert_eq!(workflow.unwrap().name(), "file-workflow");
    }

    #[tokio::test]
    async fn test_load_from_file_reads_utf8() {
        let folder = tempdir().unwrap();
        let path = folder.path().join("UnicodeWorkflow.yaml");
        std::fs::write(&path, "name: unicode-workflow\nactions:\n  - kind: SetValue\n    path: Local.message\n    value: 政务助手 🏛️\n").unwrap();
        let workflow = in_time(WorkflowFactory::new().workflow_from_file(&path)).await;
        let ran = Flow::from(workflow.unwrap()).run(json!({})).await;
        assert_eq!(ran.get("Local.message"), "政务助手 🏛️");
    }
}

mod test_workflow_factory_yaml_errors {
    use agent_framework_declarative::WorkflowFactory;
    use agent_framework_testkit::{Logs, in_time};
    use tempfile::tempdir;

    use crate::support::flow::refused_yaml;

    #[tokio::test]
    async fn test_agent_file_parse_error_does_not_log_file_content() {
        let folder = tempdir().unwrap();
        let private = "private-instructions-value";
        std::fs::write(
            folder.path().join("agent.yaml"),
            format!("instructions: [{private}\n"),
        )
        .unwrap();
        let path = folder.path().join("workflow.yaml");
        std::fs::write(&path, "agents:\n  Writer:\n    file: agent.yaml\nactions:\n  - kind: SendActivity\n    activity: Hello\n").unwrap();
        let logs = Logs::start();
        let factory = WorkflowFactory::new().agent_folder(folder.path());
        let error = in_time(factory.workflow_from_file(&path))
            .await
            .unwrap_err();
        assert!(
            error
                .to_string()
                .contains("Failed to create agent 'Writer'"),
            "{error}"
        );
        assert!(!error.to_string().contains(private), "{error}");
        assert!(!format!("{:?}", logs.lines()).contains(private));
        assert!(std::error::Error::source(&error).is_some());
    }

    #[test]
    fn test_invalid_yaml_raises() {
        let error = refused_yaml(
            "name: broken-yaml\nactions:\n  - kind: SetValue\n    path: Local.x\n    value: [unclosed bracket\n",
        );
        assert!(error.to_string().contains("Invalid YAML"), "{error}");
    }

    #[test]
    fn test_non_dict_workflow_raises() {
        let error = refused_yaml("- just a list item");
        assert!(
            error.to_string().contains("must be a dictionary"),
            "{error}"
        );
    }
}
