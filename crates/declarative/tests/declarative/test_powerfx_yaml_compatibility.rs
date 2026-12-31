//! The formulas of the sample workflows.

mod test_power_fx_builtin_functions {
    use agent_framework_declarative::{Record, WorkflowState};
    use serde_json::json;

    use crate::support::{gives, state};

    #[test]
    fn test_concat_simple() {
        let state = state(json!({"Local.userName": "Alice"}));
        gives(
            &state,
            r#"=Concat("Nice to meet you, ", Local.userName, "!")"#,
            "Nice to meet you, Alice!",
        );
    }

    #[test]
    fn test_concat_multiple_args() {
        let state = state(json!({"Local.greeting": "Hello", "Local.name": "World"}));
        gives(
            &state,
            r#"=Concat(Local.greeting, ", ", Local.name, "!")"#,
            "Hello, World!",
        );
    }

    #[test]
    fn test_concat_with_local_namespace() {
        let state = state(json!({"Local.Problem": "2 + 2"}));
        gives(
            &state,
            r#"=Concat("Starting math coaching session for: ", Local.Problem)"#,
            "Starting math coaching session for: 2 + 2",
        );
    }

    #[test]
    fn test_if_with_isblank() {
        for (name, expected) in [("", "World"), ("Alice", "Alice")] {
            let state = WorkflowState::new(Record::new().with("name", name)).unwrap();
            let formula = "=If(IsBlank(Workflow.Inputs.name), \"World\", Workflow.Inputs.name)";
            gives(&state, formula, expected);
        }
    }

    #[test]
    fn test_not_function() {
        for is_complete in [false, true] {
            let state = state(json!({"Local.EscalationParameters": {"IsComplete": is_complete}}));
            gives(
                &state,
                "=Not(Local.EscalationParameters.IsComplete)",
                !is_complete,
            );
        }
    }

    #[test]
    fn test_or_function() {
        for (feeling, expected) in [("great", true), ("good", true), ("bad", false)] {
            let state = state(json!({"Local.feeling": feeling}));
            let formula = "=Or(Local.feeling = \"great\", Local.feeling = \"good\")";
            gives(&state, formula, expected);
        }
    }

    #[test]
    fn test_upper_function() {
        let state = state(json!({"System.LastMessage": {"Text": "hello world"}}));
        gives(&state, "=Upper(System.LastMessage.Text)", "HELLO WORLD");
    }

    #[test]
    fn test_find_function() {
        for (response, expected) in [
            ("CONGRATULATIONS! You solved it!", true),
            ("Try again", false),
        ] {
            let state = state(json!({"Local.TeacherResponse": response}));
            let formula = "=Not(IsBlank(Find(\"CONGRATULATIONS\", Upper(Local.TeacherResponse))))";
            gives(&state, formula, expected);
        }
    }
}

mod test_power_fx_system_variables {
    use serde_json::json;

    use crate::support::{gives, state};

    #[test]
    fn test_system_conversation_id() {
        let state = state(json!({"System.ConversationId": "conv-12345"}));
        gives(&state, "=System.ConversationId", "conv-12345");
    }

    #[test]
    fn test_system_last_message_text() {
        let state = state(json!({"System.LastMessage": {"Text": "Hello"}}));
        gives(&state, "=System.LastMessage.Text", "Hello");
    }

    #[test]
    fn test_system_last_message_exit_check() {
        for (value, expected) in [("hello", true), ("exit", false)] {
            let state = state(json!({"System.LastMessage.Text": value}));
            gives(
                &state,
                r#"=Upper(System.LastMessage.Text) <> "EXIT""#,
                expected,
            );
        }
    }
}

mod test_power_fx_comparison_operators {
    use serde_json::json;

    use crate::support::{gives, state};

    #[test]
    fn test_less_than() {
        for (value, expected) in [(30, true), (70, false)] {
            let state = state(json!({"Local.age": value}));
            gives(&state, "=Local.age < 65", expected);
        }
    }

    #[test]
    fn test_less_than_with_local() {
        for (value, expected) in [(2, true), (5, false)] {
            let state = state(json!({"Local.TurnCount": value}));
            gives(&state, "=Local.TurnCount < 4", expected);
        }
    }

