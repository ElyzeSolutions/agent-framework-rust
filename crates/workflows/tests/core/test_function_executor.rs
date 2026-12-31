#![expect(
    clippy::module_inception,
    reason = "the Python class has the name of its file"
)]

mod test_function_executor {
    use std::collections::BTreeMap;

    use agent_framework_workflows::{
        Any, Context, DataType, Executor, WorkflowBuilder, WorkflowData,
    };
    use serde_json::Value;

    use crate::helpers::{number_executor, text_executor};

    const NONE: [DataType; 0] = [];

    fn text() -> DataType {
        String::data_type()
    }

    #[test]
    fn test_function_executor_basic() {
        let one = text_executor("process_string");
        assert_eq!(one.input_types(), [text()]);
        assert_eq!(one.output_types(), [text()]);
    }

    #[test]
    fn test_executor_decorator() {
        let one = number_executor("test_executor");
        assert_eq!(one.id(), "test_executor");
        assert_eq!(one.kind(), "FunctionExecutor");
        assert_eq!(one.input_types(), [i64::data_type()]);
        assert_eq!(one.output_types(), [i64::data_type()]);
    }

    #[test]
    fn test_union_output_types() {
        let sends = Executor::function(
            "sends",
            |text: String, ctx: Context<(String, i64)>| async move {
                match text.parse::<i64>() {
                    Ok(number) => ctx.send(number),
                    Err(_) => ctx.send(text.to_uppercase()),
                }
                Ok(())
            },
        );
        let sends = sends.unwrap();
        assert_eq!(sends.output_types(), [text(), i64::data_type()]);
        assert_eq!(sends.workflow_output_types(), NONE);
        let yields = Executor::function(
            "yields",
            |text: String, ctx: Context<(), (String, i64, bool)>| async move {
                match (text.parse::<i64>(), text.parse::<bool>()) {
                    (Ok(number), _) => ctx.output(number),
                    (_, Ok(truth)) => ctx.output(truth),
                    _ => ctx.output(text.to_uppercase()),
                }
                Ok(())
            },
        );
        let yields = yields.unwrap();
        assert_eq!(yields.output_types(), NONE);
        let types = [text(), i64::data_type(), bool::data_type()];
        assert_eq!(yields.workflow_output_types(), types);
    }

    #[test]
    fn test_none_output_type() {
        let one = Executor::function("none", |_: Value, _: Context| async { Ok(()) }).unwrap();
        assert_eq!(one.output_types(), NONE);
        assert_eq!(one.workflow_output_types(), NONE);
    }

    #[test]
    fn test_any_output_type() {
        let one = Executor::function("one", |text: String, ctx: Context<Any>| async move {
            ctx.send(text);
            Ok(())
        });
        let one = one.unwrap();
        assert_eq!(one.output_types(), [DataType::Any]);
        assert_eq!(one.workflow_output_types(), NONE);
        let both = Executor::function("both", |text: String, ctx: Context<Any, Any>| async move {
            ctx.send(text);
            ctx.output(1_i64);
            Ok(())
        });
        let both = both.unwrap();
        assert_eq!(both.output_types(), [DataType::Any]);
        assert_eq!(both.workflow_output_types(), [DataType::Any]);
    }

    #[tokio::test]
    async fn test_execution_in_workflow() {
        let upper = text_executor("upper");
        let reverse = |text: String, ctx: Context<Any, String>| async move {
            ctx.output(text.chars().rev().collect::<String>());
            Ok(())
        };
        let reverse = Executor::function("reverse", reverse).unwrap();
        let build = WorkflowBuilder::new(&upper).edge(&upper, &reverse);
        let run = build.build().unwrap().run("hello world".to_owned());
        assert_eq!(run.await.unwrap().outputs::<String>(), ["DLROW OLLEH"]);
    }

    #[test]
    fn test_can_handle_method() {
        let one = text_executor("string_processor");
        assert!(one.can_take(&"hello".to_owned().into_value()));
        assert!(!one.can_take(&123_i64.into_value()));
        assert!(!one.can_take(&Vec::<String>::new().into_value()));
    }

    #[test]
    fn test_duplicate_handler_registration() {
        let build = Executor::builder("twice")
            .on(|_: String, _: Context| async { Ok(()) })
            .on(|_: String, _: Context| async { Ok(()) });
        let error = build.build().unwrap_err();
        assert!(
            error
                .message()
                .contains("Duplicate handler for type string")
        );
    }

    #[test]
    fn test_complex_type_annotations() {
        let lengths = Executor::function(
            "lengths",
            |items: Vec<String>, ctx: Context<BTreeMap<String, usize>>| async move {
                ctx.send(
                    items
                        .into_iter()
                        .map(|one| (one.clone(), one.len()))
                        .collect(),
                );
                Ok(())
            },
        );
        let lengths = lengths.unwrap();
        assert_eq!(lengths.input_types(), [DataType::list(text())]);
        let map = DataType::Map(Box::new(DataType::named("integer")));
        assert_eq!(lengths.output_types(), [map]);
    }
}
