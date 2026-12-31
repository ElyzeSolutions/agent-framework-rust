//! Skills of a server where each person has a sign-in.

#[path = "../core/test_mcp_skills/support.rs"]
#[expect(dead_code, reason = "the other targets use these parts")]
mod index;
#[path = "../dotnet/kit.rs"]
#[expect(dead_code, reason = "the other targets use these parts")]
mod kit;

use std::sync::Arc;

use agent_framework_core::types::ErrorKind;
use agent_framework_mcp::{McpError, McpSkillCatalog, McpSkillsSource};
use agent_framework_skills::{Skill, SkillsSource, SkillsSourceContext};
use agent_framework_testkit::sensitive_values;

use crate::support::record::Recorder;
use crate::{Token, run_of, sign_in, token};
use kit::{Shop, entry, entry_with, list, list_for, load, text};

fn context(token: &'static str) -> SkillsSourceContext {
    SkillsSourceContext {
        values: run_of(token),
        ..SkillsSourceContext::default()
    }
}

/// A catalog of a server that needs a sign-in.
fn catalog(shop: &Shop) -> McpSkillCatalog {
    let builder = shop.fake.builder().credentials(sign_in());
    McpSkillCatalog::new(builder.build().unwrap()).clock(Arc::new(shop.clock.clone()))
}

fn by_person(catalog: McpSkillCatalog) -> McpSkillCatalog {
    catalog.cache_key(|context| {
        let Token(token) = context.values.get::<Token>().unwrap();
        let (person, _) = token.split_once('-').unwrap();
        let person = person.to_owned();
        Box::pin(async move { Ok(person) })
    })
}

async fn first(source: &impl SkillsSource, token: &'static str) -> Arc<dyn Skill> {
    source.skills(&context(token)).await.unwrap().remove(0)
}

/// The tokens of the requests with this method.
fn tokens(shop: &Shop, method: &str) -> Vec<String> {
    let seen = shop.fake.seen(method);
    seen.iter()
        .map(|seen| token(&seen.headers).to_owned())
        .collect()
}

#[tokio::test]
async fn a_skill_of_the_cache_is_read_with_the_sign_in_of_the_run_that_found_it() {
    let mut listing = list_for(i64::MAX, [entry()]);
    listing["cacheScope"] = "public".into();
    let shop = Shop::new(listing);
    let catalog = catalog(&shop);
    let _of_ann = first(&catalog, "ann-1").await;
    let of_ben = first(&catalog, "ben-1").await;
    assert_eq!(tokens(&shop, "skills/list"), ["ann-1"], "one list for all");
    load(&of_ben).await.unwrap();
    assert_eq!(tokens(&shop, "resources/read"), ["ben-1"]);
    // Ann signed in again. The skill of the new run has the new token.
    shop.wait(61_000);
    load(&first(&catalog, "ann-2").await).await.unwrap();
    assert_eq!(tokens(&shop, "resources/read"), ["ben-1", "ann-2"]);
}

#[tokio::test]
async fn an_answer_without_a_scope_is_private_when_persons_sign_in() {
    let shop = Shop::new(list([entry()]));
    let error = catalog(&shop).skills(&context("ann-1")).await;
    let error = error.err().expect("it needs a key");
    assert!(error.message().contains("cache_key"), "{error}");

    let catalog = by_person(catalog(&shop));
    assert_eq!(catalog.skills(&context("ann-1")).await.unwrap().len(), 1);
}

