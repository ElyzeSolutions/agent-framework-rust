use agent_framework_clients::{
    DecisionDefinition, DecisionDefinitionBuilder, DecisionField, candidates_of,
};
use agent_framework_core::decision::{
    DecisionAnswer, DecisionForm, DecisionItem, DecisionOptions, DecisionQuestion, DecisionResponse,
};
use agent_framework_core::types::{Content, ErrorKind};
use schemars::JsonSchema;
use serde::Deserialize;

use crate::decisions::{
    Analysis, Category, LEVELS, Service, answers, definition, definition_with_mean, levels,
};

fn instructions(question: &DecisionQuestion) -> &str {
    let [text] = question.instructions.as_slice() else {
        panic!("{question:?}")
    };
    text.as_text().unwrap()
}

fn candidates(question: &DecisionQuestion) -> &[DecisionItem] {
    let DecisionForm::Choice { candidates } = &question.form else {
        panic!("{question:?}")
    };
    candidates
}

fn ids(items: &[DecisionItem]) -> Vec<&str> {
    items.iter().map(|item| item.id.as_str()).collect()
}

/// The text of the error of a definition that makes no sense.
fn refusal<T: JsonSchema>(builder: DecisionDefinitionBuilder<T>) -> String {
    let error = builder.build().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    error.message().to_owned()
}

/// In Rust the names of the variants in JSON are the ids, and the compiler finds two variants with one name.
#[test]
fn enum_definition_preserves_exact_ids_and_rejects_invalid_mappings() {
    #[derive(Debug, PartialEq, Deserialize, JsonSchema)]
    enum Classification {
        /// Approve the request
        #[serde(rename = "approve|v1")]
        Approved,
        /// Reject the request
        #[serde(rename = "reject|v1")]
        Rejected,
    }
    #[derive(JsonSchema)]
    #[expect(dead_code, reason = "only its schema counts")]
    enum WithData {
        One,
        Two(u8),
    }

    let found = candidates_of::<Classification>().unwrap();
    assert_eq!(ids(&found), ["approve|v1", "reject|v1"]);
    assert_eq!(found[0].description, [Content::text("Approve the request")]);
    let question = DecisionQuestion::choice("classification", found);
    question
        .instructions("Classify the request.")
        .check()
        .unwrap();

    let probabilities = [("approve|v1", 0.25), ("reject|v1", 0.75)];
    let answer = DecisionAnswer::choice("classification", "reject|v1", probabilities).unwrap();
    let response = DecisionResponse::new(vec![answer]);
    let answer = response.answer("classification").unwrap();
    let selected: Classification = answer.selected().unwrap();
    assert_eq!(selected, Classification::Rejected);

    let unknown = DecisionAnswer::choice("classification", "approve", probabilities).unwrap();
    unknown.selected::<Classification>().unwrap_err();
    candidates_of::<WithData>().unwrap_err();
    candidates_of::<u8>().unwrap_err();
}

#[test]
fn create_uses_explicit_declarations_and_metadata_descriptions() {
    let refund = DecisionField::new("refundRequestProbability");
    let definition = DecisionDefinition::<Analysis>::builder()
        .choice("category")
        .binary(refund.instructions("Explicit refund instruction."))
        .score("satisfaction", LEVELS)
        .build()
        .unwrap();
    let [category, refund, satisfaction] = definition.questions() else {
        panic!("{definition:?}")
    };
    assert_eq!(category.id, "category");
    assert_eq!(refund.id, "refundRequestProbability");
    assert_eq!(satisfaction.id, "satisfaction");
    assert_eq!(
        instructions(category),
        "Classify the customer's main concern."
    );
    assert_eq!(instructions(refund), "Explicit refund instruction.");
    assert_eq!(
        instructions(satisfaction),
        "Rate the customer's satisfaction."
    );
    let expected = [
        ("Billing", "Payment, invoice, or charge concerns."),
        (
            "Technical",
            "Product defects, errors, outages, or troubleshooting.",
        ),
        ("Account", "Sign-in, profile, or account-access concerns."),
    ];
    assert_eq!(candidates(category), expected.map(DecisionItem::from));
}

#[test]
fn create_validates_arguments() {
    let builder = DecisionDefinition::<Analysis>::builder;
    assert!(refusal(builder()).contains("needs a question"));
    let blank = DecisionField::new("refundRequestProbability").instructions(" ");
    assert!(refusal(builder().binary(blank)).contains("is empty"));
}

#[tokio::test]
async fn expected_score_uses_level_ids_regardless_of_reported_order() {
    let service = Service::new(|request| {
        let mut response = answers(request, None);
        let question = &request.questions()[2];
        let mut reversed = levels(question, [0.1, 0.2, 0.7]);
        reversed.reverse();
        response.answers[2] = DecisionAnswer::score(&question.id, 1.0, reversed).unwrap();
        Ok(response)
    });
    let definition = definition_with_mean();
    let request = definition.request().state("request").unwrap();
    let decision = definition
        .decide(&service, &request, &DecisionOptions::new())
        .await;
    let value = decision.unwrap().value;
    assert!((value.satisfaction - 1.6).abs() < 1e-12);
}

