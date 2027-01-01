//! What the client sends, and what it does not say.

use agent_framework_core::types::{Content, ErrorKind, Message};
use agent_framework_core::{ChatClient as _, ChatOptions, ChatRequest, Environment, ToolRunner};
use agent_framework_gemini::GeminiChatClientBuilder;
use serde_json::{Value, json};

use crate::logs::logs_of;
use crate::service::{
    Answer, Service, answer, ask, assistant, body, builder, client, client_of, config, hello, open,
    parts, read, send, whole,
};

fn model(name: &str) -> ChatOptions {
    ChatOptions {
        model: Some(name.into()),
        ..ChatOptions::default()
    }
}

fn hi() -> Service {
    Service::whole(answer(json!([{"text": "Hi"}])))
}

/// The address and the path of a request of this client.
fn sent(builder: GeminiChatClientBuilder, name: &str) -> (String, String) {
    let service = hi();
    let transport = service.clone();
    let client = builder
        .connect_with(move |_| Ok(transport))
        .build()
        .unwrap();
    send(&client, whole(model(name))).unwrap();
    (client.service_url().to_owned(), service.request().path)
}

fn cloud(location: &str) -> GeminiChatClientBuilder {
    let token: std::sync::Arc<str> = "token".into();
    let builder = builder().vertexai(true).project("p").location(location);
    builder.credentials(token)
}

#[test]
fn each_region_of_vertex_has_its_address() {
    for (location, address) in [
        ("global", "https://aiplatform.googleapis.com"),
        ("us", "https://aiplatform.us.rep.googleapis.com"),
        ("eu", "https://aiplatform.eu.rep.googleapis.com"),
        (
            "europe-west6",
            "https://europe-west6-aiplatform.googleapis.com",
        ),
    ] {
        let (found, path) = sent(cloud(location), "m");
        assert_eq!(found, address);
        let start = format!("v1beta1/projects/p/locations/{location}/");
        assert!(path.starts_with(&start));
    }
}

/// The region is a part of the host, and the token goes there.
#[test]
fn a_region_with_another_sign_is_an_error() {
    for region in ["example.org/x", "example.org#", "a@b", "a:1", "a b"] {
        let error = cloud(region)
            .connect_with(|_| Ok(hi()))
            .build()
            .unwrap_err();
        assert!(error.message().contains("GOOGLE_CLOUD_LOCATION"), "{error}");
    }
}

#[test]
fn credentials_without_a_place_go_to_the_global_one() {
    let token: std::sync::Arc<str> = "token".into();
    let with_token = || {
        builder()
            .vertexai(true)
            .credentials(std::sync::Arc::clone(&token))
    };
    let (_, path) = sent(with_token().project("p"), "m");
    assert!(path.starts_with("v1beta1/projects/p/locations/global/"));
    let error = with_token().connect_with(|_| Ok(hi())).build().unwrap_err();
    assert!(error.message().contains("GOOGLE_CLOUD_PROJECT"));
}

#[test]
fn a_model_can_have_a_full_name() {
    let path = |name: &str| sent(cloud("global"), name).1;
    let start = "v1beta1/projects/p/locations/global/publishers";
    assert_eq!(
        path("meta/llama"),
        format!("{start}/meta/models/llama:generateContent")
    );
    let tuned = "projects/q/locations/us/endpoints/7";
    assert_eq!(path(tuned), format!("v1beta1/{tuned}:generateContent"));
    let own = sent(builder().api_key("key"), "tunedModels/mine").1;
    assert_eq!(own, "v1/tunedModels/mine:generateContent");
}

#[test]
fn the_version_of_the_api_is_a_setting() {
    let set = |version: &str| {
        let environment = Environment::empty().with("GOOGLE_GENAI_API_VERSION", version);
        builder().environment(environment).api_key("key")
    };
    assert_eq!(sent(set("beta"), "m").1, "v1beta/models/m:generateContent");
    assert_eq!(sent(set("v7"), "m").1, "v7/models/m:generateContent");
    let chosen = set("v7").api_version("v8");
    assert_eq!(sent(chosen, "m").1, "v8/models/m:generateContent");
}

/// The name of a model can come from a user of the program.
#[test]
fn the_name_of_a_model_cannot_lead_to_another_path() {
    let service = Service::default();
    for name in ["../files", "a/../../b", "m?key=1", "m&alt=sse"] {
        let error = ask(&service, model(name)).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue, "{name}");
    }
    let service = hi();
    ask(&service, model("a b#c")).unwrap();
    assert_eq!(
        service.request().path,
        "v1/models/a%20b%23c:generateContent"
    );
}

