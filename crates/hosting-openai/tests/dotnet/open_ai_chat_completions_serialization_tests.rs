use agent_framework_core::types::JsonMap;
use agent_framework_core::types::{
    AgentResponse, Annotation, Arguments, Content, FinishReason, Message, Role, UsageDetails,
};
use agent_framework_core::{ResponseFormat, ToolChoice, ToolRunner};
use agent_framework_hosting_openai::chat_completions::{
    CompletionHead, completion_from_run, messages_from_chat_completions,
};
use serde_json::{Value, json};

use crate::chat::{ask, chat, reasons, refused, run, run_with, said};
use crate::open_ai_responses_conformance_tests::speaker;

/// The contents of one message of the user, as JSON.
fn parts(parts: &Value) -> Vec<Value> {
    let messages = json!([{"role": "user", "content": parts}]);
    let messages = messages_from_chat_completions(&messages).unwrap();
    let contents = messages[0].contents.iter();
    contents
        .map(|content| Value::Object(content.to_json()))
        .collect()
}

/// .NET reads the address `data:image/png;…` as `image/*`. Here it keeps its type.
#[test]
fn multipart_message_round_trip_preserves_attachment_kinds_and_order() {
    let read = parts(&json!([
        {"type": "image_url", "image_url": {"url": "https://example.com/diagram.WEBP"}},
        {"type": "image_url", "image_url": {"url": "data:image/png;base64,AQI="}},
        {"type": "input_audio", "input_audio": {"data": "data:;base64,AQI=", "format": "WAV"}},
        {"type": "file", "file": {"file_id": "file_notes"}},
        {"type": "file", "file": {"file_data": "data:;base64,AQI=", "filename": "notes.txt"}},
    ]));
    assert_eq!(read[0]["uri"], "https://example.com/diagram.WEBP");
    assert_eq!(read[0]["media_type"], "image/webp");
    assert_eq!(read[1]["uri"], "data:image/png;base64,AQI=");
    assert_eq!(read[2]["uri"], "data:audio/wav;base64,AQI=");
    assert_eq!(read[3]["file_id"], "file_notes");
    assert_eq!(read[4]["uri"], "data:application/octet-stream;base64,AQI=");
    assert_eq!(read[4]["additional_properties"]["filename"], "notes.txt");
}

#[test]
fn multipart_image_maps_media_type_from_url() {
    for (file, kind) in [
        ("map.PNG", "image/png"),
        ("map.JPG", "image/jpeg"),
        ("map.JPEG", "image/jpeg"),
        ("map.GIF", "image/gif"),
        ("map.BMP", "image/bmp"),
        ("map", "image/*"),
        ("map.png?size=2", "image/png"),
        ("map.pdf", "image/*"),
    ] {
        let url = format!("https://example.com/{file}");
        let read = parts(&json!([{"type": "image_url", "image_url": {"url": url}}]));
        assert_eq!(
            (&read[0]["uri"], &read[0]["media_type"]),
            (&json!(url), &json!(kind))
        );
    }
}

#[test]
fn multipart_audio_normalizes_format_without_changing_data() {
    for (format, kind) in [
        ("MP3", "audio/mpeg"),
        ("OPUS", "audio/opus"),
        ("AAC", "audio/aac"),
        ("FLAC", "audio/flac"),
        ("PCM16", "audio/pcm"),
        ("other", "audio/*"),
    ] {
        for data in ["data:;base64,AQI=", "AQI="] {
            let sound = json!({"data": data, "format": format});
            let read = parts(&json!([{"type": "input_audio", "input_audio": sound}]));
            assert_eq!(read[0]["uri"], format!("data:{kind};base64,AQI="));
        }
    }
}

fn citation(regions: Value) -> Annotation {
    Annotation::citation()
        .with("title", "Source")
        .with("url", "https://example.com/source")
        .with("annotated_regions", regions)
}

