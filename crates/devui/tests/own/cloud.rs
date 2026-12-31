//! Deployments over the server. Nothing starts: the programs are fakes.

use std::sync::Arc;

use agent_framework_devui::deploy::{DeploymentConfig, Deployments, write_dockerfile};
use agent_framework_devui::{DefinitionLoader, DevUi, Factories, Mode};
use serde_json::{Value, json};

use crate::azure::{FakeAzure, URL};
use crate::site::{Site, of_type};

const AGENT: &str = "kind: Prompt\nname: Weather\n";
const GOOD: &str = "Your container app test-app is at \
                    https://test-app.kindfield-12345.eastus.azurecontainerapps.io\n";

fn site(azure: &FakeAzure, mode: Mode) -> (Site, tempfile::TempDir) {
    let folder = tempfile::tempdir().unwrap();
    std::fs::create_dir(folder.path().join("weather")).unwrap();
    std::fs::write(folder.path().join("weather/agent.yaml"), AGENT).unwrap();
    std::fs::write(folder.path().join("flat.yaml"), AGENT).unwrap();
    let loader = DefinitionLoader::new(|_| Ok(Factories::default()));
    let deployments = Deployments::with_launcher(Arc::new(azure.clone()));
    let devui = DevUi::new().folder(folder.path(), loader).mode(mode);
    (Site::new(devui.deployments(deployments)), folder)
}

fn order(entity: &str) -> Value {
    json!({ "entity_id": entity, "resource_group": "test-rg", "app_name": "test-app" })
}

/// The events of a deployment. They end without the word `[DONE]`, as in Python.
fn events(text: &str) -> Vec<Value> {
    let events = text
        .split("\n\n")
        .filter_map(|one| one.strip_prefix("data: "));
    events
        .map(|one| serde_json::from_str(one).unwrap())
        .collect()
}

#[tokio::test]
async fn an_entity_goes_to_the_cloud_and_comes_back() {
    let azure = FakeAzure::new("test-env", GOOD, 0);
    let (site, folder) = site(&azure, Mode::Developer);
    let reply = site.post("/v1/deployments", &order("weather")).await;
    assert_eq!(reply.status, 200, "{}", reply.text);
    let events = events(&reply.text);
    let done = of_type(&events, "deploy.completed")[0];
    assert_eq!(done["url"], URL);
    assert_eq!(done["auth_token"], azure.token());
    assert!(folder.path().join("weather/Dockerfile").is_file());
    let list = site.get("/v1/deployments?entity_id=weather").await;
    // The token is in the last event and nowhere else.
    assert!(!list.text.contains(&azure.token()));
    let list = list.json();
    assert_eq!(list[0]["status"], "deployed");
    let path = format!("/v1/deployments/{}", list[0]["id"].as_str().unwrap());
    assert_eq!(site.get(&path).await.json()["url"], URL);
    assert_eq!(site.ask("DELETE", &path).await.json()["success"], true);
    assert_eq!(site.get(&path).await.status, 404);
    let calls = azure.calls.lock().unwrap();
    let last = calls.last().unwrap().join(" ");
    assert!(
        last.starts_with("az containerapp delete --name test-app"),
        "{last}"
    );
}

