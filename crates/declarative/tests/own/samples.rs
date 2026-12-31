//! Runs the workflows that Microsoft gives as examples, with agents that say what a test wants.

use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{Content, Message, Result};
use agent_framework_declarative::{
    AllowedValues, McpToolHandler, McpToolInvocation, McpToolResult, WorkflowFactory,
};
use serde_json::{Value, json};

use crate::support::agents::Scripted;
use crate::support::flow::{Flow, Ran, say};
use crate::support::tools::gives_value;

/// Agents by their name.
fn with<const N: usize>(agents: [(&str, &Arc<Scripted>); N]) -> WorkflowFactory {
    let add = |factory: WorkflowFactory, (name, agent): (&str, &Arc<Scripted>)| {
        factory.shared_agent(name, agent.shared())
    };
    agents.into_iter().fold(WorkflowFactory::new(), add)
}

#[track_caller]
fn flow(factory: &WorkflowFactory, yaml: &str) -> Flow {
    Flow::from(factory.workflow_from_yaml(yaml).unwrap())
}

fn object(value: &Value) -> Arc<Scripted> {
    Scripted::saying(&value.to_string())
}

/// Answers each question with the next text until none is open.
async fn talk(flow: &Flow, first: &str, answers: &[&str]) -> Vec<Ran> {
    let mut runs = vec![flow.run(Message::user(first)).await];
    for answer in answers {
        let last = runs.last().unwrap().result.requests();
        let id = last.first().unwrap().request_id.clone();
        runs.push(flow.answer(&id, say(answer)).await);
    }
    runs
}

#[tokio::test]
async fn marketing_gives_each_text_to_the_next_agent() {
    let (analyst, writer, editor) = (
        Scripted::saying("facts"),
        Scripted::saying("draft"),
        Scripted::saying("final"),
    );
    let factory = with([
        ("AnalystAgent", &analyst),
        ("WriterAgent", &writer),
        ("EditorAgent", &editor),
    ]);
    let flow = flow(
        &factory,
        include_str!("../samples/workflows/Marketing.yaml"),
    );
    let ran = flow.run(Message::user("a bottle")).await;
    assert_eq!(ran.outputs(), ["facts", "draft", "final"]);
    // The last answer is the question to the next agent, so it is there two times. It is so in Python, too.
    let expected = ["a bottle", "facts", "facts", "draft", "draft"];
    assert_eq!(editor.input(0), expected);
}

#[tokio::test]
async fn math_chat_stops_at_success_or_after_four_turns() {
    let student = Scripted::saying("I guess 3");
    let teacher = Scripted::texts(&["No", "Congratulations!"]);
    let factory = with([("StudentAgent", &student), ("TeacherAgent", &teacher)]);
    let yaml = include_str!("../samples/workflows/MathChat.yaml");
    let ran = flow(&factory, yaml).run(Message::user("PI?")).await;
    let expected = [
        "I guess 3",
        "No",
        "I guess 3",
        "Congratulations!",
        "GOLD STAR!",
    ];
    assert_eq!(ran.outputs(), expected);

    let teacher = Scripted::saying("No");
    let factory = with([("StudentAgent", &student), ("TeacherAgent", &teacher)]);
    let ran = flow(&factory, yaml).run(Message::user("PI?")).await;
    assert_eq!(teacher.requests().len(), 4);
    assert_eq!(ran.outputs().last().unwrap(), "Let's try again later...");
}

#[tokio::test]
async fn student_and_teacher_write_the_result_of_the_workflow() {
    let student = Scripted::saying("I guess 3");
    let yaml = include_str!("../samples/workflows/python/student_teacher.yaml");
    for (says, result) in [("Congratulations!", "success"), ("No", "timeout")] {
        let teacher = Scripted::saying(says);
        let factory = with([("StudentAgent", &student), ("TeacherAgent", &teacher)]);
        let ran = flow(&factory, yaml).run("PI?".to_owned()).await;
        assert_eq!(
            ran.outputs()[0],
            "Starting math coaching session for: PI?",
            "{says}"
        );
        assert_eq!(ran.get("Custom.workflow.outputs.result"), result);
    }
}

#[tokio::test]
async fn docs_research_gives_each_text_as_a_new_message() {
    let (planner, search, reviewer) = (
        Scripted::saying("query"),
        Scripted::saying("draft"),
        Scripted::saying("final"),
    );
    let factory = with([
        ("QueryPlannerAgent", &planner),
        ("MicrosoftLearnAgent", &search),
        ("CitationReviewerAgent", &reviewer),
    ]);
    let yaml = include_str!("../samples/workflows/McpDocsResearch.yaml");
    let ran = flow(&factory, yaml).run(Message::user("How?")).await;
    assert_eq!(ran.outputs().last().unwrap(), "final");
    assert_eq!(planner.input(0).last().unwrap(), "How?");
    assert_eq!(search.input(0).last().unwrap(), "query");
    assert_eq!(reviewer.input(0).last().unwrap(), "draft");
}