#[test]
fn an_option_that_would_do_nothing_is_refused() {
    let options = |change: fn(&mut ChatOptions)| {
        let mut options = ChatOptions::default();
        change(&mut options);
        options
    };
    for (name, options) in [
        ("user", options(|it| it.user = Some("u".into()))),
        (
            "conversation_id",
            options(|it| it.conversation_id = Some("c".into())),
        ),
        (
            "allow_multiple_tool_calls",
            options(|it| it.allow_multiple_tool_calls = Some(false)),
        ),
    ] {
        let error = client().prepare(&hello(options)).unwrap_err();
        assert!(error.message().contains(name));
    }
}

#[test]
fn some_open_options_stand_beside_the_messages() {
    let settings = json!([{"category": "HARM_CATEGORY_HARASSMENT", "threshold": "BLOCK_NONE"}]);
    let body = body(open(json!({
        "safety_settings": settings,
        "cached_content": "cachedContents/7",
        "responseModalities": ["IMAGE"],
        "nothing": null,
    })));
    assert_eq!(body["safetySettings"], settings);
    assert_eq!(body["cachedContent"], "cachedContents/7");
    assert_eq!(
        body["generationConfig"],
        json!({"responseModalities": ["IMAGE"]})
    );
}

/// The old form of a schema has no references and no type `null`.
#[test]
fn a_response_schema_gets_the_form_of_gemini() {
    let schema = json!({
        "$defs": {
            "Pet": {"type": "object", "properties": {"name": {"type": ["string", "null"]}}},
            "a/b %": {"type": "object", "properties": {"left": {"$ref": "#/properties/size"}}},
        },
        "type": "object",
        "properties": {
            "pet": {"anyOf": [{"$ref": "#/$defs/Pet"}, {"type": "null"}]},
            "tree": {"$ref": "#/$defs/a~1b%20%25"},
            "size": {"type": ["integer", "string"], "min_items": 2},
            "kind": {"const": "cat"},
        },
    });
    let expected = json!({
        "type": "OBJECT",
        "properties": {
            "pet": {
                "nullable": true,
                "type": "OBJECT",
                "properties": {"name": {"type": "STRING", "nullable": true}},
            },
            "tree": {"type": "OBJECT", "properties": {"left": {
                "anyOf": [{"type": "INTEGER"}, {"type": "STRING"}], "minItems": 2,
            }}},
            "size": {"anyOf": [{"type": "INTEGER"}, {"type": "STRING"}], "minItems": 2},
            "kind": {"enum": ["cat"]},
        },
    });
    let config = config(open(json!({"response_schema": schema})));
    assert_eq!(config["responseSchema"], expected);
}

/// An empty place would let the model write anything, and nobody would know why.
#[test]
fn a_reference_that_gemini_cannot_have_is_an_error() {
    let tree = json!({"type": "object", "properties": {"left": {"$ref": "#/$defs/Tree"}}});
    for (name, definitions) in [
        ("#/$defs/Tree", json!({"Tree": tree})),
        ("#/$defs/Other", json!({"Tree": tree})),
        ("https://schemas.example/tree", json!({})),
        ("#", json!({})),
    ] {
        let schema = json!({
            "type": "object", "properties": {"tree": {"$ref": name}}, "$defs": definitions,
        });
        let options = open(json!({"response_schema": schema}));
        let error = client().prepare(&hello(options)).unwrap_err();
        assert!(error.message().contains("response_schema"), "{error}");
        assert!(error.message().contains(name), "{error}");
    }
}

/// Definitions that use each other twice would double the schema at each step.
#[test]
fn a_hostile_schema_ends() {
    let mut schema = json!({"type": "string"});
    for _ in 0..200 {
        schema = json!({"type": "array", "items": schema});
    }
    let config = config(open(json!({"response_schema": schema})));
    assert_eq!(config["responseSchema"]["type"], "ARRAY");

    let twice = |next: usize| {
        let next = json!({"$ref": format!("#/$defs/d{next}")});
        json!({"type": "object", "properties": {"a": next, "b": next}})
    };
    let all: serde_json::Map<_, _> = (0..40)
        .map(|at| (format!("d{at}"), twice(at + 1)))
        .collect();
    let schema = json!({"$defs": all, "$ref": "#/$defs/d0"});
    let error = client().prepare(&hello(open(json!({"response_schema": schema}))));
    assert!(error.unwrap_err().message().contains("response_schema"));
}

