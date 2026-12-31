use std::sync::Mutex;

use agent_framework_core::{ChatContext, MiddlewareSet, Session, ToolSource, Values, from_fn};
use agent_framework_testkit::{FakeClient, answer, say};

use super::*;

/// A server with one tool.
struct Server(Tool);

impl ToolSource for Server {
    fn tools<'a>(
        &'a self,
        _: &'a Values,
        _: Option<&'a Session>,
    ) -> BoxFuture<'a, Result<Vec<Tool>>> {
        Box::pin(std::future::ready(Ok(self.known_tools())))
    }

    fn known_tools(&self) -> Vec<Tool> {
        vec![self.0.clone()]
    }
}

/// Chat middleware that gives the model other tools.
fn tools_of(change: impl Fn(&mut Vec<Tool>) + Send + Sync + 'static) -> MiddlewareSet {
    let change = from_fn(move |context: &mut ChatContext, next| {
        change(&mut context.request.options.tools);
        Box::pin(async move { next.run(context).await })
    });
    MiddlewareSet::new().with_chat(change)
}

#[tokio::test]
async fn test_with_agent_context_provider_tools() {
    for is_streamed in [false, true] {
        let (skills, runs) = Skills::new();
        let own = says("calculate", "Calculate", no_arguments(), "42");
        let remote = says("search", "Search", no_arguments(), "Found it");
        let load = call("call_1", "load_skill", &json!({"skill_name": "test-skill"}));
        let client = FakeClient::new([answer(vec![load]), say("Done")]);
        let agent = ChatAgent::builder(client).tools(own.clone());
        let agent = agent.tool_source(Server(remote.clone())).provider(skills);
        let answered = run(&agent.build().unwrap(), "Use the skill", is_streamed).await;
        assert_eq!(runs.load(Ordering::Relaxed), 1);

        // The run counts, and not what an agent has now.
        let other = ChatAgent::builder(FakeClient::default()).build().unwrap();
        for answer in &answered.all {
            assert!(has_result(answer, SKILL));
            for now in [None, Some(&other)] {
                let item = EvalItem::from_answer("Use the skill", answer);
                let now = now.map(|agent| agent as &dyn agent_framework_core::Agent);
                let item = item.with_tools_of(answer, now).unwrap();
                let mut expected = vec!["calculate", "search"];
                expected.extend(SKILL_TOOLS);
                expected.sort_unstable();
                assert_eq!(names(&item.tools), expected);
                assert!(item.tools.iter().all(is_declaration));
                for tool in [&own, &remote] {
                    let captured = named(&item, tool.name());
                    assert_eq!(captured.spec().parameters, tool.spec().parameters);
                }
                let load = &named(&item, "load_skill").spec().parameters;
                assert_eq!(load["required"], json!(["skill_name"]));
            }
            let explicit = says("explicit", "", no_arguments(), "");
            let given = item(answer).unwrap().with_tools([explicit.clone()]);
            assert!(given.tools.len() == 1 && given.tools[0].is_same(&explicit));
            assert_eq!(given.with_tools([]).tools.len(), 0);
        }
    }
}

#[tokio::test]
async fn test_chat_middleware_exposure_overrides_prepared_tools() {
    for (is_streamed, is_replaced) in [(false, false), (false, true), (true, false), (true, true)] {
        let open = json!({"type": "object"});
        let original = says("search", "", open, "Seattle");
        let replacement = says("search", "", city(), "Seattle");
        let exposed: Vec<Tool> = is_replaced.then_some(replacement).into_iter().collect();
        let mut contents = vec![Content::text("Done")];
        if is_replaced {
            contents.insert(0, call("call_1", "search", &json!({"city": "Seattle"})));
        }
        let client = FakeClient::new([answer(contents)]);
        let shown = exposed.clone();
        let agent = ChatAgent::builder(client.clone())
            .tools(original)
            .middleware(tools_of(move |tools| tools.clone_from(&shown)));
        let answered = run(&agent.build().unwrap(), "Test", is_streamed).await;
        for request in client.requests() {
            assert_eq!(names(&request.options.tools), names(&exposed));
        }
        for answer in &answered.all {
            let item = item(answer).unwrap();
            assert_eq!(names(&item.tools), names(&exposed));
            if is_replaced {
                assert_eq!(
                    item.tools[0].spec().parameters,
                    exposed[0].spec().parameters
                );
            }
        }
    }
}

