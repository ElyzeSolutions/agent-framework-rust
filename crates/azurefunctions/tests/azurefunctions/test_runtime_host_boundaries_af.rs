use std::sync::Arc;
use std::time::Duration;

use agent_framework_azurefunctions::AppSettings;

use crate::host::{Echo, app_with};

/// The type of the setting refuses the other values of the Python test.
#[test]
fn test_app_constructor_delivery_window_matrix_matches_configuration() {
    for (seconds, is_valid) in [(17, true), (0, false)] {
        let window = Duration::from_secs(seconds);
        let settings = AppSettings {
            configure: Some(Arc::new(move |agent| agent.with_delivery_window(window))),
            ..AppSettings::default()
        };

        let added = app_with(settings, []).add_agent(Echo::named("assistant"));

        assert_eq!(added.is_ok(), is_valid, "{seconds}");
        if let Err(error) = added {
            assert!(error.to_string().contains("positive integer"), "{error}");
        }
    }
}
