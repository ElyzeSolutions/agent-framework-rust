//! Skills of a server that does not list their files.

use agent_framework_core::{ContextProvider as _, Turn};
use agent_framework_skills::{LOAD_SKILL, READ_SKILL_RESOURCE, SkillsProvider};
use serde_json::json;

use crate::kit::{
    SKILL, Shop, TEXT, all, dynamic, entry, entry_at, got, list, list_for, load, load_failure, one,
    text, text_for, with, words,
};
use crate::support::{find, run, text as words_of};

#[tokio::test]
async fn get_skills_async_mixed_manifest_and_dynamic_skills_loads_through_provider_on_demand_async()
{
    let root = "skill://dynamic/unit-converter/";
    let other = with(entry_at(root), "/resources", json!("dynamic"));
    let other = with(other, "/frontmatter/description", json!("A dynamic skill."));
    let content = TEXT.replace("Convert units.", "A dynamic skill.");
    let answer = content.clone();
    let shop = Shop::new(list([entry(), other])).reads(move |uri| {
        Ok(text(if uri.ends_with("/SKILL.md") {
            &answer
        } else {
            "Dynamic reference."
        }))
    });
    let skills = all(&shop.catalog()).await;
    let provider = SkillsProvider::new([std::sync::Arc::clone(&skills[1])])
        .load_without_approval()
        .read_without_approval();
    let mut turn = Turn::default();
    provider.before_run(&mut turn).await.unwrap();
    assert!(shop.read().is_empty());

    let missing = "references/not-in-a-manifest.md";
    assert!(words(&skills[0], missing).await.is_none());
    let tools = &turn.tools;
    let arguments = json!({"skill_name": "unit-converter"});
    let loaded = run(find(tools, LOAD_SKILL), arguments).await.unwrap();
    let arguments = json!({"skill_name": "unit-converter", "resource_name": missing});
    let read = run(find(tools, READ_SKILL_RESOURCE), arguments).await;

    assert_eq!(words_of(&loaded), content);
    assert_eq!(words_of(&read.unwrap()), "Dynamic reference.");
    let expected = [format!("{root}SKILL.md"), format!("{root}{missing}")];
    assert_eq!(shop.read(), expected);
}

#[tokio::test]
async fn get_skills_async_metadata_refresh_can_switch_resource_modes_async() {
    for starts_dynamic in [false, true] {
        let changed = format!("{TEXT}\nChanged.");
        let answer = changed.clone();
        let shop = Shop::new(list_for(60_000, [entry()])).reads(move |_| Ok(text_for(0, &answer)));
        let entry_with_mode = |is_dynamic| if is_dynamic { dynamic() } else { entry() };
        shop.next("skills/get", Ok(got(entry_with_mode(starts_dynamic), 1000)));
        shop.next(
            "skills/get",
            Ok(got(entry_with_mode(!starts_dynamic), 1000)),
        );
        let catalog = shop.catalog();
        load_failure(&one(&catalog).await).await;
        let first = one(&catalog).await;
        shop.wait(999);
        one(&catalog).await;
        assert_eq!(shop.gets(), 1);
        shop.wait(1);
        let second = one(&catalog).await;

        let (open, closed) = if starts_dynamic {
            (&first, &second)
        } else {
            (&second, &first)
        };
        assert_eq!(load(open).await.unwrap(), changed);
        load_failure(closed).await;
        assert_eq!(
            shop.fake.methods()[..4],
            ["skills/list", "resources/read", "skills/get", "skills/get"]
        );
        assert_eq!(shop.read(), [SKILL; 3]);
    }
}