#[tokio::test]
async fn no_program_starts_for_a_wrong_name() {
    let azure = FakeAzure::new("test-env", GOOD, 0);
    let (site, _folder) = site(&azure, Mode::Developer);
    for (field, value) in [
        ("resource_group", "--debug"),
        ("resource_group", "a;b"),
        ("resource_group", "$(id)"),
        ("app_name", "-x-app"),
        ("app_name", "a\nb-app"),
        ("region", "--help"),
        ("ui_mode", "admin"),
    ] {
        let mut order = order("weather");
        order[field] = json!(value);
        let reply = site.post("/v1/deployments", &order).await;
        assert_eq!(reply.status, 422, "{field} {value}");
    }
    for (entity, status) in [("flat", 400), ("../weather", 404), ("unknown", 404)] {
        let reply = site.post("/v1/deployments", &order(entity)).await;
        assert_eq!(reply.status, status, "{entity}");
    }
    assert!(azure.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_user_cannot_deploy() {
    let azure = FakeAzure::new("test-env", GOOD, 0);
    let (site, _folder) = site(&azure, Mode::User);
    assert_eq!(
        site.post("/v1/deployments", &order("weather")).await.status,
        403
    );
    let own = site
        .post("/v1/entities/weather/deploy", &order("weather"))
        .await;
    assert_eq!(own.status, 403);
    assert_eq!(site.get("/v1/deployments").await.status, 403);
    assert!(azure.calls.lock().unwrap().is_empty());
}

#[test]
fn the_dockerfile_of_the_developer_stays() {
    let folder = tempfile::tempdir().unwrap();
    let file = write_dockerfile(folder.path(), Mode::User, &[]).unwrap();
    let first = std::fs::read_to_string(&file).unwrap();
    write_dockerfile(folder.path(), Mode::Developer, &[]).unwrap();
    assert_ne!(std::fs::read_to_string(&file).unwrap(), first);
    std::fs::write(&file, "FROM scratch\n").unwrap();
    write_dockerfile(folder.path(), Mode::User, &[]).unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "FROM scratch\n");
}

#[cfg(unix)]
#[test]
fn a_link_in_place_of_the_dockerfile_is_not_written() {
    let folder = tempfile::tempdir().unwrap();
    let other = folder.path().join("other");
    std::fs::write(&other, "mine").unwrap();
    std::os::unix::fs::symlink(&other, folder.path().join("Dockerfile")).unwrap();
    assert!(write_dockerfile(folder.path(), Mode::User, &[]).is_err());
    assert_eq!(std::fs::read_to_string(&other).unwrap(), "mine");
}

#[test]
fn a_config_needs_names_that_azure_knows() {
    let new = |group: &str, app: &str| DeploymentConfig::new("weather", group, app);
    assert!(new("test-rg", "test-app").is_ok());
    for (group, app) in [
        ("", "test-app"),
        ("rg.", "test-app"),
        ("rg", "ab"),
        ("rg", "a--b"),
    ] {
        assert!(new(group, app).is_err(), "{group} {app}");
    }
}

/// Writes files into the folder of the entity `weather`.
fn write(folder: &tempfile::TempDir, files: &[(&str, &str)]) {
    for (name, text) in files {
        let file = folder.path().join("weather").join(name);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }
}

#[tokio::test]
async fn no_secret_goes_into_the_image() {
    let azure = FakeAzure::new("test-env", GOOD, 0);
    let (site, folder) = site(&azure, Mode::Developer);
    let secrets = [
        (
            ".env",
            "MODEL_KEY=value-of-key\nexport OTHER=value-of-other\nDEVUI_AUTH_TOKEN=mine\n",
        ),
        (".env.production", "MODEL_KEY=value-of-key"),
        ("prod.ENV", "A=b"),
        (".git/config", "url = https://name:password@example.com"),
        ("sub/.git/HEAD", "x"),
        ("sub/server.PEM", "x"),
        ("sub/id_rsa", "x"),
        ("notes.txt", "\n-----BEGIN OPENSSH PRIVATE KEY-----\nabc"),
    ];
    write(&folder, &secrets);
    write(
        &folder,
        &[
            (
                "agent.yaml",
                "kind: Prompt\nname: Weather\ninstructions: =Env.CITY\n",
            ),
            (".dockerignore", "!.env\n"),
            ("sub/facts.md", "About a -----BEGIN PRIVATE KEY----- line."),
            ("environment.md", "x"),
        ],
    );
    let reply = site.post("/v1/deployments", &order("weather")).await;
    let events = events(&reply.text);
    let done = of_type(&events, "deploy.completed")[0];
    let (source, files) = azure.source.lock().unwrap().clone();
    let expected = [
        ".dockerignore",
        "Dockerfile",
        "agent.yaml",
        "environment.md",
        "sub/facts.md",
    ];
    assert_eq!(files.iter().collect::<Vec<_>>(), expected);
    assert!(!source.exists(), "the copy goes away");

    // The answer has the names and no value. The token is no work for the developer.
    assert_eq!(
        done["required_env_vars"],
        json!(["CITY", "MODEL_KEY", "OTHER"])
    );
    let said = of_type(&events, "deploy.progress");
    let said: Vec<&str> = said
        .iter()
        .map(|one| one["message"].as_str().unwrap())
        .collect();
    assert!(
        said[0].contains(".env, .env.production, .git, notes.txt"),
        "{said:?}"
    );
    let command = "--set-env-vars CITY=<value> MODEL_KEY=<value> OTHER=<value>";
    assert!(said.last().unwrap().ends_with(command), "{said:?}");
    for value in ["value-of", "password", "mine"] {
        assert!(!reply.text.contains(value), "{value}");
    }
    let list = site.get("/v1/deployments").await.json();
    assert_eq!(list[0]["required_env_vars"], done["required_env_vars"]);
    // Only a name that the definition reads is open to it in the cloud.
    let docker = std::fs::read_to_string(folder.path().join("weather/Dockerfile")).unwrap();
    assert!(docker.contains(r#""8080", "--env", "CITY"]"#), "{docker}");
}

#[cfg(unix)]
#[tokio::test]
async fn a_link_brings_no_secret_into_the_image() {
    use std::os::unix::fs::symlink;
    let azure = FakeAzure::new("test-env", GOOD, 0);
    let (site, folder) = site(&azure, Mode::Developer);
    write(&folder, &[(".env", "A=b"), ("data/a.txt", "x")]);
    let outside = tempfile::NamedTempFile::new().unwrap();
    let place = |name: &str| folder.path().join("weather").join(name);
    symlink(place(".env"), place("settings.txt")).unwrap();
    symlink(outside.path(), place("far.txt")).unwrap();
    symlink(place("data"), place("loop")).unwrap();
    symlink(place("nothing"), place("broken")).unwrap();
    symlink("data/a.txt", place("near.txt")).unwrap();
    let reply = site.post("/v1/deployments", &order("weather")).await;
    assert!(reply.text.contains("deploy.completed"), "{}", reply.text);
    let files = azure.source.lock().unwrap().1.clone();
    let expected = ["Dockerfile", "agent.yaml", "data/a.txt", "near.txt"];
    assert_eq!(files.iter().collect::<Vec<_>>(), expected);
}

/// The key of the model came from the environment of the developer.
#[tokio::test]
async fn the_answer_names_the_settings_of_the_clients() {
    let folder = tempfile::tempdir().unwrap();
    write(&folder, &[("agent.yaml", AGENT)]);
    let azure = FakeAzure::new("test-env", GOOD, 0);
    let loader = DefinitionLoader::new(|_| Ok(Factories::default())).settings(["OPENAI_API_KEY"]);
    let deployments = Deployments::with_launcher(Arc::new(azure.clone()));
    let devui = DevUi::new().folder(folder.path(), loader);
    let site = Site::new(devui.deployments(deployments));
    let reply = site.post("/v1/deployments", &order("weather")).await;
    let events = events(&reply.text);
    let done = of_type(&events, "deploy.completed")[0];
    assert_eq!(done["required_env_vars"], json!(["OPENAI_API_KEY"]));
}