#[tokio::test]
async fn expected_score_uses_distribution_and_score_requires_reported_value() {
    let service = Service::new(|request| Ok(answers(request, None)));
    let options = DecisionOptions::new();
    let with_mean = definition_with_mean();
    let decision = with_mean
        .decide(&service, &with_mean.request(), &options)
        .await;
    let value = decision.unwrap().value;
    assert!((value.satisfaction - 1.6).abs() < 1e-12);

    let definition = definition();
    let decision = definition
        .decide(&service, &definition.request(), &options)
        .await;
    let error = decision.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
    assert!(error.message().contains("'satisfaction' has no score"));
}

/// Rust has no flags and no fields that only a getter can read.
#[test]
fn create_rejects_nested_duplicate_flags_and_read_only_selectors() {
    #[derive(JsonSchema)]
    #[expect(dead_code, reason = "only its schema counts")]
    struct Outer {
        nested: Analysis,
        count: u8,
    }
    let builder = DecisionDefinition::<Outer>::builder;
    assert!(refusal(builder().choice("nested.category")).contains("no field"));
    assert!(refusal(builder().choice("nested")).contains("no enum"));
    assert!(refusal(builder().choice("count")).contains("no enum"));
    assert!(refusal(builder().binary("count")).contains("not a number"));

    let twice = DecisionDefinition::<Analysis>::builder()
        .binary("refundRequestProbability")
        .score("refundRequestProbability", LEVELS);
    assert!(refusal(twice).contains("'refundRequestProbability'"));
    let wrong = DecisionDefinition::<Analysis>::builder().binary("category");
    assert!(refusal(wrong).contains("not a number"));
}

#[test]
fn create_rejects_properties_ignored_by_the_json_contract() {
    #[derive(Deserialize, JsonSchema)]
    #[expect(dead_code, reason = "only its schema counts")]
    struct Ignored {
        #[serde(skip)]
        probability: f64,
        #[serde(default)]
        other: f64,
    }
    let builder = DecisionDefinition::<Ignored>::builder();
    assert!(refusal(builder.binary("probability")).contains("no field 'probability'"));
}

/// The comment of the field wins over the one of its type.
#[test]
fn create_uses_property_description_and_explicit_instruction_precedence() {
    /// Description on the type.
    #[derive(Deserialize, JsonSchema)]
    struct Probability(#[expect(dead_code, reason = "only its schema counts")] f64);
    #[derive(Deserialize, JsonSchema)]
    #[expect(dead_code, reason = "only its schema counts")]
    struct Described {
        /// Description on the property.
        own: Probability,
        of_type: Probability,
        plain: f64,
    }
    let definition = DecisionDefinition::<Described>::builder()
        .binary("own")
        .binary("of_type")
        .binary("plain")
        .build()
        .unwrap();
    let questions = definition.questions().iter();
    let texts: Vec<_> = questions.map(instructions).collect();
    let expected = [
        "Description on the property.",
        "Description on the type.",
        "plain",
    ];
    assert_eq!(texts, expected);

    let own = DecisionField::new("own").instructions("Explicit instruction.");
    let definition = DecisionDefinition::<Described>::builder()
        .binary(own)
        .binary("of_type")
        .binary("plain");
    let definition = definition.build().unwrap();
    assert_eq!(
        instructions(&definition.questions()[0]),
        "Explicit instruction."
    );
}

#[test]
fn create_uses_configured_json_property_name() {
    #[derive(Deserialize, JsonSchema)]
    #[expect(dead_code, reason = "only its schema counts")]
    struct Named {
        #[serde(rename = "refund_probability")]
        probability: f64,
    }
    let builder = DecisionDefinition::<Named>::builder;
    let definition = builder().binary("refund_probability").build().unwrap();
    assert_eq!(definition.questions()[0].id, "refund_probability");
    assert!(refusal(builder().binary("probability")).contains("no field"));
}

/// The names in JSON are the ids, also when a variant has no comment, and also when the field can stay empty.
#[tokio::test]
async fn create_uses_configured_enum_converter_for_candidate_ids() {
    #[derive(Debug, PartialEq, Deserialize, JsonSchema)]
    #[serde(rename_all = "kebab-case")]
    enum Custom {
        BillingTeam,
        TechnicalHelp,
        /// Sign-in.
        OwnAccount,
    }
    #[derive(Deserialize, JsonSchema)]
    struct Answers {
        category: Custom,
        second: Option<Custom>,
        third: Option<Category>,
    }
    let definition = DecisionDefinition::<Answers>::builder()
        .choice("category")
        .choice("second");
    let definition = definition.build().unwrap();
    for question in definition.questions() {
        let candidates = candidates(question);
        assert_eq!(
            ids(candidates),
            ["billing-team", "technical-help", "own-account"]
        );
        assert_eq!(candidates[0].description, [Content::text("billing-team")]);
        assert_eq!(candidates[2].description, [Content::text("Sign-in.")]);
    }

    let service = Service::new(|request| {
        let probabilities = [("billing-team", 0.2), ("technical-help", 0.5)];
        let answer = |question: &DecisionQuestion| {
            DecisionAnswer::choice(&question.id, "technical-help", probabilities)
        };
        let answers = request
            .questions()
            .iter()
            .map(answer)
            .collect::<Result<_, _>>()?;
        Ok(DecisionResponse::new(answers))
    });
    let decision = definition
        .decide(&service, &definition.request(), &DecisionOptions::new())
        .await;
    let value = decision.unwrap().value;
    assert_eq!(value.category, Custom::TechnicalHelp);
    assert_eq!(value.second, Some(Custom::TechnicalHelp));
    assert_eq!(value.third, None);
}
