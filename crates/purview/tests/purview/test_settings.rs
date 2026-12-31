use agent_framework_purview::{PurviewAppLocation, PurviewLocationType, PurviewSettings};

mod test_purview_settings {
    use super::*;

    #[test]
    fn test_settings_defaults() {
        let settings = PurviewSettings::new("Test App");
        assert_eq!(settings.app_name, "Test App");
        assert_eq!(settings.graph_address, "https://graph.microsoft.com/v1.0/");
        assert_eq!(settings.tenant_id, None);
        assert_eq!(settings.app_location, None);
    }

    #[test]
    fn test_settings_with_custom_values() {
        let mut settings = PurviewSettings::new("Test App");
        settings.graph_address = "https://graph.microsoft-ppe.com".to_owned();
        settings.tenant_id = Some("test-tenant-id".to_owned());
        let location = PurviewAppLocation::new(PurviewLocationType::Application, "app-123");
        settings.app_location = Some(location);
        assert_eq!(settings.graph_address, "https://graph.microsoft-ppe.com");
        assert_eq!(settings.tenant_id.as_deref(), Some("test-tenant-id"));
        assert_eq!(settings.app_location.unwrap().location_value, "app-123");
    }

    #[test]
    fn test_get_scopes() {
        for (address, scope) in [
            (
                "https://graph.microsoft.com/v1.0/",
                "https://graph.microsoft.com/.default",
            ),
            (
                "https://graph.microsoft-ppe.com/v1.0/",
                "https://graph.microsoft-ppe.com/.default",
            ),
        ] {
            let mut settings = PurviewSettings::new("Test App");
            settings.graph_address = address.to_owned();
            assert_eq!(settings.token_scope(), scope);
        }
    }
}

mod test_purview_app_location {
    use super::*;

    #[test]
    fn test_get_policy_location() {
        for (kind, value, expected) in [
            (
                PurviewLocationType::Application,
                "app-123",
                "microsoft.graph.policyLocationApplication",
            ),
            (
                PurviewLocationType::Uri,
                "https://example.com",
                "microsoft.graph.policyLocationUrl",
            ),
            (
                PurviewLocationType::Domain,
                "example.com",
                "microsoft.graph.policyLocationDomain",
            ),
        ] {
            let location = PurviewAppLocation::new(kind, value).policy_location();
            let json = serde_json::to_value(location).unwrap();
            assert_eq!(json["@odata.type"], expected);
            assert_eq!(json["value"], value);
        }
    }
}

mod test_purview_location_type {
    use super::*;

    #[test]
    fn test_location_type_values() {
        let names = [
            PurviewLocationType::Application,
            PurviewLocationType::Uri,
            PurviewLocationType::Domain,
        ];
        let names = serde_json::to_value(names).unwrap();
        assert_eq!(names, serde_json::json!(["application", "uri", "domain"]));
    }
}