#[tokio::test]
async fn test_chat_middleware_removal_retains_previously_exposed_tools() {
    for is_streamed in [false, true] {
        let search = says("search", "", no_arguments(), "Seattle");
        let client = FakeClient::new([
            answer(vec![call("call_1", "search", &json!({}))]),
            say("Done"),
        ]);
        let calls = Mutex::new(0);
        let once = tools_of(move |tools| {
            let mut calls = calls.lock().unwrap();
            if *calls > 0 {
                tools.clear();
            }
            *calls += 1;
        });
        let agent = ChatAgent::builder(client.clone()).tools(search);
        let agent = agent.middleware(once).build().unwrap();
        let answered = run(&agent, "Test", is_streamed).await;
        let seen: Vec<usize> = client
            .requests()
            .iter()
            .map(|request| request.options.tools.len())
            .collect();
        assert_eq!(seen, [1, 0]);
        for answer in &answered.all {
            assert_eq!(names(&item(answer).unwrap().tools), ["search"]);
        }
    }
}

#[tokio::test]
async fn test_custom_client_retains_prepared_tool_fallback() {
    for is_streamed in [false, true] {
        let search = says("search", "", no_arguments(), "Seattle");
        let agent = ChatAgent::builder(FakeClient::default()).tools(search.clone());
        let answered = run(&agent.build().unwrap(), "Test", is_streamed).await;
        for answer in &answered.all {
            let item = item(answer).unwrap();
            let captured = named(&item, "search");
            assert_eq!(captured.spec().parameters, search.spec().parameters);
            assert_eq!(item.tools.len(), 1);
        }
    }
}

#[tokio::test]
async fn test_context_provider_tools_are_isolated_per_run() {
    /// Gives a tool with the name of the question.
    struct Asked(Arc<AtomicUsize>);

    impl ContextProvider for Asked {
        fn id(&self) -> &'static str {
            "query-tools"
        }

        fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
            self.0.fetch_add(1, Ordering::Relaxed);
            turn.add_tool(says(&turn.input[0].text(), "", no_arguments(), "x"));
            Box::pin(async {
                tokio::task::yield_now().await;
                Ok(())
            })
        }
    }

    let runs = Arc::default();
    let agent = ChatAgent::builder(FakeClient::default()).provider(Asked(Arc::clone(&runs)));
    let agent = agent.build().unwrap();
    let (first, second) = tokio::join!(run(&agent, "first", false), run(&agent, "second", false));
    for (name, answered) in [("first", first), ("second", second)] {
        assert_eq!(names(&item(&answered.all[1]).unwrap().tools), [name]);
    }
    assert_eq!(runs.load(Ordering::Relaxed), 2);
}

#[tokio::test]
async fn test_progressively_exposed_tools_are_retained() {
    for is_streamed in [false, true] {
        let finish = Tool::with_schema("finish", "", no_arguments(), {
            async |_: JsonMap, context: ToolContext| {
                context.tools.remove(&["finish"]);
                "Finished"
            }
        });
        let load = changes("load", "", no_arguments(), &[], Some(finish));
        let client = FakeClient::new([
            answer(vec![call("call_1", "load", &json!({}))]),
            answer(vec![call("call_2", "finish", &json!({}))]),
        ]);
        let agent = ChatAgent::builder(client).tools(load).build().unwrap();
        let answered = run(&agent, "Test", is_streamed).await;
        // Only the last update has the record.
        let records = answered.updates.iter().map(|update| {
            let properties = update.additional_properties.as_ref();
            properties.is_some_and(|it| it.contains_key(TOOL_DEFINITIONS))
        });
        let records: Vec<bool> = records.collect();
        assert_eq!(
            records.iter().filter(|has| **has).count(),
            usize::from(is_streamed)
        );
        assert_eq!(records.last().copied(), is_streamed.then_some(true));
        for answer in &answered.all {
            let item = item(answer).unwrap();
            assert_eq!(names(&item.tools), ["finish", "load"]);
            assert!(item.tools.iter().all(is_declaration));
            assert!(has_result(answer, "Finished"));
        }
    }
}

#[tokio::test]
async fn test_progressively_replaced_tool_rejects_ambiguous_evaluation() {
    for is_streamed in [false, true] {
        let new = says("search", "Search by city", city(), "Seattle");
        let about = "Load city search";
        let old = changes(
            "search",
            about,
            no_arguments(),
            &["search"],
            Some(new.clone()),
        );
        let client = FakeClient::new([
            answer(vec![call("call_1", "search", &json!({}))]),
            answer(vec![call("call_2", "search", &json!({"city": "Seattle"}))]),
        ]);
        let agent = ChatAgent::builder(client).tools(old).build().unwrap();
        for answer in &run(&agent, "Test", is_streamed).await.all {
            assert_changed(answer, "search");
            let given = EvalItem::from_answer("Test", answer).with_tools([new.clone()]);
            assert!(given.tools[0].is_same(&new));
            assert!(has_result(answer, "Seattle"));
        }
    }
}

