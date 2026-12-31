mod test_count_rows {
    use serde_json::json;

    use crate::support::value;

    #[test]
    fn test_count_rows_list() {
        assert_eq!(value("CountRows(x)", json!({"x": [1, 2, 3]})), 3);
    }

    #[test]
    fn test_count_rows_empty() {
        assert_eq!(value("CountRows(x)", json!({"x": []})), 0);
    }

    #[test]
    fn test_count_rows_none() {
        assert_eq!(value("CountRows(x)", json!({"x": null})), 0);
    }
}

mod test_first_last {
    use serde_json::json;

    use crate::support::value;

    #[test]
    fn test_first_returns_first_item() {
        assert_eq!(value("First(x).Value", json!({"x": [1, 2, 3]})), 1);
    }

    #[test]
    fn test_last_returns_last_item() {
        assert_eq!(value("Last(x).Value", json!({"x": [1, 2, 3]})), 3);
    }

    #[test]
    fn test_first_empty_returns_none() {
        assert_eq!(value("First(x)", json!({"x": []})), json!(null));
    }

    #[test]
    fn test_last_empty_returns_none() {
        assert_eq!(value("Last(x)", json!({"x": []})), json!(null));
    }
}

mod test_first_last_edge_cases {
    use serde_json::json;

    use crate::support::value;

    #[test]
    fn test_first_none() {
        assert_eq!(value("First(x)", json!({"x": null})), json!(null));
    }

    #[test]
    fn test_last_none() {
        assert_eq!(value("Last(x)", json!({"x": null})), json!(null));
    }
}

mod test_search_table {
    use serde_json::json;

    use crate::support::value;

    #[test]
    fn test_search_finds_matching() {
        let items = json!({"items": [
            {"name": "Alice", "age": 30},
            {"name": "Bob", "age": 25},
            {"name": "Charlie", "age": 35},
        ]});
        let found = value("Search(items, \"Bob\", \"name\")", items);
        assert_eq!(found, json!([{"name": "Bob", "age": 25}]));
    }

    #[test]
    fn test_search_case_insensitive() {
        let items = json!({"items": [{"name": "Alice"}]});
        let found = value("Search(items, \"alice\", \"name\")", items);
        assert_eq!(found, json!([{"name": "Alice"}]));
    }

    #[test]
    fn test_search_partial_match() {
        let items = json!({"items": [{"name": "Alice Smith"}, {"name": "Bob Jones"}]});
        let found = value("Search(items, \"Smith\", \"name\")", items);
        assert_eq!(found, json!([{"name": "Alice Smith"}]));
    }
}

mod test_search_table_edge_cases {
    use serde_json::json;

    use crate::support::value;

    #[test]
    fn test_search_table_none() {
        let found = value("Search(items, \"value\", \"name\")", json!({"items": null}));
        assert_eq!(value("CountRows(x)", json!({"x": found})), 0);
    }

    #[test]
    fn test_search_table_no_matching_column() {
        let items = json!({"items": [{"other": "value"}]});
        assert_eq!(
            value("Search(items, \"value\", \"name\")", items),
            json!([])
        );
    }

    #[test]
    fn test_search_table_empty_value() {
        let items = json!({"items": [{"name": "Alice"}, {"name": "Bob"}]});
        let found = value("Search(items, \"\", \"name\")", items);
        assert_eq!(found, json!([{"name": "Alice"}, {"name": "Bob"}]));
    }

    #[test]
    fn test_search_table_zero_is_a_value_not_a_blank() {
        let items = json!({"items": [{"code": 0}, {"code": 10}, {"code": 2}]});
        let codes = |wanted| {
            value(
                &format!("Search(items, {wanted}, \"code\").code"),
                items.clone(),
            )
        };
        assert_eq!(codes("0"), json!([0, 10]));
        // Blank still means "match everything".
        assert_eq!(codes("Blank()"), json!([0, 10, 2]));
    }

    #[test]
    fn test_search_table_false_is_a_value_not_a_blank() {
        let items = json!({"items": [{"ok": true, "label": "yes"}, {"ok": false, "label": "no"}]});
        let found = value("Search(items, false, \"ok\").label", items);
        assert_eq!(found, json!(["no"]));
    }
}

mod test_for_all {
    use serde_json::json;

    use crate::support::value;

    #[test]
    fn test_for_all_with_list_of_dicts() {
        let items = json!([{"name": "Alice"}, {"name": "Bob"}]);
        let result = value("ForAll(items, ThisRecord)", json!({"items": items}));
        assert_eq!(result, items);
    }

    #[test]
    fn test_for_all_with_non_dict_items() {
        let result = value("ForAll(items, Value)", json!({"items": [1, 2, 3]}));
        assert_eq!(result, json!([1, 2, 3]));
    }

    #[test]
    fn test_for_all_with_none() {
        let result = value("CountRows(ForAll(items, 1))", json!({"items": null}));
        assert_eq!(result, 0);
    }

    #[test]
    fn test_for_all_empty_list() {
        assert_eq!(value("ForAll(items, 1)", json!({"items": []})), json!([]));
    }
}