/// A tool of Google ran. Its call and its result go back as they came.
#[test]
fn a_hosted_tool_goes_back_as_it_came() {
    let answer = json!([
        {"toolCall": {"id": "1", "toolType": "URL_CONTEXT", "args": {"url": "u"}}},
        {"toolResponse": {"id": "1", "toolType": "URL_CONTEXT", "response": {"page": ["ä", 1]}}},
    ]);
    assert_eq!(Value::from(parts(read(answer.clone()))), answer);
}

#[test]
fn a_picture_of_the_model_goes_back_to_it() {
    let picture = json!([{"inlineData": {"mimeType": "image/png", "data": "aW1hZ2U="}}]);
    let contents = read(picture.clone());
    assert_eq!(contents[0].bytes().unwrap().unwrap(), b"image");
    assert_eq!(Value::from(parts(contents)), picture);
}

#[test]
fn no_secret_is_in_a_text_for_people() {
    let secret = "AIza-secret";
    let ((), logs) = logs_of(|| {
        let refused = || Service::refusing(401, json!({"error": {"message": "no"}}));
        let service = refused();
        let transport = service.clone();
        let client = builder().api_key(secret).model("m");
        let client = client.connect_with(move |_| Ok(transport)).build().unwrap();
        let error = send(&client, whole(ChatOptions::default())).unwrap_err();
        for text in [
            format!("{client:?}"),
            format!("{error:?}"),
            error.to_string(),
        ] {
            assert!(!text.contains(secret), "{text}");
        }
        assert!(service.request().headers["x-goog-api-key"].is_sensitive());
    });
    assert!(!logs.concat().contains(secret));

    let request = ChatRequest::new(vec![Message::user(secret)], ChatOptions::default());
    let body = client().prepare(&request).unwrap();
    assert!(!format!("{body:?}").contains(secret));
}

#[test]
fn a_very_long_conversation_takes_linear_time() {
    let start = std::time::Instant::now();
    let mut messages = Vec::new();
    for turn in 0..10_000 {
        let id = format!("call-{turn}");
        messages.push(Message::user("Go on"));
        messages.push(assistant(vec![Content::function_call(&id, "f", "{}")]));
        messages.push(Message::tool(vec![Content::function_result(&id, "done")]));
    }
    let request = ChatRequest::new(messages, ChatOptions::default());
    let body = client().prepare(&request).unwrap();
    assert_eq!(body.fields["contents"].as_array().unwrap().len(), 30_000);
    assert!(start.elapsed() < std::time::Duration::from_secs(15));
}

/// Two conversations use one client at the same time.
#[test]
fn two_calls_at_the_same_time_keep_their_answers() {
    let service = Service::new(["one", "two"].map(|text| {
        let answer = answer(json!([{"text": text}]));
        Answer::Body(http::StatusCode::OK, answer.to_string())
    }));
    let client = client_of(&service);
    crate::service::run(async {
        use agent_framework_core::ChatClient as _;
        let one = client.respond(whole(ChatOptions::default())).finish();
        let two = client.respond(whole(ChatOptions::default())).finish();
        let (one, two) = tokio::join!(one, two);
        assert_eq!(
            (one.unwrap().text(), two.unwrap().text()),
            ("one".into(), "two".into())
        );
    });
}

#[test]
fn a_tool_shows_no_key() {
    use agent_framework_gemini::tools::{HostedMcpServer, MapsGrounding};
    let mut server = HostedMcpServer::new("https://user:key-1@tools.example.com/mcp?token=key-2");
    server.headers = vec![("x-api-key".to_owned(), "key-3".to_owned())];
    let auth = json!({"apiKeyConfig": {"apiKeyString": "key-4"}});
    let maps = MapsGrounding {
        auth_config: auth.as_object().cloned(),
        ..MapsGrounding::default()
    };
    let shown = format!("{server:?} {maps:?}");
    assert!(!shown.contains("key-"), "{shown}");
    assert!(shown.contains("tools.example.com"), "{shown}");
}

