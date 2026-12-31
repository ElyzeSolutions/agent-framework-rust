use super::*;

#[test]
fn test_agui_tool_result_to_agent_framework() {
    let tool_result_message = json!({
        "role": "tool",
        "content": "{\"accepted\": true, \"steps\": []}",
        "toolCallId": "call_123",
        "id": "msg_456",
    });
    let messages = read(&json!([tool_result_message]));
    assert_eq!(len(&messages), 1);
    let message = &messages[0];
    assert_eq!(message["role"], "user");
    assert_eq!(len(&message["contents"]), 1);
    assert_eq!(message["contents"][0]["type"], "text");
    assert_eq!(
        message["contents"][0]["text"],
        "{\"accepted\": true, \"steps\": []}"
    );
    assert!(!message["additional_properties"].is_null());
    assert_eq!(message["additional_properties"]["is_tool_result"], true);
    assert_eq!(message["additional_properties"]["tool_call_id"], "call_123");
}

#[test]
fn test_function_approval_requires_real_boolean() {
    for approved in [
        json!(null),
        json!("true"),
        json!("false"),
        json!(1),
        json!(0),
        json!([]),
    ] {
        let mut approval = json!({"id": "approval_1", "call_id": "call_1", "name": "sensitive_action", "arguments": {}});
        if !approved.is_null() {
            approval["approved"] = approved.clone();
        }
        let messages =
            read(&json!([{"role": "user", "content": "", "function_approvals": [approval]}]));
        let response = &messages[0]["contents"][0];
        assert_eq!(response["type"], "function_approval_response");
        assert_eq!(response["approved"], false);
    }
}

#[test]
fn test_tool_approval_accepted_requires_real_boolean() {
    for (accepted, expected) in [
        (json!(true), json!(true)),
        (json!(false), json!(false)),
        (json!("true"), json!(false)),
        (json!(1), json!(false)),
        (json!(null), json!(false)),
    ] {
        let messages = read(&json!([
            {
                "role": "assistant",
                "tool_calls": [{
                    "id": "call_1",
                    "type": "function",
                    "function": {"name": "sensitive_action", "arguments": {}},
                }],
            },
            {
                "role": "tool",
                "toolCallId": "call_1",
                "content": dumps(&json!({"accepted": accepted})),
            },
        ]));
        let response = &messages[1]["contents"][0];
        assert_eq!(response["type"], "function_approval_response");
        assert!(response["approved"] == expected);
    }
}

#[test]
fn test_agui_tool_approval_updates_tool_call_arguments() {
    let mut messages_input = json!([
        {
            "role": "assistant",
            "content": "",
            "tool_calls": [{
                "id": "call_123",
                "type": "function",
                "function": {
                    "name": "generate_task_steps",
                    "arguments": {
                        "steps": [
                            {"description": "Boil water", "status": "enabled"},
                            {"description": "Brew coffee", "status": "enabled"},
                            {"description": "Serve coffee SECRET-ARGUMENT", "status": "enabled"},
                        ],
                    },
                },
            }],
            "id": "msg_1",
        },
        {
            "role": "tool",
            "content": dumps(&json!({
                "accepted": true,
                "steps": [
                    {"description": "Boil water", "status": "enabled"},
                    {"description": "Serve coffee SECRET-ARGUMENT", "status": "enabled"},
                ],
            })),
            "toolCallId": "call_123",
            "id": "msg_2",
        },
    ]);
    let (messages, logs) = logs_of(|| read_and_change(&mut messages_input));
    assert_eq!(len(&messages), 2);
    let assistant_msg = &messages[0];
    let func_call = items(&assistant_msg["contents"])
        .find(|content| content["type"] == "function_call")
        .unwrap();
    assert_eq!(
        func_call["arguments"],
        json!({
            "steps": [
                {"description": "Boil water", "status": "enabled"},
                {"description": "Serve coffee SECRET-ARGUMENT", "status": "enabled"},
            ],
        })
    );
    assert_eq!(
        messages_input[0]["tool_calls"][0]["function"]["arguments"],
        json!({
            "steps": [
                {"description": "Boil water", "status": "enabled"},
                {"description": "Brew coffee", "status": "disabled"},
                {"description": "Serve coffee SECRET-ARGUMENT", "status": "enabled"},
            ],
        })
    );
    let approval_msg = &messages[1];
    let approval_content = items(&approval_msg["contents"])
        .find(|content| content["type"] == "function_approval_response")
        .unwrap();
    assert!(!approval_content["function_call"].is_null());
    assert_eq!(
        arguments_of(&approval_content["function_call"]),
        json!({
            "steps": [
                {"description": "Boil water", "status": "enabled"},
                {"description": "Serve coffee SECRET-ARGUMENT", "status": "enabled"},
            ],
        })
    );
    assert!(!has(&json!(logs), "SECRET-ARGUMENT"));
    assert!(!approval_content["additional_properties"].is_null());
    assert_eq!(
        approval_content["additional_properties"]["ag_ui_state_args"],
        json!({
            "steps": [
                {"description": "Boil water", "status": "enabled"},
                {"description": "Brew coffee", "status": "disabled"},
                {"description": "Serve coffee SECRET-ARGUMENT", "status": "enabled"},
            ],
        })
    );
}

