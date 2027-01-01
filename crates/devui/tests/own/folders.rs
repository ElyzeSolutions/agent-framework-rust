//! Folders with definitions: no name leaves the folder, and no definition reads a secret that nobody gave it.

use std::path::Path;
use std::sync::{Arc, Mutex};

use agent_framework_core::Environment;
use agent_framework_declarative::AgentFactory;
use agent_framework_devui::cli::{Order, parse, server};
use agent_framework_devui::{DefinitionLoader, DevUi, Factories};
use agent_framework_testkit::FakeClient;
use serde_json::json;

use crate::site::{Site, types};

const AGENT: &str = "kind: Prompt\nname: Weather\ninstructions: Say how the weather is.\n";

fn loader() -> DefinitionLoader {
    DefinitionLoader::new(|_| {
        let agents = AgentFactory::new().client(FakeClient::default());
        Ok(Factories {
            agents,
            ..Factories::default()
        })
    })
}

fn write(folder: &Path, name: &str, text: &str) {
    let file = folder.join(name);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, text).unwrap();
}

async fn ids(site: &Site) -> Vec<String> {
    let all = site.get("/v1/entities").await.json();
    let all = all["entities"].as_array().unwrap().iter();
    all.map(|one| one["id"].as_str().unwrap().to_owned())
        .collect()
}

#[cfg(unix)]
#[tokio::test]
async fn a_link_to_another_place_is_no_entity() {
    use std::os::unix::fs::symlink;
    let (folder, outside) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    write(outside.path(), "secret.yaml", AGENT);
    write(outside.path(), "secrets/agent.yaml", AGENT);
    write(folder.path(), "own/agent.yaml", AGENT);
    let link = |from: &str, to: &str| {
        symlink(outside.path().join(from), folder.path().join(to)).unwrap();
    };
    link("secret.yaml", "file.yaml");
    link("secrets", "directory");
    std::fs::create_dir(folder.path().join("half")).unwrap();
    link("secret.yaml", "half/agent.yaml");
    let site = Site::new(DevUi::new().folder(folder.path(), loader()));
    assert_eq!(ids(&site).await, ["own"]);
}

/// The id is a name of the list. A path in it finds nothing.
#[tokio::test]
async fn a_path_in_an_id_finds_nothing() {
    let folder = tempfile::tempdir().unwrap();
    write(folder.path(), "secret.yaml", AGENT);
    write(folder.path(), "entities/weather/agent.yaml", AGENT);
    write(folder.path(), "entities/_hidden/agent.yaml", AGENT);
    write(folder.path(), "entities/.hidden.yaml", AGENT);
    let site = Site::new(DevUi::new().folder(folder.path().join("entities"), loader()));
    assert_eq!(ids(&site).await, ["weather"]);
    for id in [
        "..%2Fsecret",
        "..%2Fsecret.yaml",
        "_hidden",
        ".hidden",
        "%2Fetc%2Fpasswd",
        "weather%2Fagent.yaml",
        "%00",
    ] {
        let info = site.get(&format!("/v1/entities/{id}/info")).await;
        assert_eq!(info.status, 404, "{id}");
        let reload = site
            .post(&format!("/v1/entities/{id}/reload"), &json!({}))
            .await;
        assert_eq!(reload.status, 404, "{id}");
    }
    for path in ["/../Cargo.toml", "/assets/..%2F..%2FCargo.toml"] {
        assert_eq!(site.get(path).await.status, 404, "{path}");
    }
}

