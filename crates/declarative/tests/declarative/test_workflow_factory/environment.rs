//! Which values of the environment a definition names.

mod test_workflow_environment_discovery {
    use agent_framework_core::Environment;
    use agent_framework_declarative::{AllowedValues, Value, WorkflowFactory, from_yaml};
    use serde_json::json;

    use crate::support::flow::{Flow, refused_yaml};

    #[test]
    fn test_only_expression_values_contribute_names() {
        let definition: Value = json!({
            "=Env.KEY": "Env.PLAIN",
            "nested": [{"value": "=Env.FIRST & Env.SECOND"}, {"value": "=Env.FIRST"}],
            "ignored": [null, 7, false, " =Env.LEADING", "Env.TEXT"],
        })
        .into();
        let names = AllowedValues::names_in(&definition);
        assert!(names.iter().eq(["FIRST", "SECOND"]), "{names:?}");
    }

    #[test]
    fn test_cycles_raise_definition_error() {
        for metadata in [
            "&all {value: not-for-error-output, child: {parent: *all}}",
            "&all [not-for-error-output, *all]",
        ] {
            let actions = "actions:\n  - kind: SendActivity\n    activity: done\n";
            let error = refused_yaml(&format!("name: cycle\n{actions}metadata: {metadata}\n"));
            let error = format!("{error:?}");
            assert!(error.contains("alias"), "{error}");
            assert!(!error.contains("not-for-error-output"), "{error}");
        }
    }

    #[tokio::test]
    async fn test_shared_aliases_preserve_env_configuration() {
        let yaml = "
name: shared-references
trigger:
  actions:
    - kind: SendActivity
      activity: &shared
        text: =Env.DISCOVERY_CONFIG & Env.DISCOVERY_FALLBACK
    - kind: SendActivity
      activity: *shared
";
        let names = AllowedValues::names_in(&from_yaml(yaml).unwrap());
        let expected = ["DISCOVERY_CONFIG", "DISCOVERY_FALLBACK"];
        assert!(names.iter().eq(expected), "{names:?}");

        let environment = Environment::empty()
            .with("DISCOVERY_CONFIG", "environment")
            .with("DISCOVERY_FALLBACK", "fallback")
            .with("DISCOVERY_UNREFERENCED", "not-exposed");
        let own = AllowedValues::none().allow(&environment, &names);
        let own = own.with("DISCOVERY_CONFIG", "configured");
        assert!(own.names().eq(expected));
        let factory = WorkflowFactory::new().allowed_values(own);
        let workflow = factory.workflow_from_yaml(yaml).unwrap();
        let ran = Flow::from(workflow).run(json!({})).await;
        assert_eq!(ran.outputs(), ["configuredfallback", "configuredfallback"]);
    }
}
