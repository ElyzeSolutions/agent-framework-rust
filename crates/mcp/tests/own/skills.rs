//! Skills of a server where each person has a sign-in.

#[path = "../core/test_mcp_skills/support.rs"]
#[expect(dead_code, reason = "the other targets use these parts")]
mod index;

use std::sync::Arc;

use agent_framework_core::types::{ErrorKind, JsonMap};
use agent_framework_mcp::{McpError, McpSkillCatalog, McpSkillsSource};
use agent_framework_skills::{
    CachingSkillsSource, Skill, SkillsCacheLimits, SkillsSource, SkillsSourceContext,
};
use agent_framework_testkit::sensitive_values;

use crate::kit::{self, Shop, entry, entry_with, list, list_for, load, text};
use crate::support::fake::FakeServer;
use crate::support::record::Recorder;
use crate::{Token, run_of, sign_in, token};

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
    let mut entry = index::archive_entry();
    entry["url"] = "skill://a.bin".into();
    let wrong_type = index::archive_server_with(&entry, b"xx", private);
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

#[tokio::test]
async fn all_pages_of_a_skill_list_together_have_the_limit_of_one_answer() {
    for (pages, is_good) in [(2, true), (9, false)] {
        let shop = Shop::new(list([])).on("skills/list", move |params| {
            let page = params["cursor"]
                .as_str()
                .map_or(0, |at| at.parse().unwrap());
            let root = format!("skill://shop-{page}/unit-converter/");
            let mut skill = entry_with(&root, "x");
            skill["frontmatter"]["more"] = "x".repeat(1000).into();
            let mut answer = list([skill]);
            if page + 1 < pages {
                answer["nextCursor"] = (page + 1).to_string().into();
            }
            Ok(answer)
        });
        let limit = std::num::NonZeroUsize::new(6000).unwrap();
        let builder = shop.fake.builder().max_response_bytes(limit);
        let catalog = McpSkillCatalog::new(builder.build().unwrap());
        let skills = catalog.skills(&SkillsSourceContext::default()).await;
        if is_good {
            assert_eq!(skills.unwrap().len(), pages);
        } else {
            let expected = McpError::TooLarge { limit: 6000 };
            assert_eq!(skills.err().unwrap().downcast_ref(), Some(&expected));
            assert!(shop.lists() < pages);
        }
    }
}

/// The limit of a skill counts the bytes of its files. What a server writes beside them must not pass it.
#[tokio::test]
async fn a_file_does_not_keep_a_huge_text_beside_its_bytes() {
    for (bytes, is_kept) in [(100, true), (1_000_000, false)] {
        let meta = JsonMap::from_iter([("note".to_owned(), "x".repeat(bytes).into())]);
        let media_type = if is_kept {
            "image/png".to_owned()
        } else {
            "x".repeat(bytes)
        };
        let shop = Shop::with(kit::dynamic()).reads(move |_| {
            let mut answer = kit::blob(&kit::ICON_BYTES, &media_type);
            answer["contents"][0]["_meta"] = meta.clone().into();
            Ok(answer)
        });
        let skill = shop.skill().await;
        let contents = kit::document(&skill, "assets/icon.bin")
            .await
            .unwrap()
            .unwrap();
        let (found, media_type) = kit::data(&contents);
        assert_eq!(found, kit::ICON_BYTES);
        let expected = if is_kept {
            "image/png"
        } else {
            "application/octet-stream"
        };
        assert_eq!(media_type, expected);
        let has_meta = contents[0].additional_properties.contains_key("_meta");
        assert_eq!(has_meta, is_kept);
    }
}

/// A cache around the source of the index. The key is the id of the person, when the program has one.
fn cached(server: &FakeServer, has_key: bool) -> CachingSkillsSource<McpSkillsSource> {
    let server = server.builder().credentials(sign_in()).build().unwrap();
    let cached = CachingSkillsSource::new(McpSkillsSource::new(server));
    if !has_key {
        return cached;
    }
    cached.with_key(|context| {
        let Token(token) = context.values.get::<Token>()?;
        let (person, _) = token.split_once('-')?;
        Some(person.to_owned())
    })
}

/// The address and the token of each request for a resource.
fn reads(server: &FakeServer) -> Vec<(String, String)> {
    let seen = server.seen("resources/read").into_iter();
    seen.map(|seen| {
        let uri = seen.params["uri"].as_str().unwrap().to_owned();
        (uri, token(&seen.headers).to_owned())
    })
    .collect()
}

fn one_skill() -> FakeServer {
    let index = index::index(serde_json::json!([index::skill_entry()]));
    index::server([
        (index::INDEX, index),
        (index::SKILL, index::text(index::SKILL_MD)),
    ])
}

#[tokio::test]
async fn a_cache_around_the_source_never_reads_with_the_sign_in_of_another_person() {
    for has_key in [false, true] {
        let server = one_skill();
        let cached = cached(&server, has_key);
        assert!(cached.is_personal());
        for token in ["ann-1", "ben-1"] {
            load(&first(&cached, token).await).await.unwrap();
        }
        let mut expected = Vec::new();
        for token in ["ann-1", "ben-1"] {
            for uri in [index::INDEX, index::SKILL] {
                expected.push((uri.to_owned(), token.to_owned()));
            }
        }
        assert_eq!(reads(&server), expected, "key: {has_key}");
        // With a key the next run of a person asks nothing.
        load(&first(&cached, "ann-1").await).await.unwrap();
        let more = if has_key { 0 } else { 2 };
        assert_eq!(reads(&server).len(), 4 + more);
    }
}

/// The list comes into the cache without the texts. They count when they are there.
#[tokio::test]
async fn a_text_that_is_loaded_later_counts_for_the_limit() {
    let server = one_skill();
    let probe = first(&cached(&server, true), "ann-1").await;
    let before = probe.held_bytes();
    load(&probe).await.unwrap();
    assert_eq!(probe.held_bytes(), before + index::SKILL_MD.len());

    let limits = SkillsCacheLimits {
        // The person is a part of the size: "ann".
        bytes: Some(before + 3),
        ..SkillsCacheLimits::default()
    };
    let server = one_skill();
    let cached = cached(&server, true).with_limits(limits);
    let lists = || {
        let reads = reads(&server);
        reads.iter().filter(|(uri, _)| uri == index::INDEX).count()
    };
    let skill = first(&cached, "ann-1").await;
    first(&cached, "ann-1").await;
    assert_eq!(lists(), 1, "it fits without its text");
    load(&skill).await.unwrap();
    first(&cached, "ann-1").await;
    first(&cached, "ann-1").await;
    assert_eq!(lists(), 2, "it was too large and went");
}