/// .NET makes one choice of each content. A client reads the first choice only, so here all of it is in one, and what is no text
/// has a line of its own. A citation without a place is left out, because an official client needs one.
#[test]
fn to_chat_completion_maps_attachments_and_expands_citation_regions() {
    let region =
        |start: i64, end: i64| json!({"type": "text_span", "start_index": start, "end_index": end});
    let notes = citation(json!([region(0, 3), region(8, 11)]));
    let text = Content::text("One and two")
        .with_annotation(notes)
        .with_annotation(citation(json!([])));
    let message = Message::new(
        Role::ASSISTANT,
        vec![
            text,
            Content::data([1, 2], "image/png"),
            Content::uri("https://example.com/source", Some("image/png")).unwrap(),
            Content::data([1, 2], "audio/wav"),
            Content::hosted_file("file_notes"),
        ],
    );
    let result = Content::function_result("call_notes", "internal result");
    let mut answer = AgentResponse::new(vec![message, Message::new(Role::TOOL, vec![result])]);
    answer.finish_reason = Some(FinishReason::LENGTH);
    let usage = UsageDetails::new()
        .with(UsageDetails::INPUT, 8)
        .with(UsageDetails::OUTPUT, 4)
        .with(UsageDetails::CACHE_READ, 2);
    answer.usage_details = Some(usage);
    let mut head = CompletionHead::new("test-model");
    head.created = 1_700_000_000;
    head.service_tier = "flex".to_owned();
    let completion = completion_from_run(&answer, &head).unwrap();
    assert_eq!(completion["created"], 1_700_000_000);
    assert_eq!(
        (&completion["model"], &completion["service_tier"]),
        (&json!("test-model"), &json!("flex"))
    );
    let usage = &completion["usage"];
    assert_eq!(
        (&usage["prompt_tokens"], &usage["total_tokens"]),
        (&json!(8), &json!(12))
    );
    assert_eq!(usage["prompt_tokens_details"]["cached_tokens"], 2);
    assert_eq!(completion["choices"].as_array().unwrap().len(), 1);
    let choice = &completion["choices"][0];
    assert_eq!(choice["finish_reason"], "length");
    let message = &choice["message"];
    let text = "One and two\ndata:image/png;base64,AQI=\nhttps://example.com/source\nfile_notes\n";
    assert_eq!(message["content"], text);
    assert_eq!(message["audio"]["data"], "AQI=");
    let note = |start: i64, end: i64| {
        json!({"type": "url_citation", "url_citation": {
            "title": "Source", "url": "https://example.com/source", "start_index": start, "end_index": end,
        }})
    };
    assert_eq!(message["annotations"], json!([note(0, 3), note(8, 11)]));
}

#[test]
fn to_chat_completion_without_agent_usage_emits_zero_token_counts() {
    let answer = AgentResponse::new(vec![Message::assistant("Hello.")]);
    let completion = completion_from_run(&answer, &CompletionHead::new("test-model")).unwrap();
    let expected = json!({
        "completion_tokens": 0,
        "prompt_tokens": 0,
        "total_tokens": 0,
        "completion_tokens_details": {
            "accepted_prediction_tokens": 0,
            "audio_tokens": 0,
            "reasoning_tokens": 0,
            "rejected_prediction_tokens": 0,
        },
        "prompt_tokens_details": {"audio_tokens": 0, "cached_tokens": 0},
    });
    assert_eq!(completion["usage"], expected);
}

#[test]
fn to_request_info_projects_function_and_custom_tool_declarations() {
    let chart = json!({"type": "custom", "custom": {
        "name": "draw_chart",
        "description": "Draw a plot",
        "format": {"type": "grammar", "syntax": "lark", "definition": "start: \"bar\""},
    }});
    let schema = json!({"type": "object", "properties": {"city": {"type": "string"}}});
    let run = run_with(
        "tools",
        json!([
            {"type": "function", "function": {
                "name": "lookup_weather", "description": "Look up a forecast", "parameters": schema,
            }},
            {"type": "function", "function": {"name": "current_temperature"}},
            chart,
        ]),
    );
    let tools = &run.options.tools;
    let weather = tools[0].spec();
    assert_eq!(
        (&*weather.name, &*weather.description),
        ("lookup_weather", "Look up a forecast")
    );
    assert_eq!(*weather.parameters, schema);
    assert_eq!(tools[1].name(), "current_temperature");
    let ToolRunner::Service(json) = tools[2].runner() else {
        panic!("the service of the model runs it");
    };
    assert_eq!(serde_json::to_value(json).unwrap(), chart);
}

#[test]
fn tool_choice_round_trip_preserves_selection() {
    let lookup = json!({"type": "function", "function": {"name": "lookup_weather"}});
    let allowed = |mode: &str| json!({"type": "allowed_tools", "allowed_tools": {"mode": mode, "tools": [lookup]}});
    for (json, expected) in [
        (json!("auto"), ToolChoice::AUTO),
        (json!("none"), ToolChoice::NONE),
        (json!("required"), ToolChoice::REQUIRED),
        (lookup.clone(), ToolChoice::function("lookup_weather")),
        (
            json!({"type": "custom", "custom": {"name": "draw_chart"}}),
            ToolChoice::function("draw_chart"),
        ),
        (
            allowed("auto"),
            ToolChoice::AUTO.only(["lookup_weather"]).unwrap(),
        ),
        (
            allowed("required"),
            ToolChoice::REQUIRED.only(["lookup_weather"]).unwrap(),
        ),
    ] {
        assert_eq!(
            run_with("tool_choice", json).options.tool_choice,
            Some(expected)
        );
    }
}

