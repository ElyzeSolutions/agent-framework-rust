mod test_find {
    use serde_json::json;

    use crate::support::value;

    #[test]
    fn test_find_substring() {
        assert_eq!(value("Find(\"world\", \"Hello world\")", json!({})), 7);
    }

    #[test]
    fn test_find_not_found() {
        let found = value("Find(\"xyz\", \"Hello world\")", json!({}));
        assert_eq!(found, json!(null));
    }

    #[test]
    fn test_find_at_start() {
        assert_eq!(value("Find(\"Hello\", \"Hello world\")", json!({})), 1);
    }
}

mod test_find_edge_cases {
    use serde_json::json;

    use crate::support::value;

    #[test]
    fn test_find_none_text() {
        assert_eq!(value("Find(\"sub\", x)", json!({})), json!(null));
    }
}

mod test_upper_lower {
    use serde_json::json;

    use crate::support::value;

    #[test]
    fn test_upper() {
        assert_eq!(value("Upper(\"hello\")", json!({})), "HELLO");
    }

    #[test]
    fn test_lower() {
        assert_eq!(value("Lower(\"HELLO\")", json!({})), "hello");
    }

    #[test]
    fn test_upper_none() {
        assert_eq!(value("Upper(x)", json!({})), "");
    }
}

mod test_lower_edge_cases {
    use serde_json::json;

    use crate::support::value;

    #[test]
    fn test_lower_none() {
        assert_eq!(value("Lower(x)", json!({})), "");
    }
}

mod test_concat_text {
    use serde_json::json;

    use crate::support::value;

    #[test]
    fn test_concat_simple_list() {
        let items = json!({"items": ["a", "b", "c"]});
        assert_eq!(value("Concat(items, Value, \", \")", items), "a, b, c");
    }

    #[test]
    fn test_concat_with_field() {
        let items = json!({"items": [{"name": "Alice"}, {"name": "Bob"}]});
        assert_eq!(value("Concat(items, name, \", \")", items), "Alice, Bob");
    }
}

mod test_concat_text_edge_cases {
    use serde_json::json;

    use crate::support::value;

    #[test]
    fn test_concat_text_none() {
        assert_eq!(value("Concat(items, Value)", json!({"items": null})), "");
    }

    #[test]
    fn test_concat_text_non_list() {
        assert_eq!(value("Concat(\"single value\")", json!({})), "single value");
    }

    #[test]
    fn test_concat_text_with_none_values() {
        let items = json!({"items": [{"name": "Alice"}, {"name": null}, {"name": "Bob"}]});
        assert_eq!(value("Concat(items, name, \", \")", items), "Alice, , Bob");
    }
}

mod test_concat_strings {
    use serde_json::json;

    use crate::support::value;

    #[test]
    fn test_concat_strings_basic() {
        let text = value("Concat(\"Hello\", \" \", \"World\")", json!({}));
        assert_eq!(text, "Hello World");
    }

    #[test]
    fn test_concat_strings_with_none() {
        let text = value("Concat(\"Hello\", Blank(), \"World\")", json!({}));
        assert_eq!(text, "HelloWorld");
    }
}
