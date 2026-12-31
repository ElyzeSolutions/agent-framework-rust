use agent_framework_agent::ChatAgent;
use agent_framework_core::ClientInfo;
use agent_framework_devui::{DevUi, Entity};
use agent_framework_testkit::{ActingAgent, FakeClient, tool};
use agent_framework_workflows::{
    Condition, Context, Executor, Selection, Workflow, WorkflowBuilder,
};
use serde_json::{Value, json};

use crate::site::{Site, of_type};

/// An executor that passes each text on.
fn step(id: &str) -> Executor {
    let step = Executor::function(id, |text: String, ctx: Context<String>| {
        ctx.send(text);
        async { Ok(()) }
    });
    step.unwrap()
}

/// The end of two branches.
fn join(id: &str) -> Executor {
    let join = Executor::function(id, |texts: Vec<String>, ctx: Context<(), String>| {
        ctx.output(texts.concat());
        async { Ok(()) }
    });
    join.unwrap()
}

fn agent(name: &str) -> Entity {
    let agent = ChatAgent::builder(FakeClient::default()).name(name);
    Entity::agent(agent.instructions("Test").build().unwrap())
}

fn workflow(name: &str, executor: &str) -> Entity {
    let workflow = WorkflowBuilder::new(step(executor)).name(name);
    Entity::workflow(workflow.build().unwrap())
}

fn review(is_custom: bool) -> Workflow {
    let [start, split, left, right] = ["start", "split", "left", "right"].map(step);
    let join = join("join");
    let builder = WorkflowBuilder::new(&start)
        .name("review")
        .description("Parallel review");
    let builder = if is_custom {
        let has_text = Condition::new("predicate", |text: &String| !text.is_empty());
        let all = Selection::new("selector", |_: &String, all: &[String]| all.to_vec());
        builder
            .edge_when(&start, &split, has_text)
            .fan_out_select(&split, [&left, &right], all)
    } else {
        builder
            .edge(&start, &split)
            .fan_out(&split, [&left, &right])
    };
    builder.fan_in([&left, &right], &join).build().unwrap()
}

/// The edges of the only group of this type.
fn edges(dump: &Value, kind: &str) -> (Value, Vec<(String, String)>) {
    let groups = of_type(dump["edge_groups"].as_array().unwrap(), kind);
    let [group] = groups[..] else {
        panic!("{groups:?}");
    };
    let text = |edge: &Value, name: &str| edge[name].as_str().unwrap().to_owned();
    let edges = group["edges"].as_array().unwrap().iter();
    let mut edges: Vec<_> = edges
        .map(|edge| (text(edge, "source_id"), text(edge, "target_id")))
        .collect();
    edges.sort();
    (group.clone(), edges)
}

fn pairs(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    let pairs = pairs.iter();
    pairs
        .map(|(from, to)| ((*from).to_owned(), (*to).to_owned()))
        .collect()
}

#[tokio::test]
async fn workflow_dump_preserves_connections_and_optional_routing_metadata() {
    for is_custom in [false, true] {
        let entity = Entity::workflow(review(is_custom)).id("review");
        let site = Site::new(DevUi::new().entity(entity));
        let info = site.get("/v1/entities/review/info").await.json();
        let dump = &info["workflow_dump"];
        assert_eq!(dump["name"], "review");
        assert_eq!(dump["description"], "Parallel review");
        assert_eq!(dump["start_executor_id"], "start");
        let executors = dump["executors"].as_object().unwrap();
        assert_eq!(executors.len(), 5);
        assert!(executors.iter().all(|(id, one)| one["id"] == json!(id)));

        let (single, direct) = edges(dump, "SingleEdgeGroup");
        assert_eq!(direct, pairs(&[("start", "split")]));
        let (fan_out, branches) = edges(dump, "FanOutEdgeGroup");
        assert_eq!(branches, pairs(&[("split", "left"), ("split", "right")]));
        let (_, joined) = edges(dump, "FanInEdgeGroup");
        assert_eq!(joined, pairs(&[("left", "join"), ("right", "join")]));

        let condition = &single["edges"][0]["condition_name"];
        let selection = &fan_out["selection_func_name"];
        let (wanted_condition, wanted_selection) = if is_custom {
            (json!("predicate"), json!("selector"))
        } else {
            (Value::Null, Value::Null)
        };
        assert_eq!(*condition, wanted_condition);
        assert_eq!(*selection, wanted_selection);
    }
}

#[tokio::test]
async fn entity_info_finds_keyed_agent_by_name_and_default_agent_by_id_async() {
    let client = FakeClient::default().with_info(ClientInfo {
        provider: "test-provider".into(),
        model: Some("test-model".to_owned()),
        server_address: Some("https://chat.example.com/".to_owned()),
        ..ClientInfo::default()
    });
    let named = ChatAgent::builder(client)
        .name("reviewer")
        .instructions("Summarize the result.")
        .tools([tool("status", &[], |_| "ready".to_owned())])
        .build()
        .unwrap();
    let unnamed = ActingAgent::saying("yes").with_info(|info| {
        info.id = "fallback-agent".into();
        info.name = None;
    });
    let devui = DevUi::new()
        .entity(Entity::agent(named).id("review-registration"))
        .agent(unnamed);
    let site = Site::new(devui);

    let named = site.get("/v1/entities/REVIEWER/info?type=Agent").await;
    let named = named.json();
    assert_eq!(named["id"], "review-registration");
    assert_eq!(named["name"], "reviewer");
    assert_eq!(named["type"], "agent");
    assert_eq!(named["instructions"], "Summarize the result.");
    assert_eq!(named["model_id"], "test-model");
    assert_eq!(named["tools"], json!(["status"]));
    let metadata = &named["metadata"];
    assert_eq!(metadata["chat_client_provider"], "test-provider");
    assert_eq!(metadata["provider_name"], "test-provider");
    assert_eq!(metadata["provider_uri"], "https://chat.example.com/");

    let unnamed = site.get("/v1/entities/FALLBACK-AGENT/info").await.json();
    assert_eq!(unnamed["name"], "fallback-agent");
    assert_eq!(unnamed["chat_client_type"], Value::Null);
    assert_eq!(unnamed["tools"], json!([]));
}