/// A person can forbid it for all clients of a process.
#[test]
fn the_name_of_the_product_goes_out_when_nobody_forbids_it() {
    for (switch, is_named) in [("", true), ("false", true), ("true", false), ("1", false)] {
        let environment = Environment::empty().with("AGENT_FRAMEWORK_USER_AGENT_DISABLED", switch);
        let server = hi();
        let transport = server.clone();
        let client = builder().environment(environment).api_key("k").model("m");
        let client = client.connect_with(move |_| Ok(transport)).build().unwrap();
        let request = whole(ChatOptions::default());
        send(&client, request).unwrap();
        let headers = server.request().headers;
        assert_eq!(headers.contains_key("user-agent"), is_named, "{switch}");
        assert_eq!(
            headers.contains_key("x-goog-api-client"),
            is_named,
            "{switch}"
        );
    }
}

/// The service has a search on the web, but no shell that runs in this program.
#[test]
fn the_client_offers_the_search_of_the_service() {
    let client = client();
    let search = client.web_search_tool().unwrap();
    assert!(matches!(search.runner(), ToolRunner::Service(_)));
    assert!(client.shell_tool(search).unwrap().is_none());
}

/// Gemini wants as many results in a turn as there are calls in the turn before it.
#[test]
fn calls_in_several_messages_go_out_as_one_turn() {
    let call = |id: &str| assistant(vec![Content::function_call(id, "look", "{}")]);
    let result = |id: &str| Message::tool(vec![Content::function_result(id, "found")]);
    let messages = vec![
        Message::user("Look."),
        call("a"),
        Message::assistant("One more."),
        call("b"),
        result("a"),
        result("b"),
        Message::assistant("Done."),
        Message::assistant("Really."),
    ];
    let body = crate::service::body_of(messages, ChatOptions::default());
    let sent_call = |id: &str| json!({"functionCall": {"id": id, "name": "look", "args": {}}});
    let sent_result = |id: &str| json!({"functionResponse": {"id": id, "name": "look", "response": {"result": "found"}}});
    assert_eq!(
        body["contents"],
        json!([
            {"role": "user", "parts": [{"text": "Look."}]},
            {"role": "model", "parts": [sent_call("a"), {"text": "One more."}, sent_call("b")]},
            {"role": "user", "parts": [sent_result("a"), sent_result("b")]},
            {"role": "model", "parts": [{"text": "Done."}]},
            {"role": "model", "parts": [{"text": "Really."}]},
        ])
    );
}

/// A call with an id of the provider and one of the framework, and its result.
fn call_and_result(id: &str, call_id: &str, tool: &str, text: &str) -> [Content; 2] {
    let mut call = Content::function_call(call_id, tool, "{}");
    call.as_function_call_mut().unwrap().id = Some(id.to_owned());
    let mut result = Content::function_result(call_id, text);
    result.as_function_result_mut().unwrap().id = Some(id.to_owned());
    [call, result]
}

#[test]
fn a_result_has_the_name_of_its_own_call() {
    let [weather, sunny] = call_and_result("1", "x", "weather", "sunny");
    let [balance, hundred] = call_and_result("2", "x", "balance", "100");
    let messages = vec![
        Message::user("Look."),
        assistant(vec![weather, balance]),
        Message::tool(vec![sunny, hundred]),
    ];
    let body = crate::service::body_of(messages, ChatOptions::default());
    let results = body["contents"][2]["parts"].as_array().unwrap().iter();
    let results = results.map(|part| {
        let answer = &part["functionResponse"];
        (answer["name"].clone(), answer["response"]["result"].clone())
    });
    let expected = [("weather", "sunny"), ("balance", "100")];
    let expected = expected.map(|(name, text)| (json!(name), json!(text)));
    assert_eq!(results.collect::<Vec<_>>(), expected);
}

/// Without framework ids the order decides.
#[test]
fn two_results_with_one_id_have_the_names_of_their_calls() {
    let call = |name: &str| Content::function_call("p", name, "{}");
    let messages = vec![
        Message::user("Look."),
        assistant(vec![call("weather"), call("stock")]),
        Message::tool(vec![
            Content::function_result("p", "sunny"),
            Content::function_result("p", "12"),
        ]),
    ];
    let sent = crate::service::body_of(messages, ChatOptions::default());
    let call = |n: usize| &sent["contents"][1]["parts"][n]["functionCall"];
    let result = |n: usize| &sent["contents"][2]["parts"][n]["functionResponse"];
    for (place, name) in ["weather", "stock"].into_iter().enumerate() {
        assert_eq!(result(place)["name"], name);
        assert_eq!(result(place)["id"], call(place)["id"]);
    }
    assert_ne!(call(0)["id"], call(1)["id"]);
}
