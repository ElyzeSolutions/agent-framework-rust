use agent_framework_hosting_openai::Page;

fn read(order: &str) -> Result<Page, String> {
    let query = [("order".to_owned(), order.to_owned())];
    Page::read(&query).map_err(|error| error.to_json().to_string())
}

#[test]
fn sort_order_json_round_trips_canonical_wire_value() {
    for (order, newest_first) in [("asc", false), ("desc", true), ("ASC", false)] {
        assert_eq!(read(order).unwrap().newest_first, newest_first);
    }
}

#[test]
fn sort_order_json_read_rejects_invalid_value() {
    for order in ["sideways", "0", "ascending"] {
        let error = read(order).unwrap_err();
        assert!(error.contains("`order` must be 'asc' or 'desc'"), "{error}");
    }
}

#[test]
fn is_ascending_ascending_returns_true() {
    assert!(!Page::oldest_first(None).newest_first);
}

#[test]
fn is_ascending_descending_returns_false() {
    assert!(Page::default().newest_first);
}