    #[test]
    fn test_equality() {
        for (value, expected) in [("great", true), ("bad", false)] {
            let state = state(json!({"Local.feeling": value}));
            gives(&state, r#"=Local.feeling = "great""#, expected);
        }
    }

    #[test]
    fn test_inequality() {
        let state = state(json!({"Local.status": "active"}));
        gives(&state, r#"=Local.status <> "done""#, true);
        gives(&state, r#"=Local.status <> "active""#, false);
    }
}

mod test_power_fx_arithmetic {
    use serde_json::json;

    use crate::support::{gives, state};

    #[test]
    fn test_addition() {
        let state = state(json!({"Local.TurnCount": 3}));
        gives(&state, "=Local.TurnCount + 1", 4);
    }
}

mod test_power_fx_custom_functions {
    use serde_json::json;

    use crate::support::{gives, state};

    #[test]
    fn test_agent_message_function() {
        let state = state(json!({"Local.Response": "Here is the analysis result"}));
        gives(
            &state,
            "=AgentMessage(Local.Response)",
            json!({"role": "assistant", "text": "Here is the analysis result"}),
        );
    }

    #[test]
    fn test_agent_message_with_empty_string() {
        let state = state(json!({"Local.Response": ""}));
        gives(
            &state,
            "=AgentMessage(Local.Response)",
            json!({"role": "assistant", "text": ""}),
        );
    }

    #[test]
    fn test_user_message_with_variable() {
        let state = state(
            json!({"Local.ServiceParameters": {"IssueDescription": "My computer won't boot"}}),
        );
        gives(
            &state,
            "=UserMessage(Local.ServiceParameters.IssueDescription)",
            json!({"role": "user", "text": "My computer won't boot"}),
        );
    }

    #[test]
    fn test_user_message_with_simple_variable() {
        let state = state(json!({"Local.Problem": "What is 2+2?"}));
        gives(
            &state,
            "=UserMessage(Local.Problem)",
            json!({"role": "user", "text": "What is 2+2?"}),
        );
    }

    #[test]
    fn test_message_text_with_list() {
        let messages =
            json!([{"role": "user", "text": "Hello"}, {"role": "assistant", "text": "Hi there!"}]);
        let state = state(json!({"Local.messages": messages}));
        gives(&state, "=MessageText(Local.messages)", "Hi there!");
    }

    #[test]
    fn test_message_text_empty_list() {
        let state = state(json!({"Local.messages": []}));
        gives(&state, "=MessageText(Local.messages)", "");
    }
}

mod test_power_fx_nested_variables {
    use serde_json::json;

    use crate::support::{gives, state};

    #[test]
    fn test_nested_local_variable() {
        let state =
            state(json!({"Local.ServiceParameters": {"IssueDescription": "Screen is black"}}));
        gives(
            &state,
            "=Local.ServiceParameters.IssueDescription",
            "Screen is black",
        );
    }

    #[test]
    fn test_nested_routing_parameters() {
        let state = state(json!({"Local.RoutingParameters": {"TeamName": "Windows Support"}}));
        gives(
            &state,
            "=Local.RoutingParameters.TeamName",
            "Windows Support",
        );
    }

    #[test]
    fn test_nested_ticket_parameters() {
        let state = state(json!({"Local.TicketParameters": {"TicketId": "TKT-12345"}}));
        gives(&state, "=Local.TicketParameters.TicketId", "TKT-12345");
    }
}

mod test_power_fx_undefined_variables {
    use agent_framework_declarative::Value;
    use serde_json::json;

    use crate::support::{gives, state};

    #[test]
    fn test_undefined_local_variable_returns_none() {
        let state = state(json!({}));
        gives(&state, "=Local.UndefinedVariable", Value::Blank);
    }

    #[test]
    fn test_undefined_nested_variable_returns_none() {
        let state = state(json!({}));
        gives(&state, "=Local.Something.Nested.Deep", Value::Blank);
    }
}

mod test_string_interpolation {
    use serde_json::json;

    use crate::support::state;

    #[test]
    fn test_interpolate_local_variable() {
        let state = state(json!({"Local.TicketParameters": {"TicketId": "TKT-999"}}));
        let text = state
            .interpolate("Created ticket #{Local.TicketParameters.TicketId}")
            .unwrap();
        assert_eq!(text, "Created ticket #TKT-999");
    }

    #[test]
    fn test_interpolate_routing_team() {
        let state = state(json!({"Local.RoutingParameters": {"TeamName": "Linux Support"}}));
        let text = state
            .interpolate("Routing to {Local.RoutingParameters.TeamName}")
            .unwrap();
        assert_eq!(text, "Routing to Linux Support");
    }
}

mod test_workflow_inputs_access {
    use agent_framework_declarative::{Record, WorkflowState};

    use crate::support::gives;

    #[test]
    fn test_inputs_name() {
        let inputs = Record::new().with("name", "Alice").with("age", 25);
        let state = WorkflowState::new(inputs).unwrap();
        gives(&state, "=Workflow.Inputs.name", "Alice");
        gives(&state, "=inputs.name", "Alice");
    }

    #[test]
    fn test_inputs_problem() {
        let inputs = Record::new().with("problem", "What is 5 * 6?");
        let state = WorkflowState::new(inputs).unwrap();
        gives(&state, "=Workflow.Inputs.problem", "What is 5 * 6?");
    }
}