#[tokio::test]
async fn test_boolean_numeric_schema_change_rejects_evaluation() {
    for constraint in ["const", "enum"] {
        let schema = |value: Value| {
            let value = if constraint == "enum" {
                json!([value])
            } else {
                value
            };
            let value = json!({"value": {constraint: value}});
            json!({"type": "object", "properties": value, "required": ["value"]})
        };
        let new = says("search", "", schema(json!(1)), "1");
        let old = changes("search", "", schema(json!(true)), &["search"], Some(new));
        let client = FakeClient::new([
            answer(vec![call("call_1", "search", &json!({"value": true}))]),
            answer(vec![call("call_2", "search", &json!({"value": 1}))]),
        ]);
        let agent = ChatAgent::builder(client).tools(old).build().unwrap();
        for answer in &run(&agent, "Test", false).await.all {
            assert_changed(answer, "search");
        }
    }
}

#[tokio::test]
async fn test_empty_snapshot_survives_agent_reconfiguration() {
    let agent = ChatAgent::builder(FakeClient::default()).build().unwrap();
    let unused = says("unused", "", no_arguments(), "");
    let now = ChatAgent::builder(FakeClient::default()).tools(unused);
    let now = now.build().unwrap();
    for answer in &run(&agent, "No tools", false).await.all {
        assert_eq!(answer.additional_properties[TOOL_DEFINITIONS], json!({}));
        let item = EvalItem::from_answer("No tools", answer);
        assert_eq!(
            item.with_tools_of(answer, Some(&now)).unwrap().tools.len(),
            0
        );
    }
}

#[tokio::test]
async fn test_empty_followup_stream_publishes_changed_tools() {
    for is_same_name in [false, true] {
        let name = if is_same_name { "load" } else { "finish" };
        let added = says(name, "New declaration", city(), "");
        let out: &[&str] = if is_same_name { &["load"] } else { &[] };
        let load = changes("load", "", no_arguments(), out, Some(added.clone()));
        let first = answer(vec![call("call_1", "load", &json!({}))]);
        let client = FakeClient::new([first]).then(Vec::new());
        let agent = ChatAgent::builder(client.clone()).tools(load);
        let answered = run(&agent.build().unwrap(), "Test", true).await;
        assert_eq!(client.calls(), 2);
        assert_eq!(answered.updates.last().unwrap().contents, []);
        for answer in &answered.all {
            if is_same_name {
                assert_changed(answer, "load");
                continue;
            }
            let item = item(answer).unwrap();
            assert_eq!(names(&item.tools), ["finish", "load"]);
            let finish = named(&item, "finish").spec();
            assert_eq!(finish.description, "New declaration");
            assert_eq!(finish.parameters, added.spec().parameters);
        }
    }
}

#[tokio::test]
async fn test_schema_snapshots_do_not_retain_runtime_objects() {
    let schema = json!({
        "type": "object",
        "properties": {"city": {"type": "string", "enum": ["Seattle", "Paris"]}},
        "required": ["city"],
        "additionalProperties": false,
    });
    let weather = says("weather", "Original description", schema.clone(), "Sunny");
    let weather = weather.with_property("runtime_marker", "not-in-snapshot");
    let agent = ChatAgent::builder(FakeClient::default()).tools(weather);
    let answered = run(&agent.build().unwrap(), "Weather?", false).await;
    let now = ChatAgent::builder(FakeClient::default()).build().unwrap();
    for answer in &answered.all {
        let item = EvalItem::from_answer("Weather?", answer);
        let item = item.with_tools_of(answer, Some(&now)).unwrap();
        assert_eq!(item.tools.len(), 1);
        let captured = named(&item, "weather");
        assert!(is_declaration(captured));
        assert_eq!(captured.spec().description, "Original description");
        assert_eq!(*captured.spec().parameters, schema);
        assert_eq!(captured.spec().additional_properties, JsonMap::new());
        let expected = json!({
            "weather": {"description": "Original description", "input_schema": schema},
        });
        assert_eq!(answer.additional_properties[TOOL_DEFINITIONS], expected);
    }
}
