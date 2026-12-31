use agent_framework_azurefunctions::{RoutePrefix, WorkflowLinks};
use agent_framework_core::Environment;
use agent_framework_durable::workflow::WorkflowPlace;
use agent_framework_testkit::in_time;
use agent_framework_workflows::{Context, Executor};
use serde_json::{Value, json};

use crate::stage::{inside, single, stage};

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

/// Gives the address for the answer to its question `req-9`, or `null` when no host runs it.
fn linking(id: &str) -> Executor {
    let run = |_: Value, ctx: Context<(), Value>| async move {
        let values = ctx.values()?;
        let link = values.get::<WorkflowPlace>().map(|place| {
            let links = WorkflowLinks::of(place)
                .with_prefix(RoutePrefix::default())
                .with_base_url("https://app.example.com");
            links.respond("req-9").unwrap()
        });
        ctx.output(json!(link));
        Ok(())
    };
    Executor::function(id, run).unwrap()
}

mod test_from_context {
    use super::*;

    #[tokio::test]
    async fn test_returns_context_when_metadata_present() {
        let host = stage(|| single("content_moderation", &linking("gate")));
        host.run_root("content_moderation", &json!("go")).await;
        let link = "https://app.example.com/api/workflow/content_moderation/respond/root/req-9";
        assert_eq!(host.outputs("root"), [link]);
    }

    /// Without a host there is no address.
    #[tokio::test]
    async fn test_returns_none_when_metadata_absent() {
        let workflow = single("content_moderation", &linking("gate"));
        let result = in_time(workflow.run(json!("go"))).await.unwrap();
        assert_eq!(result.outputs::<Value>(), [Value::Null]);
    }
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
        // The way to an inner run is no part of the id that a step gives: such an id could look like the question of another run.
        let links = links("wf", "inst-1")
            .with_path("reviewer~0~")
            .with_base_url("https://app.example.com");
        assert_eq!(
            links.respond("req-9").unwrap(),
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

    /// A step in an inner workflow asks through the outer one: a client knows only that one.
    #[tokio::test]
    async fn test_prefix_read_from_metadata() {
        let host = stage(|| {
            let inner = single("review", &linking("gate"));
            single("moderation_pipeline", &inside("review_sub", &inner))
        });
        host.run_root("moderation_pipeline", &json!("go")).await;
        let base = "https://app.example.com/api/workflow/moderation_pipeline";
        let link = format!("{base}/respond/root/review_sub~0~req-9");
        assert_eq!(host.outputs("root"), [link]);
    }

    #[test]
    fn test_absent_prefix_defaults_empty() {
        let links = links("wf", "inst-1").with_base_url("https://app.example.com");
        assert_eq!(
            links.respond("rid").unwrap(),
            "https://app.example.com/api/workflow/wf/respond/inst-1/rid"
        );
    }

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

/// An executor knows the id of its question when it asks.
mod test_pending_request_id {
    use super::*;
    use crate::stage::{Notes, Stage};

    async fn asking(times: usize) -> (Stage, Notes) {
        let notes = Notes::default();
        let kept = notes.clone();
        let host = stage(move || {
            let notes = kept.clone();
            let ask = move |_: Value, ctx: Context| {
                for _ in 0..times {
                    notes.add(ctx.ask::<Value, bool>(json!("approve?")));
                }
                async { Ok(()) }
            };
            single("wf", &Executor::function("gate", ask).unwrap())
        });
        host.run_root("wf", &json!("go")).await;
        (host, notes)
    }

    #[tokio::test]
    async fn test_returns_latest_request_id() {
        let (host, notes) = asking(2).await;
        assert_eq!(host.questions("wf").await, notes.all());
        assert_eq!(notes.all().len(), 2);
    }

    #[tokio::test]
    async fn test_returns_single_request_id() {
        let (host, notes) = asking(1).await;
        assert_eq!(host.questions("wf").await, notes.all());
        assert_eq!(notes.all().len(), 1);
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