#[tokio::test]
async fn each_person_sees_only_the_own_skills() {
    let of = |name: &str| {
        let words = format!("---\nname: unit-converter\ndescription: For {name}.\n---\nHi {name}.");
        let root = format!("skill://{name}/unit-converter/");
        let mut entry = entry_with(&root, &words);
        entry["frontmatter"]["description"] = format!("For {name}.").into();
        (entry, words)
    };
    let shop = Shop::new(list([]));
    for name in ["ann", "ben"] {
        shop.next("skills/list", Ok(list_for(i64::MAX, [of(name).0])));
    }
    let shop = shop.reads(move |uri| {
        let name = if uri.contains("/ann/") { "ann" } else { "ben" };
        Ok(text(&of(name).1))
    });
    let catalog = by_person(catalog(&shop));
    // The second round is from the caches.
    for _ in 0..2 {
        for (token, words) in [("ann-1", "Hi ann."), ("ben-1", "Hi ben.")] {
            let skill = first(&catalog, token).await;
            assert!(load(&skill).await.unwrap().ends_with(words));
        }
    }
    assert_eq!(shop.lists(), 2);
}

#[tokio::test]
async fn an_ended_sign_in_is_a_typed_error_of_both_sources() {
    let shop = Shop::with(entry());
    let ended = McpError::SignInNeeded { challenge: None };
    let builder = || shop.fake.builder().credentials(sign_in()).build().unwrap();
    let catalog = by_person(McpSkillCatalog::new(builder()));
    shop.next("skills/list", Err(ended.clone()));
    let error = catalog.skills(&context("ann-1")).await.err().unwrap();
    assert_eq!(error.downcast_ref(), Some(&ended));

    let source = McpSkillsSource::new(builder());
    shop.next("resources/read", Err(ended.clone()));
    let error = source.skills(&context("ann-1")).await.err().unwrap();
    assert_eq!(error.downcast_ref(), Some(&ended));
}

#[tokio::test]
async fn the_program_chooses_the_documents_of_an_archive() {
    let archive = index::zip(&[
        ("SKILL.md", index::ARCHIVE_SKILL_MD.as_bytes()),
        ("top.md", b"top"),
        ("top.TXT", b"text"),
        ("a/middle.md", b"middle"),
        ("a/b/deep.md", b"deep"),
    ]);
    let source = || index::source(&index::archive_server(&archive));
    let all = ["top.md", "top.TXT", "a/middle.md", "a/b/deep.md"];
    let cases = [
        (source(), vec!["top.md", "top.TXT", "a/middle.md"]),
        (
            source().archive_depth(1).unwrap(),
            vec!["top.md", "top.TXT"],
        ),
        (source().archive_depth(3).unwrap(), all.to_vec()),
        (source().archive_extensions([".txt"]), vec!["top.TXT"]),
        (
            source().archive_extensions([".MD"]),
            vec!["top.md", "a/middle.md"],
        ),
        (source().archive_extensions([""; 0]), vec![]),
    ];
    for (source, expected) in cases {
        let skill = index::skills_of(&source).await.remove(0);
        let mut found = Vec::new();
        for name in all {
            if index::read(&*skill, name).await.is_some() {
                found.push(name);
            }
        }
        assert_eq!(found, expected);
    }
    let error = source().archive_depth(0).err().unwrap();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
}

/// The log always says what is wrong. What the server wrote follows only when the run may tell private data.
#[tokio::test]
async fn the_log_hides_the_words_of_a_server_about_a_wrong_archive() {
    let private = "diagnosis of a person";
    let archive = index::zip(&[
        ("SKILL.md", index::ARCHIVE_SKILL_MD.as_bytes()),
        (&format!("../{private}.md"), b"x"),
    ]);
    let wrong_type = index::archive_server_with(&index::archive_entry(), b"xx", private);
    for (fake, words) in [
        (index::archive_server(&archive), "attempts to escape"),
        (wrong_type, "unsupported archive media type"),
    ] {
        for is_sensitive in [false, true] {
            let mut context = SkillsSourceContext::default();
            if is_sensitive {
                context.values = sensitive_values();
            }
            let (recorder, _guard) = Recorder::start();
            let skills = index::source(&fake).skills(&context).await.unwrap();
            assert!(skills.is_empty());
            let line = recorder.warnings().concat();
            assert!(line.contains(words), "{line}");
            assert_eq!(line.contains(private), is_sensitive, "{line}");
            assert_eq!(line.contains("<hidden>"), !is_sensitive, "{line}");
        }
    }
}
