use agent_framework_azurefunctions::{RoutePrefix, WorkflowRoutes, split_request_url};

#[test]
fn a_name_with_other_signs_stays_one_part_of_the_address() {
    let routes = WorkflowRoutes::new("https://h/", &RoutePrefix::default(), "my flow");

    assert_eq!(
        routes.respond("a/b?c#d%", "step~0~{x}"),
        "https://h/api/workflow/my%20flow/respond/a%2Fb%3Fc%23d%25/step~0~%7Bx%7D"
    );
}

/// The prefix of the app can have the same words as the route.
#[test]
fn a_prefix_with_the_word_workflow_stays_in_the_address() {
    for (prefix, name, rest) in [
        ("gateway/workflow/v1", "orders", "run"),
        ("gateway/workflow/v1", "orders", "status/order-7"),
        ("gateway/workflow/v1", "orders", "respond/order-7/approval"),
        ("workflow", "orders", "run/"),
        ("api", "workflow", "run"),
        ("api", "Workflow", "status/workflow"),
        ("api", "workflow", "status/run"),
        ("api", "orders", "respond/workflow/run"),
        ("api", "respond", "status/run"),
        ("workflow/status", "my flow", "status/a%2Fworkflow%2Fb"),
        ("", "workflow", "run"),
    ] {
        let start = RoutePrefix::new(prefix);
        let slash = if prefix.is_empty() { "" } else { "/" };
        let part = name.replace(' ', "%20");
        let url = format!("https://h{slash}{prefix}/workflow/{part}/{rest}?code=SECRET");
        let routes = WorkflowRoutes::of_request(&url, name);
        assert_eq!(
            routes,
            WorkflowRoutes::new("https://h", &start, name),
            "{url}"
        );
    }

    let url = "https://h/gateway/workflow/v1/workflow/orders/run";
    let (_, prefix) = split_request_url(url);
    assert_eq!(prefix.as_str(), "gateway/workflow/v1");
}

/// The host finds a route without a look at the case, and a program can have a route of its own.
#[test]
fn an_address_in_another_form_has_its_prefix_too() {
    for url in [
        "https://h/gw/Workflow/ORDERS/Run",
        "https://h/gw/workflow/orders/my/own/route",
    ] {
        let routes = WorkflowRoutes::of_request(url, "orders");
        assert_eq!(routes.status("i"), "https://h/gw/workflow/orders/status/i");
    }
}

#[test]
fn the_key_of_the_function_is_in_no_address() {
    let url = "https://name:word@h/api/workflow/wf/run?code=SECRET";
    let routes = WorkflowRoutes::of_request(url, "wf");
    assert_eq!(routes.status("i"), "https://h/api/workflow/wf/status/i");

    let (server, _) = split_request_url("/api/workflow/wf/run?code=SECRET");
    assert_eq!(server, "/api/workflow/wf/run");
}

#[test]
fn a_mark_of_an_editor_before_host_json_does_not_matter() {
    let folder = tempfile::TempDir::new().unwrap();
    let text = "\u{feff}{\"extensions\": {\"http\": {\"routePrefix\": \"gw\"}}}";
    std::fs::write(folder.path().join("host.json"), text).unwrap();

    assert_eq!(RoutePrefix::in_folder(folder.path()).as_str(), "gw");
}
