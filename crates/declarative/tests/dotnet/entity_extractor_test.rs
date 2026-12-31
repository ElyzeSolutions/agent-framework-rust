//! What a person can answer to a question with an `entity`.

use agent_framework_declarative::WorkflowFactory;
use serde_json::{Value as Json, json};

use crate::support::flow::{Flow, say};

/// The value of the variable after this answer. Nothing: the answer does not fit.
async fn parse(entity: &Json, answer: &str) -> Option<Json> {
    let question = json!({
        "kind": "Question",
        "prompt": "?",
        "variable": "Local.answer",
        "entity": entity,
        "repeatCount": 1,
        "defaultValue": "no value",
    });
    let flow = Flow::of(json!([question]));
    let asked = flow.run(json!({})).await;
    let ran = flow
        .answer(&asked.questions()[0].request_id, say(answer))
        .await;
    let value = ran.get("Local.answer").clone();
    let is_refused = ran.outputs() == ["Invalid response"];
    assert_eq!(is_refused, value == "no value", "{entity}: {answer}");
    (!is_refused).then_some(value)
}

async fn fits(entity: &str, answers: &[(&str, Json)]) {
    let entity = json!({"kind": format!("{entity}PrebuiltEntity")});
    for (answer, expected) in answers {
        assert_eq!(
            parse(&entity, answer).await.as_ref(),
            Some(expected),
            "{answer}"
        );
    }
}

/// The text of the person is the value.
async fn stays(entity: &str, answers: &[&str]) {
    let answers: Vec<_> = answers
        .iter()
        .map(|answer| (*answer, json!(answer)))
        .collect();
    fits(entity, &answers).await;
}

async fn refuses(entity: &str, answers: &[&str]) {
    let entity = json!(format!("{entity}PrebuiltEntity"));
    for answer in answers {
        assert_eq!(parse(&entity, answer).await, None, "{answer}");
    }
}

fn colors() -> Json {
    json!({
        "kind": "EmbeddedEntity",
        "displayName": "Multiple choice",
        "definition": {
            "kind": "ClosedListEntity",
            "items": [
                {"id": "option-1", "displayName": "red", "synonyms": ["crimson", "scarlet"]},
                {"id": "option-2", "displayName": "yello"},
            ],
        },
    })
}

/// An empty answer is no answer to a question: the workflow asks again, as in Python.
#[tokio::test]
async fn parse_null_entity_with_empty_value_returns_blank_value() {
    for answer in ["", " "] {
        assert_eq!(parse(&Json::Null, answer).await, None, "{answer:?}");
    }
}

#[tokio::test]
async fn parse_null_entity_with_non_empty_value_returns_string_value() {
    assert_eq!(
        parse(&Json::Null, "test value").await,
        Some(json!("test value"))
    );
}

#[tokio::test]
async fn parse_boolean_entity_valid_value_returns_boolean() {
    for (answer, expected) in [
        ("true", true),
        ("false", false),
        ("True", true),
        ("False", false),
        ("TRUE", true),
        ("FALSE", false),
    ] {
        fits("Boolean", &[(answer, json!(expected))]).await;
    }
}

#[tokio::test]
async fn parse_boolean_entity_invalid_value_returns_error() {
    refuses("Boolean", &["invalid", "123", "yes"]).await;
}

#[tokio::test]
async fn parse_date_entity_valid_value_returns_date() {
    let day = json!("2023-12-25");
    for answer in ["2023-12-25", "12/25/2023", "2023-12-25 10:30:00"] {
        fits("Date", &[(answer, day.clone())]).await;
    }
}

#[tokio::test]
async fn parse_date_entity_invalid_value_returns_error() {
    refuses(
        "Date",
        &["invalid date", "not-a-date", "2023-02-29", "13/01/2023"],
    )
    .await;
}

#[tokio::test]
async fn parse_date_time_entity_valid_value_returns_date_time() {
    let answers = [
        ("2023-12-25 10:30:00", json!("2023-12-25T10:30:00")),
        ("12/25/2023 10:30:00 AM", json!("2023-12-25T10:30:00")),
        ("12/25/2023 12:05 am", json!("2023-12-25T00:05:00")),
        (
            "12/25/2023 1:05:07.250 PM",
            json!("2023-12-25T13:05:07.250"),
        ),
        (
            "2023-12-25T10:30:00+02:00",
            json!("2023-12-25T10:30:00+02:00"),
        ),
        ("2023-12-25T10:30:00Z", json!("2023-12-25T10:30:00Z")),
    ];
    fits("DateTime", &answers).await;
}

