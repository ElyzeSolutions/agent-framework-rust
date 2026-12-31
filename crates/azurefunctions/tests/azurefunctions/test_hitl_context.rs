use agent_framework_azurefunctions::{RoutePrefix, WorkflowLinks};
use agent_framework_core::Environment;

const HOST: &str = "WEBSITE_HOSTNAME";

fn links(workflow: &str, instance: &str) -> WorkflowLinks {
    WorkflowLinks::new(workflow, instance)
        .with_prefix(RoutePrefix::default())
        .with_environment(Environment::empty())
}

fn on_host(host: &str) -> String {
    let links = links("wf", "i").with_environment(Environment::empty().with(HOST, host));
    links.base_url().unwrap()
}

mod test_base_url {
    use super::*;

    #[test]
    fn test_explicit_override_wins() {
        let environment = Environment::empty().with(HOST, "ignored.azurewebsites.net");
        let links = links("wf", "i")
            .with_environment(environment)
            .with_base_url("https://contoso.example.com/");
        assert_eq!(links.base_url().unwrap(), "https://contoso.example.com");
    }

    #[test]
    fn test_website_hostname_gets_https() {
        assert_eq!(
            on_host("myapp.azurewebsites.net"),
            "https://myapp.azurewebsites.net"
        );
    }

    #[test]
    fn test_localhost_gets_http() {
        assert_eq!(on_host("localhost:7071"), "http://localhost:7071");
    }

    #[test]
    fn test_override_with_scheme_preserved() {
        let links = links("wf", "i").with_base_url("http://127.0.0.1:7071");
        assert_eq!(links.base_url().unwrap(), "http://127.0.0.1:7071");
    }

    #[test]
    fn test_raises_when_no_base_url_available() {
        let links = links("wf", "i");
        for error in [links.base_url(), links.respond("r"), links.status()] {
            assert!(error.unwrap_err().to_string().contains(HOST));
        }
    }
}

mod test_url_builders {
    use super::*;

    #[test]
    fn test_build_respond_url() {
        let links = links("content_moderation", "inst-1").with_base_url("https://app.example.com");
        assert_eq!(
            links.respond("req-9").unwrap(),
            "https://app.example.com/api/workflow/content_moderation/respond/inst-1/req-9"
        );
    }

    #[test]
    fn test_build_respond_url_accepts_qualified_id() {
        let links = links("wf", "inst-1").with_base_url("https://app.example.com");
        assert_eq!(
            links.respond("reviewer~0~req-9").unwrap(),
            "https://app.example.com/api/workflow/wf/respond/inst-1/reviewer~0~req-9"
        );
    }

    #[test]
    fn test_build_status_url() {
        let links = links("wf", "inst-1").with_base_url("https://app.example.com");
        assert_eq!(
            links.status().unwrap(),
            "https://app.example.com/api/workflow/wf/status/inst-1"
        );
    }
}

mod test_nested_prefix {
    use super::*;

    #[test]
    fn test_deep_prefix() {
        let links = links("wf", "root-inst")
            .with_path("outer~2~inner~1~")
            .with_base_url("https://app.example.com");
        assert_eq!(
            links.respond("rid").unwrap(),
            "https://app.example.com/api/workflow/wf/respond/root-inst/outer~2~inner~1~rid"
        );
    }
}

mod test_loopback {
    use super::*;

    #[test]
    fn test_is_loopback() {
        for (host, is_local) in [
            ("localhost", true),
            ("localhost:7071", true),
            ("127.0.0.1", true),
            ("127.0.0.1:7071", true),
            ("127.5.9.9", true),
            ("0.0.0.0", true),
            ("0.0.0.0:7071", true),
            ("::1", true),
            ("[::1]:7071", true),
            ("myapp.azurewebsites.net", false),
            ("contoso.example.com:443", false),
            // A name that only starts like an address of the machine.
            ("127.example.com", false),
        ] {
            assert_eq!(on_host(host).starts_with("http://"), is_local, "{host}");
        }
    }

    #[test]
    fn test_ipv6_loopback_base_url_gets_http() {
        assert_eq!(on_host("[::1]:7071"), "http://[::1]:7071");
    }
}
