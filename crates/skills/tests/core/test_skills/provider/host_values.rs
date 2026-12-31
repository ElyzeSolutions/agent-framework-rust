//! Values of the program against arguments of the model.
//!
//! Python runs these tests through a whole agent. The rule is at the border of the tool: the check of the schema and the context of the
//! call. So they call the tool as the loop does.

mod test_skills_runtime_kwargs_provenance {
    use std::sync::{Arc, Mutex};

    use agent_framework_core::types::JsonMap;
    use agent_framework_core::{Session, ToolContext, ToolError};
    use agent_framework_skills::{InlineSkillResource, InlineSkillScript, SkillsProvider};
    use serde_json::{Value, json};

    use super::super::super::support::{Ready, host, ready, said, skill};

    /// What one call of a resource or a script saw.
    #[derive(Clone)]
    struct Seen {
        /// All arguments of the model. A resource has none.
        model: Value,
        values: Value,
        session: Option<String>,
    }

    type Calls = Arc<Mutex<Vec<Seen>>>;

    /// Writes the call down and names the tenant of the program.
    fn record(calls: &Calls, model: Value, context: &ToolContext) -> String {
        let session = context.session.as_ref();
        let values = context.values.all_json().clone();
        let tenant = context.values.json("tenant_id").and_then(Value::as_str);
        let text = format!("record for {}", tenant.unwrap_or("MISSING"));
        calls.lock().unwrap().push(Seen {
            model,
            values: Value::Object(values),
            session: session.map(|session| session.id().to_owned()),
        });
        text
    }

    /// A skill whose resource and script write down what they see.
    async fn tenant_skill() -> (Ready, Calls) {
        let calls = Calls::default();
        let read = {
            let calls = Arc::clone(&calls);
            move |context| std::future::ready(record(&calls, Value::Null, &context))
        };
        let export = {
            let calls = Arc::clone(&calls);
            move |report: JsonMap, context| {
                std::future::ready(record(&calls, Value::Object(report), &context))
            }
        };
        // A report, and other arguments that the script takes as they are.
        let open = json!({
            "type": "object",
            "properties": {"report": {"type": "string"}},
            "required": ["report"],
            "additionalProperties": true,
        });
        let skill = skill("tenant-data", "Tenant-scoped data.", "Body")
            .with_resource(InlineSkillResource::new("account-record", read).unwrap())
            .unwrap()
            .with_script(InlineSkillScript::with_schema("export-report", open, export).unwrap());
        let provider = SkillsProvider::new([skill.unwrap()]);
        (ready(&provider).await, calls)
    }

    fn read_arguments() -> Value {
        json!({"skill_name": "tenant-data", "resource_name": "account-record"})
    }

    fn run_arguments(args: &Value) -> Value {
        json!({"skill_name": "tenant-data", "script_name": "export-report", "args": args})
    }

    /// The context of a run with a session and these values.
    fn with_session(values: Value) -> (ToolContext, Option<String>) {
        let session = Session::new();
        let id = session.id().to_owned();
        let mut context = host(values);
        context.session = Some(session);
        (context, Some(id))
    }

    fn only(calls: &Calls) -> Seen {
        let calls = calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        calls[0].clone()
    }

    #[tokio::test]
    async fn test_resource_receives_host_runtime_kwargs() {
        let (ready, calls) = tenant_skill().await;
        let (context, session) = with_session(json!({"tenant_id": "host-tenant"}));
        let output = ready.call("read_skill_resource", read_arguments(), context);
        assert_eq!(said(output.await), "record for host-tenant");
        assert_eq!(only(&calls).values, json!({"tenant_id": "host-tenant"}));
        assert_eq!(only(&calls).session, session);
    }

    #[tokio::test]
    async fn test_resource_runtime_kwargs_do_not_collide_with_dispatcher_names() {
        let values = json!({
            "skills": "runtime-skills",
            "skill_name": "runtime-skill-name",
            "resource_name": "runtime-resource-name",
            "runtime_kwargs": "runtime-runtime-kwargs",
        });
        let (ready, calls) = tenant_skill().await;
        let (context, session) = with_session(values.clone());
        let output = ready.call("read_skill_resource", read_arguments(), context);
        output.await.unwrap();
        assert_eq!(only(&calls).values, values);
        assert_eq!(only(&calls).session, session);
    }