#[test]
fn test_agui_tool_approval_from_confirm_changes_maps_to_function_call() {
    let messages_input = json!([
        {
            "role": "assistant",
            "content": "",
            "tool_calls": [
                {
                    "id": "call_tool",
                    "type": "function",
                    "function": {"name": "get_datetime", "arguments": {}},
                },
                {
                    "id": "call_confirm",
                    "type": "function",
                    "function": {"name": "confirm_changes", "arguments": {"function_call_id": "call_tool"}},
                },
            ],
            "id": "msg_1",
        },
        {
            "role": "tool",
            "content": dumps(&json!({"accepted": true, "function_call_id": "call_tool"})),
            "toolCallId": "call_confirm",
            "id": "msg_2",
        },
    ]);
    let messages = read(&messages_input);
    let approval_msg = &messages[1];
    let approval_content = items(&approval_msg["contents"])
        .find(|content| content["type"] == "function_approval_response")
        .unwrap();
    assert!(!approval_content["function_call"].is_null());
    assert_eq!(approval_content["function_call"]["call_id"], "call_tool");
    assert!(!approval_content["function_call"].is_null());
    assert_eq!(approval_content["function_call"]["name"], "get_datetime");
    assert!(!approval_content["function_call"].is_null());
    assert_eq!(arguments_of(&approval_content["function_call"]), json!({}));
    assert_eq!(
        messages_input[0]["tool_calls"][0]["function"]["arguments"],
        json!({})
    );
}

#[test]
fn test_agui_tool_approval_from_confirm_changes_falls_back_to_sibling_call() {
    let messages_input = json!([
        {
            "role": "assistant",
            "content": "",
            "tool_calls": [
                {
                    "id": "call_tool",
                    "type": "function",
                    "function": {"name": "get_datetime", "arguments": {}},
                },
                {
                    "id": "call_confirm",
                    "type": "function",
                    "function": {"name": "confirm_changes", "arguments": {}},
                },
            ],
            "id": "msg_1",
        },
        {
            "role": "tool",
            "content": dumps(&json!({
                "accepted": true,
                "steps": [{"description": "Approve get_datetime", "status": "enabled"}],
            })),
            "toolCallId": "call_confirm",
            "id": "msg_2",
        },
    ]);
    let messages = read(&messages_input);
    let approval_msg = &messages[1];
    let approval_content = items(&approval_msg["contents"])
        .find(|content| content["type"] == "function_approval_response")
        .unwrap();
    assert!(!approval_content["function_call"].is_null());
    assert_eq!(approval_content["function_call"]["call_id"], "call_tool");
    assert!(!approval_content["function_call"].is_null());
    assert_eq!(approval_content["function_call"]["name"], "get_datetime");
    assert!(!approval_content["function_call"].is_null());
    assert_eq!(arguments_of(&approval_content["function_call"]), json!({}));
    assert_eq!(
        messages_input[0]["tool_calls"][0]["function"]["arguments"],
        json!({})
    );
}

