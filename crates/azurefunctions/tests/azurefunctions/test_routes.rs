mod test_route_prefix {
    use std::fs;

    use agent_framework_azurefunctions::RoutePrefix;
    use tempfile::TempDir;

    fn prefix_of(host_json: Option<&str>) -> String {
        let folder = TempDir::new().unwrap();
        if let Some(text) = host_json {
            fs::write(folder.path().join("host.json"), text).unwrap();
        }
        RoutePrefix::in_folder(folder.path()).as_str().to_owned()
    }

    #[test]
    fn test_defaults_to_api_without_host_json() {
        assert_eq!(prefix_of(None), "api");
    }

    #[test]
    fn test_defaults_to_api_when_prefix_absent() {
        let text = r#"{"version": "2.0", "extensions": {"http": {}}}"#;
        assert_eq!(prefix_of(Some(text)), "api");
    }

    #[test]
    fn test_reads_custom_prefix() {
        let text = r#"{"extensions": {"http": {"routePrefix": "gateway"}}}"#;
        assert_eq!(prefix_of(Some(text)), "gateway");
    }

    #[test]
    fn test_reads_empty_prefix() {
        let text = r#"{"extensions": {"http": {"routePrefix": ""}}}"#;
        assert_eq!(prefix_of(Some(text)), "");
    }

    #[test]
    fn test_strips_surrounding_slashes() {
        let text = r#"{"extensions": {"http": {"routePrefix": "/custom/"}}}"#;
        assert_eq!(prefix_of(Some(text)), "custom");
    }

    #[test]
    fn test_defaults_to_api_on_malformed_json() {
        assert_eq!(prefix_of(Some("{ not json")), "api");
    }

    /// The value that somebody read stays the same, also when the file changes.
    #[test]
    fn test_caches_first_read() {
        let folder = TempDir::new().unwrap();
        let write = |prefix: &str| {
            let text = format!(r#"{{"extensions": {{"http": {{"routePrefix": "{prefix}"}}}}}}"#);
            fs::write(folder.path().join("host.json"), text).unwrap();
        };
        write("one");
        let prefix = RoutePrefix::in_folder(folder.path());
        write("two");
        assert_eq!(prefix.as_str(), "one");
    }
}

mod test_url_builders {
    use agent_framework_azurefunctions::{RoutePrefix, WorkflowRoutes};

    fn routes(prefix: &str) -> WorkflowRoutes {
        WorkflowRoutes::new("https://h", &RoutePrefix::new(prefix), "wf")
    }

    #[test]
    fn test_respond_url_default_prefix() {
        assert_eq!(
            routes("api").respond("i", "r"),
            "https://h/api/workflow/wf/respond/i/r"
        );
    }

    #[test]
    fn test_respond_url_custom_prefix() {
        assert_eq!(
            routes("gw").respond("i", "r"),
            "https://h/gw/workflow/wf/respond/i/r"
        );
    }

    #[test]
    fn test_respond_url_empty_prefix() {
        assert_eq!(
            routes("").respond("i", "r"),
            "https://h/workflow/wf/respond/i/r"
        );
    }

    #[test]
    fn test_respond_url_template_placeholder() {
        assert_eq!(
            routes("api").respond_template("i"),
            "https://h/api/workflow/wf/respond/i/{requestId}"
        );
    }

    #[test]
    fn test_status_url_custom_prefix() {
        assert_eq!(
            routes("gw").status("i"),
            "https://h/gw/workflow/wf/status/i"
        );
    }

    #[test]
    fn test_status_url_empty_prefix() {
        assert_eq!(routes("").status("i"), "https://h/workflow/wf/status/i");
    }
}

mod test_split_request_url {
    use agent_framework_azurefunctions::split_request_url;

    #[track_caller]
    fn check(url: &str, server: &str, prefix: &str) {
        let (found, found_prefix) = split_request_url(url);
        assert_eq!((found.as_str(), found_prefix.as_str()), (server, prefix));
    }

    #[test]
    fn test_default_prefix() {
        check(
            "https://h:7071/api/workflow/wf/run",
            "https://h:7071",
            "api",
        );
    }

    #[test]
    fn test_custom_prefix() {
        check("https://h/gw/workflow/wf/status/i", "https://h", "gw");
    }

    #[test]
    fn test_empty_prefix() {
        check("https://h/workflow/wf/run", "https://h", "");
    }

    #[test]
    fn test_multi_segment_prefix() {
        check("https://h/a/b/workflow/wf/run", "https://h", "a/b");
    }

    #[test]
    fn test_no_workflow_segment() {
        check("https://h/api/health", "https://h", "");
    }

    #[test]
    fn test_non_absolute_falls_back() {
        check("/api/workflow/wf/run", "/api/workflow/wf/run", "");
    }
}