/// The agents of the support workflow. The first two give their answers one after the other.
fn support(service: &[&str], team: &str, support: &[&str]) -> WorkflowFactory {
    with([
        ("SelfServiceAgent", &Scripted::texts(service)),
        ("TicketingAgent", &object(&json!({"TicketId": "T-1"}))),
        ("TicketRoutingAgent", &object(&json!({"TeamName": team}))),
        ("WindowsSupportAgent", &Scripted::texts(support)),
        ("TicketResolutionAgent", &Scripted::saying("closed")),
        (
            "TicketEscalationAgent",
            &object(&json!({"IsComplete": true})),
        ),
    ])
}

#[tokio::test]
async fn customer_support_asks_until_the_agent_knows_enough() {
    let yaml = include_str!("../samples/workflows/CustomerSupport.yaml");
    let open = r#"{"IsResolved": false, "NeedsTicket": false}"#;
    let solved = r#"{"IsResolved": true, "NeedsTicket": false}"#;
    let flow = flow(&support(&[open, solved], "none", &[]), yaml);
    let runs = talk(&flow, "It reboots", &["Now it works"]).await;
    assert_eq!(runs[0].result.requests().len(), 1);
    assert_eq!(runs[1].result.requests().len(), 0);
    assert!(
        !runs[1]
            .outputs()
            .iter()
            .any(|text| text.contains("Created ticket"))
    );
}

#[tokio::test]
async fn customer_support_makes_a_ticket_and_closes_or_escalates_it() {
    let yaml = include_str!("../samples/workflows/CustomerSupport.yaml");
    let ticket = r#"{"IsResolved": false, "NeedsTicket": true, "IssueDescription": "reboots", "AttemptedResolutionSteps": "none"}"#;
    let solved = r#"{"IsResolved": true, "NeedsEscalation": false, "ResolutionSummary": "driver"}"#;
    let flow_solved = flow(&support(&[ticket], "Windows Support", &[solved]), yaml);
    let ran = flow_solved.run(Message::user("It reboots")).await;
    let outputs = ran.outputs();
    assert!(outputs.contains(&"Created ticket #T-1".to_owned()));
    assert!(outputs.contains(&"Routing to Windows Support".to_owned()));
    assert_eq!(outputs.last().unwrap(), "closed");
    assert_eq!(ran.get("Local.ResolutionSteps"), "driver");

    let flow_other = flow(&support(&[ticket], "Printers", &[]), yaml);
    let ran = flow_other.run(Message::user("It reboots")).await;
    assert_eq!(
        ran.get("Local.EscalationParameters"),
        &json!({"IsComplete": true})
    );
    assert!(!ran.outputs().contains(&"closed".to_owned()));
}

#[tokio::test]
async fn deep_research_asks_the_chosen_agent_until_the_task_is_done() {
    let ledger = |done: bool, speaker: &str| {
        json!({
            "is_request_satisfied": {"answer": done, "reason": "because"},
            "is_in_loop": {"answer": false, "reason": "no"},
            "is_progress_being_made": {"answer": true, "reason": "yes"},
            "next_speaker": {"answer": speaker, "reason": "it knows"},
            "instruction_or_question": {"answer": "Look at the sky"},
        })
        .to_string()
    };
    let manager = Scripted::texts(&[
        &ledger(false, "WeatherAgent"),
        &ledger(false, "Nobody"),
        &ledger(true, ""),
    ]);
    let (weather, planner) = (Scripted::saying("It is warm"), Scripted::saying("the plan"));
    let factory = with([
        ("ResearchAgent", &Scripted::saying("the facts")),
        ("PlannerAgent", &planner),
        ("ManagerAgent", &manager),
        ("WeatherAgent", &weather),
        ("SummaryAgent", &Scripted::saying("Pack a hat")),
    ]);
    let yaml = include_str!("../samples/workflows/DeepResearch.yaml");
    let ran = flow(&factory, yaml)
        .run(Message::user("What to pack?"))
        .await;
    let outputs = ran.outputs();
    assert_eq!(outputs[0], "Analyzing facts...");
    assert_eq!(weather.input(0), ["Look at the sky"]);
    let next = "(it knows)\n\nWeatherAgent - Look at the sky".to_owned();
    assert!(outputs.contains(&next), "{outputs:?}");
    assert!(outputs.contains(&"Unable to choose next agent...".to_owned()));
    assert!(outputs.contains(&"Completed! because".to_owned()));
    assert_eq!(outputs.last().unwrap(), "Pack a hat");
    let instructions = ran.get("Local.TaskInstructions").as_str().unwrap();
    for part in [
        "What to pack?",
        "- WeatherAgent: Able to retrieve weather information\n- CoderAgent",
        "the facts",
        "the plan",
    ] {
        assert!(instructions.contains(part), "{part}: {instructions}");
    }
    assert!(outputs.iter().any(|text| text == instructions));
}

#[tokio::test]
async fn an_agent_gives_its_object_to_functions() {
    let agent = object(&json!({"items": 2}));
    let total = gives_value(
        "calculate_order_total",
        |arguments| json!({"total": arguments["order_data"]["items"].as_i64().unwrap() * 5}),
    );
    let format = gives_value("format_order_confirmation", |arguments| {
        format!("Total {}", arguments["order_calculation"]["total"]).into()
    });
    let factory = with([("OrderAnalysisAgent", &agent)])
        .tool("calculate_order_total", total)
        .tool("format_order_confirmation", format);
    let yaml = include_str!("../samples/workflows/python/agent_to_function_tool.yaml");
    let ran = flow(&factory, yaml).run("two pizzas".to_owned()).await;
    assert_eq!(ran.outputs(), ["Total 10"]);
}