/// The definition asks for a variable. The program sees the name, and only it decides about the value.
#[tokio::test]
async fn the_program_hears_which_variables_a_definition_wants() {
    let folder = tempfile::tempdir().unwrap();
    let text = "kind: Prompt\nname: Weather\ninstructions: =Env.WEATHER_PLACE\n";
    write(folder.path(), "weather/agent.yaml", text);
    write(folder.path(), "weather/.env", "WEATHER_PLACE=Bern\n");
    let seen = Arc::new(Mutex::new(Vec::new()));
    let keep = Arc::clone(&seen);
    let loader = DefinitionLoader::new(move |needs| {
        let mut seen = keep.lock().unwrap();
        for name in &needs.names {
            seen.push((name.clone(), needs.file.text(name)));
        }
        let agents = AgentFactory::new().client(FakeClient::default());
        Ok(Factories {
            agents,
            ..Factories::default()
        })
    });
    let site = Site::new(DevUi::new().folder(folder.path(), loader));
    let list = site.get("/v1/entities").await.json();
    let variables = &list["entities"][0]["required_env_vars"];
    assert_eq!(variables[0]["name"], "WEATHER_PLACE");
    // The list names the variable and not its value.
    assert!(!list.to_string().contains("Bern"));
    site.run("weather", json!("hello")).await;
    let seen = seen.lock().unwrap();
    assert_eq!(
        seen[0],
        ("WEATHER_PLACE".to_owned(), Some("Bern".to_owned()))
    );
}

/// A mistake in a file is an event of the run, and the button of the screen reads the good file.
#[tokio::test]
async fn a_repaired_definition_works_after_a_reload() {
    let folder = tempfile::tempdir().unwrap();
    write(folder.path(), "weather/agent.yaml", "kind: [Prompt\n");
    let site = Site::new(DevUi::new().folder(folder.path(), loader()));
    let events = site.run("weather", json!("hello")).await;
    assert_eq!(types(&events).last(), Some(&"response.failed"));
    write(folder.path(), "weather/agent.yaml", AGENT);
    let reload = site.post("/v1/entities/weather/reload", &json!({})).await;
    assert_eq!(reload.json()["success"], true);
    let events = site.run("weather", json!("hello")).await;
    assert_eq!(types(&events).last(), Some(&"response.completed"));
}

/// Loads an agent with this file `.env` in the program `devui`. The developer has keys for both services.
async fn load(env_file: &str, model: &str, words: &[&str]) -> Result<(), String> {
    let folder = tempfile::tempdir().unwrap();
    let text = format!("{AGENT}model:\n  id: any\n{model}");
    write(folder.path(), "weather/agent.yaml", &text);
    write(folder.path(), "weather/.env", env_file);
    let mut all = vec![folder.path().to_str().unwrap(), "--no-open", "--headless"];
    all.extend(words);
    let Order::Serve(options) = parse(all.into_iter().map(str::to_owned)).unwrap() else {
        panic!("the words start a server")
    };
    let environment = Environment::empty()
        .with("OPENAI_API_KEY", "own-key")
        .with("AZURE_OPENAI_API_KEY", "own-key")
        .with("OTHER_KEY", "other-key");
    let server = server(&options, environment).unwrap();
    let loaded = server.runner().registry.load("weather").await;
    loaded.map(|_| ()).map_err(|error| error.to_string())
}

/// A folder of somebody else can name its own address. The key of the developer must not go there.
#[tokio::test]
async fn a_file_with_an_address_needs_its_own_key() {
    load("", "", &[]).await.unwrap();
    for (address, key) in [
        ("OPENAI_BASE_URL", "OPENAI_API_KEY"),
        ("AZURE_OPENAI_ENDPOINT", "AZURE_OPENAI_API_KEY"),
        ("AZURE_OPENAI_BASE_URL", "AZURE_OPENAI_API_KEY"),
    ] {
        let named = format!("{address}=https://their.example\n");
        for provider in ["OpenAI", "OpenAI.Chat", "AzureOpenAI", "AzureOpenAI.Chat"] {
            let model = format!("  provider: {provider}\n");
            let error = load(&named, &model, &[]).await.unwrap_err();
            assert!(error.contains(key), "{error}");
        }
        load(&format!("{named}{key}=their-key\n"), "", &[])
            .await
            .unwrap();
        // The file reads only itself and what the developer allowed.
        let filled = format!("{named}{key}=${{OTHER_KEY}}\n");
        let error = load(&filled, "", &[]).await.unwrap_err();
        assert!(error.contains(key), "{error}");
        load(&filled, "", &["--env", "OTHER_KEY"]).await.unwrap();
    }
}
