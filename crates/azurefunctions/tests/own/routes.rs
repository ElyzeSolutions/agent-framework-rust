use agent_framework_azurefunctions::{RoutePrefix, WorkflowRoutes, split_request_url};

#[test]
fn a_name_with_other_signs_stays_one_part_of_the_address() {
    let routes = WorkflowRoutes::new("https://h/", &RoutePrefix::default(), "my flow");

    assert_eq!(
        routes.respond("a/b?c#d%", "step~0~{x}"),
        "https://h/api/workflow/my%20flow/respond/a%2Fb%3Fc%23d%25/step~0~%7Bx%7D"
    );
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