#[tokio::test]
async fn parse_date_time_entity_invalid_value_returns_error() {
    let answers = [
        "invalid datetime",
        "2023-12-25 24:00",
        "2023-12-25 10:60",
        "2023-12-25 13:00 PM",
    ];
    refuses("DateTime", &answers).await;
}

#[tokio::test]
async fn parse_date_time_no_time_zone_entity_valid_value_returns_date_time() {
    let answers = [
        ("2023-12-25 10:30:00", json!("2023-12-25T10:30:00")),
        ("12/25/2023 10:30:00", json!("2023-12-25T10:30:00")),
        ("2023-12-25T10:30:00Z", json!("2023-12-25T10:30:00")),
    ];
    fits("DateTimeNoTimeZone", &answers).await;
}

#[tokio::test]
async fn parse_date_time_no_time_zone_entity_invalid_value_returns_error() {
    refuses("DateTimeNoTimeZone", &["2026-02-30 10:30:00"]).await;
}

#[tokio::test]
async fn parse_duration_entity_valid_value_returns_duration() {
    let answers = [
        ("01:30:00", json!("01:30:00")),
        ("1:30:00", json!("01:30:00")),
        ("10.12:30:45", json!("10.12:30:45")),
    ];
    fits("Duration", &answers).await;
}

#[tokio::test]
async fn parse_duration_entity_invalid_value_returns_error() {
    refuses(
        "Duration",
        &["invalid duration", "not a timespan", "24:00:00", "1:60"],
    )
    .await;
}

#[tokio::test]
async fn parse_email_entity_valid_value_returns_email() {
    stays("Email", &["test@example.com", "user.name@domain.co.uk"]).await;
}

#[tokio::test]
async fn parse_email_entity_invalid_value_returns_error() {
    let answers = [
        "invalid email",
        "@example.com",
        "test@",
        "a@b@c",
        "a@b, c@d",
    ];
    refuses("Email", &answers).await;
}

#[tokio::test]
async fn parse_number_entity_valid_value_returns_number() {
    let answers = [
        ("123", json!(123)),
        ("456.78", json!(456.78)),
        ("-123.45", json!(-123.45)),
        ("1,234.56", json!(1234.56)),
    ];
    fits("Number", &answers).await;
}

#[tokio::test]
async fn parse_number_entity_invalid_value_returns_error() {
    refuses("Number", &["not a number", "abc", "12 apples", "1,2"]).await;
}

#[tokio::test]
async fn parse_age_entity_valid_value_returns_string() {
    let answers = [
        ("25 years", json!("25")),
        ("30 years old", json!("30")),
        ("45", json!("45")),
    ];
    fits("Age", &answers).await;
}

#[tokio::test]
async fn parse_age_entity_invalid_value_returns_error() {
    refuses("Age", &["not an age"]).await;
}

#[tokio::test]
async fn parse_money_entity_valid_value_returns_string() {
    let answers = [
        ("$100", json!("100")),
        ("100 dollars", json!("100")),
        ("123.45", json!("123.45")),
        ("-1,234,567.5 CHF", json!("-1,234,567.5")),
    ];
    fits("Money", &answers).await;
}

#[tokio::test]
async fn parse_money_entity_invalid_value_returns_error() {
    refuses("Money", &["not money"]).await;
}

#[tokio::test]
async fn parse_percentage_entity_valid_value_returns_string() {
    let answers = [
        ("50%", json!("50")),
        ("75 percent", json!("75")),
        ("99.5", json!("99.5")),
    ];
    fits("Percentage", &answers).await;
}

#[tokio::test]
async fn parse_percentage_entity_invalid_value_returns_error() {
    refuses("Percentage", &["not a percentage"]).await;
}

#[tokio::test]
async fn parse_speed_entity_valid_value_returns_string() {
    let answers = [
        ("60 mph", json!("60")),
        ("100 km/h", json!("100")),
        ("25.5", json!("25.5")),
    ];
    fits("Speed", &answers).await;
}

#[tokio::test]
async fn parse_speed_entity_invalid_value_returns_error() {
    refuses("Speed", &["not a speed"]).await;
}

#[tokio::test]
async fn parse_temperature_entity_valid_value_returns_string() {
    let answers = [
        ("72°F", json!("72")),
        ("-20°C", json!("-20")),
        ("98.6", json!("98.6")),
    ];
    fits("Temperature", &answers).await;
}

#[tokio::test]
async fn parse_temperature_entity_invalid_value_returns_error() {
    refuses("Temperature", &["not a temperature"]).await;
}

#[tokio::test]
async fn parse_weight_entity_valid_value_returns_string() {
    let answers = [
        ("150 lbs", json!("150")),
        ("70 kg", json!("70")),
        ("180.5", json!("180.5")),
    ];
    fits("Weight", &answers).await;
}