#[tokio::test]
async fn entity_info_uses_start_executor_for_unnamed_workflow_and_honors_type_filter_async() {
    let (draft, edit) = (step("draft"), step("edit"));
    let keyed = WorkflowBuilder::new(&draft).name("draft-workflow");
    let keyed = keyed.edge(&draft, &edit).build().unwrap();
    let unnamed = WorkflowBuilder::new(step("publish")).build().unwrap();
    let site = Site::new(DevUi::new().workflow(keyed).workflow(unnamed));

    let keyed = site.get("/v1/entities/draft-workflow/info").await.json();
    assert_eq!(keyed["name"], "draft-workflow");
    assert_eq!(keyed["start_executor_id"], "draft");
    assert_eq!(keyed["executors"], json!(["draft", "edit"]));

    let unnamed = site.get("/v1/entities/PUBLISH/info?type=Workflow").await;
    let unnamed = unnamed.json();
    assert_eq!(unnamed["type"], "workflow");
    assert_eq!(unnamed["name"], "publish");
    assert_eq!(unnamed["start_executor_id"], "publish");
    assert_eq!(unnamed["executors"], json!(["publish"]));
    let dump = &unnamed["workflow_dump"];
    assert!(dump["id"].as_str().is_some_and(|id| !id.is_empty()));
    assert_eq!(dump.get("description"), None);
    // As in Python, the way into the first executor is an own group.
    let groups = dump["edge_groups"].as_array().unwrap();
    assert_eq!(of_type(groups, "InternalEdgeGroup").len(), groups.len());
    let wrong = site.get("/v1/entities/publish/info?type=agent").await;
    assert_eq!(wrong.status, 404);
}

/// The type and the name of each entity of the list.
async fn listed(entities: impl IntoIterator<Item = Entity>) -> Vec<(String, String)> {
    let devui = entities.into_iter().fold(DevUi::new(), DevUi::entity);
    let answer = Site::new(devui).get("/v1/entities").await.json();
    let entities = answer["entities"].as_array().unwrap().iter();
    let text = |one: &Value, name: &str| one[name].as_str().unwrap().to_owned();
    entities
        .map(|one| (text(one, "type"), text(one, "name")))
        .collect()
}

#[tokio::test]
async fn test_server_with_dev_ui_resolves_request_to_workflow_by_key_async() {
    let listed = listed([agent("agent-name").id("registration-key")]).await;
    assert_eq!(listed, pairs(&[("agent", "agent-name")]));
}

#[tokio::test]
async fn test_server_with_dev_ui_resolves_multiple_ai_agents_by_key_async() {
    let [one, two, three] = ["agent-one", "agent-two", "agent-three"].map(agent);
    let listed = listed([one.id("key-1"), two.id("key-2"), three.id("key-3")]).await;
    let expected = [
        ("agent", "agent-one"),
        ("agent", "agent-two"),
        ("agent", "agent-three"),
    ];
    assert_eq!(listed, pairs(&expected));
}

#[tokio::test]
async fn test_server_with_dev_ui_resolves_ai_agents_with_keyed_and_default_registration_async() {
    let [one, two] = ["keyed-agent-one", "keyed-agent-two"].map(agent);
    let listed = listed([one.id("key-1"), two.id("key-2"), agent("default-agent")]).await;
    let expected = [
        ("agent", "keyed-agent-one"),
        ("agent", "keyed-agent-two"),
        ("agent", "default-agent"),
    ];
    assert_eq!(listed, pairs(&expected));
}

#[tokio::test]
async fn test_server_with_dev_ui_resolves_multiple_workflows_by_key_async() {
    let entities = [
        workflow("workflow-one", "executor-1").id("key-1"),
        workflow("workflow-two", "executor-2").id("key-2"),
        workflow("workflow-three", "executor-3").id("key-3"),
    ];
    let expected = [
        ("workflow", "workflow-one"),
        ("workflow", "workflow-two"),
        ("workflow", "workflow-three"),
    ];
    assert_eq!(listed(entities).await, pairs(&expected));
}

#[tokio::test]
async fn test_server_with_dev_ui_resolves_workflows_with_keyed_and_default_registration_async() {
    let entities = [
        workflow("keyed-workflow-one", "executor-1").id("key-1"),
        workflow("keyed-workflow-two", "executor-2").id("key-2"),
        workflow("default-workflow", "executor-default"),
    ];
    let expected = [
        ("workflow", "keyed-workflow-one"),
        ("workflow", "keyed-workflow-two"),
        ("workflow", "default-workflow"),
    ];
    assert_eq!(listed(entities).await, pairs(&expected));
}

#[tokio::test]
async fn test_server_with_dev_ui_resolves_mixed_agents_and_workflows_all_registrations_async() {
    let entities = [
        agent("mixed-agent-one").id("agent-key-1"),
        agent("default-mixed-agent"),
        workflow("mixed-workflow-one", "executor-1").id("workflow-key-1"),
        workflow("default-mixed-workflow", "executor-default"),
    ];
    let expected = [
        ("agent", "mixed-agent-one"),
        ("agent", "default-mixed-agent"),
        ("workflow", "mixed-workflow-one"),
        ("workflow", "default-mixed-workflow"),
    ];
    assert_eq!(listed(entities).await, pairs(&expected));
}
