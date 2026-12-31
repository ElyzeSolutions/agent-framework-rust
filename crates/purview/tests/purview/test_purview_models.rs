use agent_framework_purview::model::{
    Activity, ActivityMetadata, AppMetadata, ContentEntry, ContentToProcess, DeviceMetadata,
    OperatingSystem, PolicyLocation, ProcessContentRequest, ProcessContentResponse,
    ProtectedAppMetadata, ProtectionScopeActivities as Activities, ProtectionScopesRequest,
    ProtectionScopesResponse, PurviewContent,
};
use serde_json::{Value, json};

pub fn content(text: &str) -> ContentToProcess {
    let app = |name: &str| AppMetadata {
        name: name.to_owned(),
        version: "1.0".to_owned(),
    };
    let AppMetadata { name, version } = app("Protected");
    ContentToProcess {
        content_entries: vec![ContentEntry::conversation(
            "msg-1",
            PurviewContent::text(text),
            "Test",
        )],
        activity_metadata: ActivityMetadata {
            activity: Activity::UPLOAD_TEXT,
        },
        device_metadata: DeviceMetadata {
            ip_address: None,
            operating_system_specifications: Some(OperatingSystem {
                platform: "Windows".to_owned(),
                version: "10".to_owned(),
            }),
        },
        integrated_app_metadata: app("App"),
        protected_app_metadata: ProtectedAppMetadata {
            name,
            version,
            application_location: PolicyLocation::new(PolicyLocation::APPLICATION, "app-id"),
        },
    }
}

mod test_flag_operations {
    use super::*;

    #[test]
    fn test_protection_scope_activities_flag_combination() {
        let combined = Activities::UPLOAD_TEXT | Activities::UPLOAD_FILE;
        assert_eq!(combined.bits(), 3);
        assert!(combined.contains(Activities::UPLOAD_TEXT));
        assert!(combined.contains(Activities::UPLOAD_FILE));
    }

    #[test]
    fn test_deserialize_flag_with_string() {
        let both = Activities::from_names("uploadText,uploadFile");
        assert_eq!(both, Activities::UPLOAD_TEXT | Activities::UPLOAD_FILE);
    }

    #[test]
    fn test_deserialize_flag_with_none() {
        let nothing: Option<Activities> = serde_json::from_value(Value::Null).unwrap();
        assert_eq!(nothing, None);
    }

    #[test]
    fn test_serialize_flag_with_none() {
        let request = ProtectionScopesRequest::new("user", "tenant");
        let json = serde_json::to_value(request).unwrap();
        assert_eq!(json.get("activities"), None);
    }

    #[test]
    fn test_serialize_flag_with_values() {
        let both = Activities::UPLOAD_FILE | Activities::UPLOAD_TEXT;
        assert_eq!(serde_json::to_value(both).unwrap(), "uploadText,uploadFile");
    }
}

mod test_complex_models {
    use super::*;

    #[test]
    fn test_content_to_process_with_nested_structures() {
        let content = content("Test");
        assert_eq!(content.content_entries.len(), 1);
        assert_eq!(content.activity_metadata.activity, Activity::UPLOAD_TEXT);
        let system = content.device_metadata.operating_system_specifications;
        assert_eq!(system.unwrap().platform, "Windows");
        assert_eq!(content.integrated_app_metadata.name, "App");
        assert_eq!(content.protected_app_metadata.name, "Protected");
    }
}

mod test_request_response_serialization {
    use super::*;

    #[test]
    fn test_protection_scopes_request_serialization() {
        let mut request = ProtectionScopesRequest::new("user-123", "tenant-456");
        request.activities = Some(Activities::UPLOAD_TEXT | Activities::UPLOAD_FILE);
        request.locations = vec![PolicyLocation::new(PolicyLocation::APPLICATION, "app-id")];
        let expected = json!({
            "user_id": "user-123",
            "tenant_id": "tenant-456",
            "activities": "uploadText,uploadFile",
            "locations": [{"@odata.type": PolicyLocation::APPLICATION, "value": "app-id"}],
        });
        assert_eq!(serde_json::to_value(request).unwrap(), expected);
    }
}

mod test_model_deserialization {
    use super::*;

    #[test]
    fn test_protection_scopes_response_deserialization() {
        let response: ProtectionScopesResponse = serde_json::from_value(json!({
            "scopeIdentifier": "scope-123",
            "value": [{
                "activities": "uploadText,downloadText",
                "locations": [{"@odata.type": "location.type", "value": "/path"}],
                "policyActions": [{"action": "warn", "restrictionAction": "blockAccess"}],
                "executionMode": "evaluateInline",
            }],
        }))
        .unwrap();
        assert_eq!(response.scope_identifier.as_deref(), Some("scope-123"));
        assert_eq!(response.scopes.len(), 1);
        let scope = &response.scopes[0];
        assert_eq!(
            scope.execution_mode.as_ref().unwrap().as_str(),
            "evaluateInline"
        );
        assert_eq!(
            scope.activities,
            Activities::UPLOAD_TEXT | Activities::DOWNLOAD_TEXT
        );
    }

    #[test]
    fn test_process_content_response_deserialization() {
        let response: ProcessContentResponse = serde_json::from_value(json!({
            "id": "response-123",
            "protectionScopeState": "blocked",
            "policyActions": [{"action": "block", "restrictionAction": "blockAccess"}],
        }))
        .unwrap();
        assert_eq!(response.id.as_deref(), Some("response-123"));
        assert_eq!(response.protection_scope_state.unwrap().as_str(), "blocked");
        assert_eq!(response.policy_actions.len(), 1);
    }

    #[test]
    fn test_content_serialization_uses_aliases() {
        let json = serde_json::to_value(content("Test")).unwrap();
        let expected = json!({
            "contentEntries": [{
                "@odata.type": "microsoft.graph.processConversationMetadata",
                "identifier": "msg-1",
                "name": "Test",
                "isTruncated": false,
                "content": {"@odata.type": "microsoft.graph.textContent", "data": "Test"},
            }],
            "activityMetadata": {"activity": "uploadText"},
            "deviceMetadata": {"operatingSystemSpecifications": {
                "operatingSystemPlatform": "Windows",
                "operatingSystemVersion": "10",
            }},
            "integratedAppMetadata": {"name": "App", "version": "1.0"},
            "protectedAppMetadata": {
                "name": "Protected",
                "version": "1.0",
                "applicationLocation": {
                    "@odata.type": "microsoft.graph.policyLocationApplication",
                    "value": "app-id",
                },
            },
        });
        assert_eq!(json, expected);
    }

    #[test]
    fn test_process_content_request_excludes_private_fields() {
        let mut request = ProcessContentRequest::new(content("Test"), "user-123", "tenant-456");
        request.correlation_id = "corr-789".to_owned();
        let json = serde_json::to_value(request).unwrap();
        let mut names: Vec<_> = json.as_object().unwrap().keys().collect();
        names.sort_unstable();
        assert_eq!(names, ["contentToProcess", "tenant_id", "user_id"]);
    }
}
