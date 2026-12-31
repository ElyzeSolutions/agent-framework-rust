mod test_parse_value_executor {
    use serde_json::{Value, json};

    use crate::support::flow::{Flow, run};

    /// What `ParseValue` makes of a variable.
    async fn parsed(raw: Value, kind: Option<&str>) -> Value {
        let ran = run(json!([
            {"kind": "SetValue", "path": "Local.rawValue", "value": raw},
            {
                "kind": "ParseValue",
                "variable": "Local.parsedValue",
                "value": "=Local.rawValue",
                "valueType": kind,
            },
        ]));
        ran.await.get("Local.parsedValue").clone()
    }

    #[tokio::test]
    async fn test_parse_value_string() {
        assert_eq!(
            parsed(json!("hello world"), Some("string")).await,
            "hello world"
        );
    }

    #[tokio::test]
    async fn test_parse_value_number() {
        assert_eq!(parsed(json!("123"), Some("number")).await, 123);
    }

    #[tokio::test]
    async fn test_parse_value_float() {
        assert_eq!(parsed(json!("2.75"), Some("number")).await, 2.75);
    }

    #[tokio::test]
    async fn test_parse_value_numeric_strings() {
        let cases = [
            ("1e3", "1000"),
            ("1E+3", "1000"),
            ("-2e-2", "-0.02"),
            (" 6e1 ", "60"),
            ("3.5e2", "350"),
            ("1208925819614629174706177", "1208925819614629174706177"),
            ("123", "123"),
            ("-123", "-123"),
            ("3.14", "3.14"),
            ("0", "0"),
            ("", "0"),
            ("not-a-number", "0"),
            ("1e", "0"),
            ("1e309", "0"),
            ("-1e309", "0"),
            ("inf", "0"),
            ("nan", "0"),
        ];
        for kind in ["number", "float", "decimal"] {
            for (raw, expected) in cases {
                let ran = run(json!([
                    {
                        "kind": "ParseValue",
                        "variable": "Local.parsedValue",
                        "value": raw,
                        "valueType": kind,
                    },
                    {"kind": "SendActivity", "activity": "=Local.parsedValue"},
                ]));
                assert_eq!(ran.await.outputs(), [expected], "{raw}");
            }
        }
    }

    #[tokio::test]
    async fn test_factory_parse_value_numeric_input() {
        let flow = Flow::of(json!([
            {
                "kind": "ParseValue",
                "variable": "Local.parsedValue",
                "value": "=Workflow.Inputs.raw",
                "valueType": "number",
            },
            {"kind": "SendActivity", "activity": "parsed={Local.parsedValue}"},
        ]));
        let cases = [
            ("1e3", "1000"),
            ("1E+3", "1000"),
            ("-2e-2", "-0.02"),
            (" 6e1 ", "60"),
            ("3.5e2", "350"),
            ("1208925819614629174706177", "1208925819614629174706177"),
            ("", "0"),
            ("not-a-number", "0"),
            ("1e309", "0"),
            ("-1e309", "0"),
        ];
        for (raw, expected) in cases {
            let ran = flow.run(json!({"raw": raw})).await;
            assert_eq!(ran.outputs(), [format!("parsed={expected}")]);
        }
    }

    #[tokio::test]
    async fn test_parse_value_boolean_true() {
        assert_eq!(parsed(json!("true"), Some("boolean")).await, true);
    }

    #[tokio::test]
    async fn test_parse_value_boolean_false() {
        assert_eq!(parsed(json!("no"), Some("boolean")).await, false);
    }

    #[tokio::test]
    async fn test_parse_value_object_from_json() {
        let expected = json!({"name": "Alice", "age": 30});
        assert_eq!(
            parsed(expected.to_string().into(), Some("object")).await,
            expected
        );
    }

    #[tokio::test]
    async fn test_parse_value_array_from_json() {
        let expected = json!(["a", "b", "c"]);
        assert_eq!(
            parsed(expected.to_string().into(), Some("array")).await,
            expected
        );
    }

    #[tokio::test]
    async fn test_parse_value_no_type_conversion() {
        let expected = json!({"status": "active"});
        assert_eq!(parsed(expected.clone(), None).await, expected);
    }
}