    #[tokio::test]
    async fn test_script_receives_host_runtime_kwargs() {
        let (ready, calls) = tenant_skill().await;
        let (context, session) = with_session(json!({"tenant_id": "host-tenant"}));
        let arguments = run_arguments(&json!({"report": "summary"}));
        let output = ready.call("run_skill_script", arguments, context);
        assert_eq!(said(output.await), "record for host-tenant");
        assert_eq!(only(&calls).model, json!({"report": "summary"}));
        assert_eq!(only(&calls).values, json!({"tenant_id": "host-tenant"}));
        assert_eq!(only(&calls).session, session);
    }

    #[tokio::test]
    async fn test_script_runtime_kwargs_do_not_collide_with_dispatcher_names() {
        let values = json!({
            "skills": "runtime-skills",
            "skill_name": "runtime-skill-name",
            "script_name": "runtime-script-name",
            "runtime_kwargs": "runtime-runtime-kwargs",
            // These two are not free in Python. Here they are.
            "skill": "runtime-skill",
            "args": "runtime-args",
        });
        let (ready, calls) = tenant_skill().await;
        let arguments = run_arguments(&json!({"report": "summary"}));
        let output = ready.call("run_skill_script", arguments, host(values.clone()));
        output.await.unwrap();
        assert_eq!(only(&calls).values, values);
        assert_eq!(only(&calls).model, json!({"report": "summary"}));
    }

    /// The call with one name more, which the schema does not have.
    async fn refused(tool: &str, mut arguments: Value) {
        let (ready, calls) = tenant_skill().await;
        arguments["tenant_id"] = json!("model-tenant");
        let context = host(json!({"tenant_id": "host-tenant"}));
        let error = ready.call(tool, arguments, context).await.unwrap_err();
        assert!(matches!(error, ToolError::InvalidArguments(_)), "{error:?}");
        assert!(calls.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn test_resource_rejects_undeclared_model_argument() {
        refused("read_skill_resource", read_arguments()).await;
    }

    #[tokio::test]
    async fn test_script_rejects_undeclared_model_argument() {
        let arguments = run_arguments(&json!({"report": "summary"}));
        refused("run_skill_script", arguments).await;
    }

    /// A script that takes a free map gets the names that it does not know. They stay in the arguments of the model.
    #[tokio::test]
    async fn test_script_kwargs_also_receive_undeclared_nested_args() {
        let (ready, calls) = tenant_skill().await;
        let args = json!({"report": "summary", "region": "model-region"});
        let context = host(json!({"tenant_id": "host-tenant"}));
        let output = ready.call("run_skill_script", run_arguments(&args), context);
        output.await.unwrap();
        assert_eq!(only(&calls).model, args);
        assert_eq!(only(&calls).values, json!({"tenant_id": "host-tenant"}));
    }

    /// Python puts both values into the same parameters, so it must stop the call. Here the script runs, because the two values are in
    /// two places: the tenant that the program set stays the tenant.
    #[tokio::test]
    async fn test_model_cannot_override_host_value_through_nested_args() {
        let (ready, calls) = tenant_skill().await;
        let args = json!({"report": "summary", "tenant_id": "model-tenant"});
        let context = host(json!({"tenant_id": "host-tenant"}));
        let output = ready.call("run_skill_script", run_arguments(&args), context);
        assert_eq!(said(output.await), "record for host-tenant");
        assert_eq!(only(&calls).values, json!({"tenant_id": "host-tenant"}));
    }

    #[tokio::test]
    async fn test_host_runtime_kwargs_win_over_model_argument() {
        refused("read_skill_resource", read_arguments()).await;
    }

    #[tokio::test]
    async fn test_resource_without_host_kwargs_receives_session() {
        let (ready, calls) = tenant_skill().await;
        let (context, session) = with_session(json!({}));
        let output = ready.call("read_skill_resource", read_arguments(), context);
        output.await.unwrap();
        assert_eq!(only(&calls).values, json!({}));
        assert_eq!(only(&calls).session, session);
    }

    #[tokio::test]
    async fn test_outer_schema_forbids_additional_properties() {
        let (ready, _) = tenant_skill().await;
        for tool in ["load_skill", "read_skill_resource", "run_skill_script"] {
            let schema = &ready.tool(tool).spec().parameters;
            assert_eq!(schema["additionalProperties"], false, "{tool}");
        }
    }

    #[tokio::test]
    async fn test_script_args_property_still_allows_free_form_values() {
        let (ready, _) = tenant_skill().await;
        let schema = &ready.tool("run_skill_script").spec().parameters;
        let shapes = schema["properties"]["args"]["oneOf"].as_array().unwrap();
        let object = shapes.iter().find(|shape| shape["type"] == "object");
        assert_eq!(object.unwrap()["additionalProperties"], true);
    }
}