#[test]
fn tool_choice_deserialize_rejects_invalid_shape() {
    for choice in [
        json!({"function": {"name": "lookup_weather"}}),
        json!({"type": "unknown"}),
        json!([]),
    ] {
        assert!(refused("tool_choice", choice).contains("not known"));
    }
}

#[test]
fn stop_sequences_deserialize_preserves_order() {
    for (stop, expected) in [
        (Value::Null, None),
        (json!("END"), Some(vec!["END"])),
        (
            json!(["END", "[DONE]", "\n\n", "---"]),
            Some(vec!["END", "[DONE]", "\n\n", "---"]),
        ),
    ] {
        let stops = run_with("stop", stop).options.stop;
        let expected =
            expected.map(|stops| stops.into_iter().map(str::to_owned).collect::<Vec<_>>());
        assert_eq!(stops, expected);
    }
}

#[test]
fn stop_sequences_deserialize_rejects_non_string_values() {
    for stop in [json!(42), json!(["END", 42])] {
        assert!(refused("stop", stop).contains("list of strings"));
    }
}

#[test]
fn stop_sequences_deserialize_rejects_more_than_four_stops() {
    assert!(refused("stop", json!(["A", "B", "C", "D", "E"])).contains("at most 4"));
}

#[test]
fn response_format_round_trip_preserves_selected_format() {
    let read = |format: Value| {
        run_with("response_format", format)
            .options
            .response_format
            .unwrap()
    };
    assert!(matches!(
        read(json!({"type": "text"})),
        ResponseFormat::Text
    ));
    assert!(matches!(
        read(json!({"type": "json_object"})),
        ResponseFormat::JsonObject
    ));
    let schema = json!({"type": "object", "properties": {"forecast": {"type": "string"}}});
    let ResponseFormat::JsonSchema(format) = read(json!({"type": "json_schema", "json_schema": {
        "name": "forecast", "description": "The weather forecast", "strict": true, "schema": schema,
    }})) else {
        panic!("a schema");
    };
    assert_eq!(format.name, "forecast");
    assert_eq!(format.description.as_deref(), Some("The weather forecast"));
    assert!(format.strict);
    assert_eq!(*format.schema, schema);
}

#[test]
fn response_format_deserialize_rejects_invalid_shape() {
    for format in [json!([]), json!({}), json!({"type": "unknown"})] {
        assert!(refused("response_format", format).contains("not known"));
    }
}

#[test]
fn deserialize_streaming_request_has_stream_flag() {
    let mut body = ask("Write a short poem about AI.");
    assert!(!run(body.clone()).stream);
    body["stream"] = json!(true);
    body["stream_options"] = json!({"include_usage": true});
    body["max_completion_tokens"] = json!(150);
    let run = run(body);
    assert!(run.stream && run.include_usage);
    assert_eq!(run.options.max_tokens, Some(150));
}

#[test]
fn to_choice_message_tool_call_non_ascii_arguments_preserves_characters() {
    let mut arguments = JsonMap::new();
    arguments.insert("location".to_owned(), json!("Ереван"));
    let call = Content::function_call("call_1", "get_weather", Arguments::Map(arguments));
    let answer = AgentResponse::new(vec![Message::new(Role::ASSISTANT, vec![call])]);
    let completion = completion_from_run(&answer, &CompletionHead::new("m")).unwrap();
    let call = &completion["choices"][0]["message"]["tool_calls"][0];
    assert_eq!(call["function"]["arguments"], r#"{"location":"Ереван"}"#);
}

/// The chunks of a server have what .NET reads from recorded ones.
async fn recorded(options: Value) -> Vec<Value> {
    let mut body = ask("Write a short poem about AI.");
    body["stream_options"] = options;
    chat(speaker(vec![Content::text("In circuits bright.")]))
        .chunks(&body)
        .await
}

#[tokio::test]
async fn parse_streaming_chunks_first_chunk_has_role() {
    let chunks = recorded(Value::Null).await;
    assert_eq!(chunks[0]["choices"][0]["delta"]["role"], "assistant");
}

#[tokio::test]
async fn parse_streaming_chunks_accumulate_content_matches_expected() {
    assert_eq!(said(&recorded(Value::Null).await), "In circuits bright.");
}

#[tokio::test]
async fn parse_streaming_chunks_last_chunk_has_finish_reason() {
    let chunks = recorded(Value::Null).await;
    assert_eq!(reasons(&chunks[chunks.len() - 1..]), ["stop"]);
    assert!(chunks.iter().all(|chunk| chunk.get("usage").is_none()));
}

#[tokio::test]
async fn parse_streaming_chunks_last_chunk_has_usage() {
    let chunks = recorded(json!({"include_usage": true})).await;
    let (last, others) = chunks.split_last().unwrap();
    assert_eq!(last["choices"], json!([]));
    assert_eq!(last["usage"]["total_tokens"], 43);
    assert!(others.iter().all(|chunk| chunk["usage"].is_null()));
}