#[tokio::test]
async fn a_talk_ends_with_the_word_of_the_condition() {
    let agent = Scripted::texts(&["Soup", "Two francs"]);
    let factory = with([("MenuAgent", &agent)]);
    let yaml = include_str!("../samples/workflows/python/function_tools.yaml");
    let flow = flow(&factory, yaml);
    let runs = talk(&flow, "Menu?", &["Price?", "exit"]).await;
    assert_eq!(runs[1].result.requests().len(), 1);
    assert_eq!(runs[2].result.requests().len(), 0);
    assert_eq!(agent.input(1).last().unwrap(), "Price?");
}

#[tokio::test]
async fn a_survey_stores_its_answers() {
    let yaml = include_str!("../samples/workflows/python/human_in_loop.yaml");
    let flow = flow(&WorkflowFactory::new(), yaml);
    let runs = talk(&flow, "", &["Ada", "good", "more colors"]).await;
    let last = runs.last().unwrap();
    assert_eq!(
        last.outputs(),
        ["Thank you, Ada! Your feedback: more colors"]
    );
    let survey = json!({"name": "Ada", "feeling": "good", "feedback": "more colors"});
    assert_eq!(last.get("Outputs.survey"), &survey);
    let happy = "That's wonderful to hear! Let's continue.";
    assert!(runs[2].outputs().contains(&happy.to_owned()));
}

#[tokio::test]
async fn functions_get_the_input_or_its_default() {
    let weather = gives_value(
        "get_weather",
        |arguments| json!({"location": arguments["location"], "temp": 20, "unit": arguments["unit"]}),
    );
    let format = gives_value("format_message", |arguments| {
        let data = &arguments["data"];
        format!("{} {}{}", data["location"], data["temp"], data["unit"]).into()
    });
    let factory = WorkflowFactory::new()
        .tool("get_weather", weather)
        .tool("format_message", format);
    let yaml = include_str!("../samples/workflows/python/invoke_function_tool.yaml");
    let flow = flow(&factory, yaml);
    for (input, place) in [
        (json!({}), "Seattle"),
        (json!({"location": "Bern"}), "Bern"),
    ] {
        let ran = flow.run(input).await;
        let expected = format!("\"{place}\" 20\"F\"");
        assert_eq!(ran.outputs().last().unwrap(), &expected);
        assert_eq!(ran.get("Outputs.weather")["location"], place);
    }
}

/// A handler that shows what it was asked for.
struct Shown;

impl McpToolHandler for Shown {
    fn invoke_tool(&self, call: McpToolInvocation) -> BoxFuture<'_, Result<McpToolResult>> {
        let text = format!(
            "{} {} {}",
            call.server_url, call.tool_name, call.arguments["query"]
        );
        Box::pin(async move { Ok(McpToolResult::new(vec![Content::text(text)])) })
    }
}

#[tokio::test]
async fn an_agent_gets_the_result_of_an_mcp_tool() {
    let cases = [
        (
            include_str!("../samples/workflows/python/invoke_mcp_tool.yaml"),
            "DocsAgent",
            "https://learn.microsoft.com/api/mcp microsoft_docs_search \"What?\"",
        ),
        (
            include_str!("../samples/workflows/python/invoke_foundry_toolbox_mcp.yaml"),
            "FoundryToolboxMcpAgent",
            "https://box.test/mcp docs___microsoft_docs_search \"What?\"",
        ),
    ];
    for (yaml, name, expected) in cases {
        let agent = Scripted::saying("Answer");
        let allowed = AllowedValues::none()
            .with("FOUNDRY_TOOLBOX_MCP_SERVER_URL", "https://box.test/mcp")
            .with("FOUNDRY_TOOLBOX_DOCS_SERVER_LABEL", "docs");
        let factory = with([(name, &agent)])
            .mcp_tool_handler(Shown)
            .allowed_values(allowed);
        let input = json!({"text": "What?", "requireApproval": false});
        let ran = flow(&factory, yaml).run(input).await;
        assert_eq!(ran.outputs(), ["Answer"], "{name}");
        assert!(
            agent.input(0).iter().any(|text| text.contains(expected)),
            "{:?}",
            agent.input(0)
        );
    }
}

#[tokio::test]
async fn a_greeting_uses_the_name_or_the_world() {
    let yaml = include_str!("../samples/workflows/python/simple_workflow.yaml");
    let flow = flow(&WorkflowFactory::new(), yaml);
    for (input, expected) in [
        (json!({}), "Hello, World!"),
        (json!({"name": "Ada"}), "Hello, Ada!"),
    ] {
        let ran = flow.run(input).await;
        assert_eq!(ran.outputs(), [expected]);
        assert_eq!(ran.get("Outputs.greeting"), expected);
    }
}
