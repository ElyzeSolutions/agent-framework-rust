//! What the model reads.

use agent_framework_contentunderstanding::OutputSections;
use agent_framework_testkit::FakeTransport;
use serde_json::Value;

use crate::support::{provider, result};

fn render_as(sections: OutputSections, result: Value, name: &str) -> String {
    let provider = provider(&FakeTransport::new()).with_output(sections);
    provider.render(&serde_json::from_value(result).unwrap(), name)
}

fn render(kind: &str, name: &str) -> String {
    render_as(OutputSections::default(), result(kind), name)
}

fn check(text: &str, parts: &[&str]) {
    for part in parts {
        assert!(text.contains(part), "{part} is not in {text}");
    }
}

mod test_output_filtering {
    use super::*;

    #[test]
    fn test_default_markdown_and_fields() {
        check(
            &render("pdf", "report.pdf"),
            &["source: report.pdf", "Contoso"],
        );
    }

    #[test]
    fn test_markdown_only() {
        let text = render_as(OutputSections::MARKDOWN, result("pdf"), "report.pdf");
        check(&text, &["Contoso"]);
        assert!(!text.contains("\nfields:"), "{text}");
    }

    #[test]
    fn test_fields_only() {
        let text = render_as(OutputSections::FIELDS, result("invoice"), "invoice.pdf");
        check(
            &text,
            &["fields:", "VendorName", "TechServe Global Partners"],
        );
        assert!(!text.contains("Master Services Agreement"), "{text}");
    }

    #[test]
    fn test_field_values_extracted() {
        let parts = [
            "fields:",
            "TechServe Global Partners",
            "Consulting Services",
        ];
        check(&render("invoice", "invoice.pdf"), &parts);
    }

    #[test]
    fn test_source_metadata_uses_filename() {
        check(
            &render("pdf", "custom_name.pdf"),
            &["source: custom_name.pdf"],
        );
    }

    #[test]
    fn test_page_markers_passed_through_to_llm_input() {
        let text = render("pdf", "report.pdf");
        assert_eq!(text.matches("<!-- InputPageNumber: ").count(), 5);
    }
}

mod test_multi_modal_fixtures {
    use super::*;

    #[test]
    fn test_pdf_fixture_loads() {
        check(
            &render("pdf", "report.pdf"),
            &["source: report.pdf", "Contoso"],
        );
    }

    #[test]
    fn test_audio_fixture_loads() {
        check(
            &render("audio", "call.mp3"),
            &["source: call.mp3", "Call Center"],
        );
    }

    #[test]
    fn test_video_fixture_loads() {
        let text = render("video", "demo.mp4");
        check(&text, &["source: demo.mp4"]);
        let scenes = [
            "Contoso Product Demo",
            "real-time monitoring",
            "contoso.com/cloud-manager",
        ];
        let places = scenes.map(|scene| text.find(scene).unwrap());
        assert!(places.is_sorted(), "{text}");
        assert_eq!(text.matches("timeRange:").count(), 3);
    }

    #[test]
    fn test_image_fixture_loads() {
        let text = render("image", "image.png");
        check(&text, &["source: image.png"]);
        assert!(text.len() > "source: image.png".len());
    }

    #[test]
    fn test_invoice_fixture_loads() {
        let parts = ["source: invoice.pdf", "fields:", "VendorName"];
        check(&render("invoice", "invoice.pdf"), &parts);
    }
}

mod test_warnings_extraction {
    use serde_json::json;

    use super::*;

    #[test]
    fn test_warnings_included_when_present() {
        let filtered = "Content was filtered due to Responsible AI policy.";
        let violence = "Violence content detected and filtered.";
        let result = json!({
            "contents": [{"path": "input1", "markdown": "Some content", "kind": "document"}],
            "warnings": [
                {"code": "ContentFiltered", "message": filtered, "target": "contents/0/markdown"},
                {"code": "ContentFiltered", "message": violence},
            ],
        });
        let text = render_as(OutputSections::default(), result, "doc.pdf");
        check(&text, &["warnings:", "ContentFiltered", filtered, violence]);
    }

    #[test]
    fn test_warnings_omitted_when_empty() {
        assert!(!render("pdf", "report.pdf").contains("warnings:"));
    }
}

mod test_category_extraction {
    use serde_json::json;

    use super::*;

    #[test]
    fn test_category_included_single_segment() {
        let result = json!({"contents": [{
            "path": "input1",
            "markdown": "Contract text...",
            "kind": "document",
            "category": "Legal Contract",
        }]});
        let text = render_as(OutputSections::default(), result, "contract.pdf");
        check(&text, &["category:", "Legal Contract"]);
    }

    #[test]
    fn test_category_in_multi_segment_video() {
        let scene = |start: u32, markdown: &str, category: &str, summary: &str| {
            json!({
                "path": "input1",
                "kind": "audioVisual",
                "startTimeMs": start,
                "endTimeMs": start + 30_000,
                "markdown": markdown,
                "category": category,
                "fields": {"Summary": {"type": "string", "valueString": summary}},
            })
        };
        let opening = "Opening scene with product showcase.";
        let customer = "Customer testimonial segment.";
        let result = json!({"contents": [
            scene(0, opening, "ProductDemo", "Product demo intro"),
            scene(30_000, customer, "Testimonial", "Customer feedback"),
        ]});
        let text = render_as(OutputSections::default(), result, "promo.mp4");
        let blocks: Vec<_> = text.split("*****").collect();
        assert_eq!(blocks.len(), 2, "{text}");
        check(blocks[0], &[opening, "category: ProductDemo"]);
        check(blocks[1], &[customer, "category: Testimonial"]);
    }

    #[test]
    fn test_category_omitted_when_none() {
        assert!(!render("pdf", "report.pdf").contains("category:"));
    }
}