#[tokio::test]
async fn parse_weight_entity_invalid_value_returns_error() {
    refuses("Weight", &["not a weight"]).await;
}

#[tokio::test]
async fn parse_url_entity_valid_value_returns_url() {
    let answers = [
        ("https://www.example.com", json!("https://www.example.com/")),
        ("http://test.com/path", json!("http://test.com/path")),
        ("ftp://files.example.com", json!("ftp://files.example.com/")),
    ];
    fits("URL", &answers).await;
}

#[tokio::test]
async fn parse_url_entity_invalid_value_returns_error() {
    refuses("URL", &["not a url", "invalid url"]).await;
}

#[tokio::test]
async fn parse_city_entity_valid_value_returns_string() {
    stays("City", &["Seattle", "New York"]).await;
}

#[tokio::test]
async fn parse_city_entity_empty_value_returns_error() {
    refuses("City", &["", "   "]).await;
}

#[tokio::test]
async fn parse_state_entity_valid_value_returns_string() {
    stays("State", &["Washington", "California"]).await;
}

#[tokio::test]
async fn parse_country_or_region_entity_valid_value_returns_string() {
    stays("CountryOrRegion", &["USA", "United Kingdom"]).await;
}

#[tokio::test]
async fn parse_continent_entity_valid_value_returns_string() {
    stays("Continent", &["Europe", "Asia"]).await;
}

#[tokio::test]
async fn parse_street_address_entity_valid_value_returns_string() {
    stays("StreetAddress", &["123 Main Street", "456 Oak Avenue"]).await;
}

#[tokio::test]
async fn parse_phone_number_entity_valid_value_returns_string() {
    stays("PhoneNumber", &["+1-555-1234", "(555) 123-4567"]).await;
}

#[tokio::test]
async fn parse_color_entity_valid_value_returns_string() {
    stays("Color", &["red", "blue"]).await;
}

#[tokio::test]
async fn parse_language_entity_valid_value_returns_string() {
    stays("Language", &["English", "Spanish"]).await;
}

#[tokio::test]
async fn parse_event_entity_valid_value_returns_string() {
    stays("Event", &["Conference", "Meeting"]).await;
}

#[tokio::test]
async fn parse_point_of_interest_entity_valid_value_returns_string() {
    stays("PointOfInterest", &["Starbucks", "Museum"]).await;
}

#[tokio::test]
async fn parse_string_entity_valid_value_returns_string() {
    stays("String", &["test string", "any text"]).await;
}

#[tokio::test]
async fn parse_embedded_closed_list_entity_valid_value_returns_item_id() {
    for (answer, expected) in [
        ("red", "option-1"),
        ("RED", "option-1"),
        ("  red  ", "option-1"),
        ("crimson", "option-1"),
        ("Scarlet", "option-1"),
        ("yello", "option-2"),
        ("option-2", "option-2"),
        ("OPTION-1", "option-1"),
    ] {
        assert_eq!(
            parse(&colors(), answer).await,
            Some(json!(expected)),
            "{answer}"
        );
    }
}

#[tokio::test]
async fn parse_embedded_closed_list_entity_invalid_value_returns_error() {
    for answer in ["purple", "re", "red yello", "", "   "] {
        assert_eq!(parse(&colors(), answer).await, None, "{answer}");
    }
}

#[tokio::test]
async fn parse_embedded_closed_list_entity_display_name_takes_precedence_over_id() {
    let items = json!([
        {"id": "blue", "displayName": "Navy"},
        {"id": "sky", "displayName": "Blue"},
    ]);
    let entity = json!({
        "kind": "EmbeddedEntity",
        "definition": {"kind": "ClosedListEntity", "items": items},
    });
    assert_eq!(parse(&entity, "blue").await, Some(json!("sky")));
}

/// .NET finds this only when the person has answered.
#[test]
fn parse_embedded_entity_unsupported_definition_returns_error() {
    let definition = json!({"kind": "RegexEntity", "pattern": "[a-z]+"});
    let question = json!({
        "kind": "Question",
        "id": "ask",
        "prompt": "?",
        "variable": "Local.answer",
        "entity": {"kind": "EmbeddedEntity", "definition": definition},
    });
    let workflow = json!({"actions": [question]}).into();
    let error = WorkflowFactory::new()
        .workflow_from_value(&workflow)
        .unwrap_err();
    assert_eq!(
        error.to_string(),
        "Failed to build graph-based workflow: Action 'ask' (Question): the embedded entity 'RegexEntity' is not supported"
    );
}
