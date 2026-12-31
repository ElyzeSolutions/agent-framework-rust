use agent_framework_copilotstudio::{
    AgentType, ConnectionSettings, CopilotStudioAgent, PowerPlatformCloud,
};
use agent_framework_core::Environment;
use agent_framework_core::types::ErrorKind;

const ENVIRONMENT: &str = "A47151CF-4F34-488F-B377-EBE84E17B478";

fn place(cloud: PowerPlatformCloud) -> ConnectionSettings {
    ConnectionSettings {
        environment_id: ENVIRONMENT.into(),
        agent_identifier: "contoso_guide".into(),
        cloud,
        ..ConnectionSettings::default()
    }
}

fn direct(address: &str) -> ConnectionSettings {
    ConnectionSettings {
        direct_connect_url: Some(address.into()),
        ..ConnectionSettings::default()
    }
}

#[test]
fn the_environment_is_a_part_of_the_host() {
    let paths = "copilotstudio/dataverse-backed/authenticated/bots/contoso_guide";
    for (cloud, host) in [
        (
            PowerPlatformCloud::Prod,
            "a47151cf4f34488fb377ebe84e17b4.78.environment.api.powerplatform.com",
        ),
        (
            PowerPlatformCloud::FirstRelease,
            "a47151cf4f34488fb377ebe84e17b4.78.environment.api.powerplatform.com",
        ),
        (
            PowerPlatformCloud::Gov,
            "a47151cf4f34488fb377ebe84e17b47.8.environment.api.gov.powerplatform.microsoft.us",
        ),
        (
            PowerPlatformCloud::Other("https://api.example/".into()),
            "a47151cf4f34488fb377ebe84e17b47.8.environment.api.example",
        ),
        (
            PowerPlatformCloud::Other("api.example:8443".into()),
            "a47151cf4f34488fb377ebe84e17b47.8.environment.api.example:8443",
        ),
    ] {
        assert_eq!(
            place(cloud).address().unwrap(),
            format!("https://{host}/{paths}")
        );
    }
    let mut ready = place(PowerPlatformCloud::Prod);
    ready.agent_type = AgentType::Prebuilt;
    assert!(
        ready
            .address()
            .unwrap()
            .contains("/copilotstudio/prebuilt/")
    );
}

#[test]
fn a_direct_address_loses_its_conversation_and_its_query() {
    for (given, expected) in [
        ("https://a.example/bots/x", "https://a.example/bots/x"),
        ("https://a.example/bots/x//", "https://a.example/bots/x"),
        (
            "https://a.example/bots/x/conversations?api-version=1",
            "https://a.example/bots/x",
        ),
        (
            "https://a.example/bots/x/conversations/7/",
            "https://a.example/bots/x",
        ),
        ("http://127.0.0.1:8080", "http://127.0.0.1:8080"),
    ] {
        let settings = direct(given);
        assert_eq!(settings.address().unwrap(), expected);
    }
}

#[test]
fn a_value_cannot_lead_the_token_to_another_host() {
    let wrong: [fn(&mut ConnectionSettings); 12] = [
        |settings| settings.environment_id = "evil.example/a".into(),
        |settings| settings.environment_id = "ab@evil.example#cd".into(),
        |settings| settings.environment_id = "ü1234567".into(),
        |settings| settings.environment_id = "a".into(),
        |settings| settings.agent_identifier = String::new(),
        |settings| settings.agent_identifier = "..".into(),
        |settings| settings.cloud = PowerPlatformCloud::Other("a.example/x".into()),
        |settings| settings.cloud = PowerPlatformCloud::Other(String::new()),
        |settings| settings.cloud = PowerPlatformCloud::Other("http://a.example".into()),
        |settings| settings.direct_connect_url = Some("http://a.example/x".into()),
        |settings| settings.direct_connect_url = Some("https://me:key@a.example/x".into()),
        |settings| settings.direct_connect_url = Some("a.example/x".into()),
    ];
    for (index, change) in wrong.into_iter().enumerate() {
        let mut settings = place(PowerPlatformCloud::Test);
        change(&mut settings);
        assert!(settings.address().is_err(), "{index}: {settings:?}");
    }
    let mut settings = place(PowerPlatformCloud::Prod);
    settings.agent_identifier = "a/../b?c".into();
    assert!(
        settings
            .address()
            .unwrap()
            .ends_with("/bots/a%2F..%2Fb%3Fc")
    );
}

#[test]
fn a_connection_needs_a_token() {
    let builder = || {
        let builder = CopilotStudioAgent::builder().environment(Environment::empty());
        builder.settings(place(PowerPlatformCloud::Prod))
    };
    let error = builder()
        .client_id("app")
        .tenant_id("tenant")
        .build()
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::SettingNotFound);
    assert!(error.to_string().contains("needs a token"));
    // An empty token is no token.
    let error = builder().token("").build().unwrap_err();
    assert!(error.to_string().contains("client ID is required"));
}

#[test]
fn debug_shows_no_token_and_no_query() {
    let builder = CopilotStudioAgent::builder().environment(Environment::empty());
    let settings = direct("https://a.example/x?sig=key-1");
    assert!(!format!("{settings:?}").contains("key-1"));
    let agent = builder.settings(settings).token("key-2").build().unwrap();
    let shown = format!("{agent:?}");
    assert!(
        shown.contains("a.example") && !shown.contains("key-"),
        "{shown}"
    );
}