#[test]
fn test_agui_tool_approval_from_generate_task_steps_maps_to_function_call() {
    let messages_input = json!([
        {
            "role": "assistant",
            "content": "",
            "tool_calls": [
                {
                    "id": "call_tool",
                    "type": "function",
                    "function": {"name": "get_datetime", "arguments": {}},
                },
                {
                    "id": "call_steps",
                    "type": "function",
                    "function": {
                        "name": "generate_task_steps",
                        "arguments": {
                            "function_name": "get_datetime",
                            "function_call_id": "call_tool",
                            "function_arguments": {},
                            "steps": [{"description": "Execute get_datetime", "status": "enabled"}],
                        },
                    },
                },
            ],
            "id": "msg_1",
        },
        {
            "role": "tool",
            "content": dumps(&json!({
                "accepted": true,
                "steps": [{"description": "Execute get_datetime", "status": "enabled"}],
            })),
            "toolCallId": "call_steps",
            "id": "msg_2",
        },
    ]);
    let messages = read(&messages_input);
    let approval_msg = &messages[1];
    let approval_content = items(&approval_msg["contents"])
        .find(|content| content["type"] == "function_approval_response")
        .unwrap();
    assert!(!approval_content["function_call"].is_null());
    assert_eq!(approval_content["function_call"]["call_id"], "call_tool");
    assert!(!approval_content["function_call"].is_null());
    assert_eq!(approval_content["function_call"]["name"], "get_datetime");
    assert!(!approval_content["function_call"].is_null());
    assert_eq!(arguments_of(&approval_content["function_call"]), json!({}));
}

#[test]
fn test_agui_multiple_messages_to_agent_framework() {
    let messages_input = json!([
        {"role": "user", "content": "First message", "id": "msg-1"},
        {"role": "assistant", "content": "Second message", "id": "msg-2"},
        {"role": "user", "content": "Third message", "id": "msg-3"},
    ]);
    let messages = read(&messages_input);
    assert_eq!(len(&messages), 3);
    assert_eq!(messages[0]["role"], "user");
    assert_eq!(messages[1]["role"], "assistant");
    assert_eq!(messages[2]["role"], "user");
}

#[test]
fn test_agui_empty_messages() {
    let messages = read(&json!([]));
    assert_eq!(len(&messages), 0);
}

#[test]
fn test_agui_function_approvals() {
    let agui_msg = json!({
        "role": "user",
        "function_approvals": [
            {
                "call_id": "call-1",
                "name": "search",
                "arguments": {"query": "test"},
                "approved": true,
                "id": "approval-1",
            },
            {
                "call_id": "call-2",
                "name": "update",
                "arguments": {"value": 42},
                "approved": false,
                "id": "approval-2",
            },
        ],
        "id": "msg-123",
    });
    let messages = read(&json!([agui_msg]));
    assert_eq!(len(&messages), 1);
    let msg = &messages[0];
    assert_eq!(msg["role"], "user");
    assert_eq!(len(&msg["contents"]), 2);
    assert_eq!(msg["contents"][0]["type"], "function_approval_response");
    assert_eq!(msg["contents"][0]["approved"], true);
    assert_eq!(msg["contents"][0]["id"], "approval-1");
    assert!(!msg["contents"][0]["function_call"].is_null());
    assert_eq!(msg["contents"][0]["function_call"]["name"], "search");
    assert!(!msg["contents"][0]["function_call"].is_null());
    assert_eq!(msg["contents"][0]["function_call"]["call_id"], "call-1");
    assert_eq!(msg["contents"][1]["type"], "function_approval_response");
    assert_eq!(msg["contents"][1]["id"], "approval-2");
    assert_eq!(msg["contents"][1]["approved"], false);
}
