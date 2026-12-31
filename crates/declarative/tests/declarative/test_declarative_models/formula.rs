//! Texts of a definition that begin with `=`.

mod test_try_powerfx_eval {
    use agent_framework_declarative::{AllowedValues, Binding, Formula, Record, Value};
    use serde_json::json;

    /// The value of a text field of a definition.
    fn field(text: &str, allowed: &AllowedValues) -> String {
        let value = json!({"input": text}).into();
        let binding = Binding::from_value(&value, allowed).unwrap();
        binding.input.unwrap()
    }

    fn plain(text: &str) -> String {
        field(text, &AllowedValues::none())
    }

    /// The value of a formula itself, with its type.
    fn value(text: &str) -> Value {
        let formula = Formula::of(text).unwrap().unwrap();
        formula.evaluate(&Record::new()).unwrap()
    }

    #[test]
    fn test_no_evaluation_without_equals_prefix() {
        for text in ["hello", "test value", "123"] {
            assert_eq!(plain(text), text);
        }
    }

    #[test]
    fn test_none_value_returns_none() {
        let value = json!({"input": null}).into();
        let binding = Binding::from_value(&value, &AllowedValues::none()).unwrap();
        assert_eq!(binding.input, None);
    }

    #[test]
    fn test_empty_string_returns_empty() {
        assert_eq!(plain(""), "");
    }

    #[test]
    fn test_simple_powerfx_expressions() {
        assert_eq!(value("=1 + 2"), json!(3).into());
        assert_eq!(value("=10 * 5"), json!(50).into());
        assert_eq!(plain("=\"hello\""), "hello");
        assert_eq!(plain("=\"test value\""), "test value");
    }

    #[test]
    fn test_env_variable_access() {
        let allowed = AllowedValues::none()
            .with("TEST_VAR", "test_value")
            .with("API_KEY", "secret123")
            .with("PORT", "8080");
        assert_eq!(field("=Env.TEST_VAR", &allowed), "test_value");
        assert_eq!(field("=Env.API_KEY", &allowed), "secret123");
        assert_eq!(field("=Env.PORT", &allowed), "8080");
    }

    #[test]
    fn test_env_variable_with_string_concatenation() {
        let allowed = AllowedValues::none()
            .with("BASE_URL", "https://api.example.com")
            .with("API_VERSION", "v1");
        let found = field("=Env.BASE_URL & \"/\" & Env.API_VERSION", &allowed);
        assert_eq!(found, "https://api.example.com/v1");
        assert_eq!(
            field("=\"API Key: \" & Env.API_VERSION", &allowed),
            "API Key: v1"
        );
    }

    #[test]
    fn test_string_comparison_operators() {
        let allowed = AllowedValues::none().with("ENV_MODE", "production");
        for (formula, expected) in [
            ("=Env.ENV_MODE = \"production\"", "true"),
            ("=Env.ENV_MODE = \"development\"", "false"),
            ("=Env.ENV_MODE <> \"development\"", "true"),
            ("=Env.ENV_MODE <> \"production\"", "false"),
        ] {
            assert_eq!(field(formula, &allowed), expected, "{formula}");
        }
    }

    #[test]
    fn test_string_in_operator() {
        for (formula, expected) in [
            ("=\"the\" in \"The keyboard and the monitor\"", true),
            ("=\"THE\" in \"The keyboard and the monitor\"", true),
            ("=\"xyz\" in \"The keyboard and the monitor\"", false),
        ] {
            assert_eq!(value(formula), Value::Boolean(expected), "{formula}");
        }
    }

    #[test]
    fn test_string_exactin_operator() {
        let all = "To display windows in the Windows operating system";
        for (part, expected) in [("Windows", true), ("windows", true), ("WINDOWS", false)] {
            let formula = format!("=\"{part}\" exactin \"{all}\"");
            assert_eq!(value(&formula), Value::Boolean(expected), "{formula}");
        }
    }

    #[test]
    fn test_logical_operators_with_strings() {
        for (formula, expected) in [
            ("=\"a\" = \"a\" And \"b\" = \"b\"", true),
            ("=\"a\" = \"a\" And \"b\" = \"c\"", false),
            ("=\"a\" = \"a\" && \"b\" = \"b\"", true),
            ("=\"a\" = \"b\" Or \"c\" = \"c\"", true),
            ("=\"a\" = \"b\" Or \"c\" = \"d\"", false),
            ("=\"a\" = \"b\" || \"c\" = \"c\"", true),
            ("=Not(\"a\" = \"b\")", true),
            ("=Not(\"a\" = \"a\")", false),
            ("=!(\"a\" = \"b\")", true),
        ] {
            assert_eq!(value(formula), Value::Boolean(expected), "{formula}");
        }
    }

    #[test]
    fn test_parentheses_for_precedence() {
        assert_eq!(value("=(1 + 2) * 3"), json!(9).into());
        assert_eq!(value("=1 + 2 * 3"), json!(7).into());
        let logic = value("=(\"a\" = \"a\" Or \"b\" = \"c\") And \"d\" = \"d\"");
        assert_eq!(logic, Value::Boolean(true));
    }

    #[test]
    fn test_env_with_special_characters() {
        let allowed = AllowedValues::none()
            .with("URL_WITH_QUERY", "https://example.com?param=value")
            .with("PATH_WITH_SPACES", "C:\\Program Files\\App");
        assert_eq!(
            field("=Env.URL_WITH_QUERY", &allowed),
            "https://example.com?param=value"
        );
        assert_eq!(
            field("=Env.PATH_WITH_SPACES", &allowed),
            "C:\\Program Files\\App"
        );
    }

    #[test]
    fn test_safe_mode_blocks_env_access() {
        assert_eq!(plain("=Env.SECRET_VAR"), "=Env.SECRET_VAR");
        // `PATH` is in the environment of each process. A definition still does not see it.
        assert_eq!(plain("=Env.PATH"), "=Env.PATH");
    }

    #[test]
    fn test_safe_mode_context_isolation() {
        let allowed = AllowedValues::none().with("TEST_VAR", "test_value");
        assert_eq!(plain("=Env.TEST_VAR"), "=Env.TEST_VAR");
        assert_eq!(field("=Env.TEST_VAR", &allowed), "test_value");
        assert_eq!(plain("=Env.TEST_VAR"), "=Env.TEST_VAR");
    }
}
