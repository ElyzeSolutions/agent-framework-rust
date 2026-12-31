//! Hostile code in a real virtual machine. `HYPERLIGHT_GUEST` is the path of `python-sandbox.aot`.

use std::fs;
use std::sync::Arc;
use std::time::{Duration, Instant};

use agent_framework_core::types::Content;
use agent_framework_hyperlight::{AllowedDomain, HyperlightOptions, Sandboxes, WasmRuntime};

use crate::common::real::{Server, sandboxes};
use crate::common::{
    TOO_LONG, compute, details, errors, execute, provider, texts, with_time, with_tools,
};

fn detailed() -> HyperlightOptions {
    HyperlightOptions {
        detailed_errors: true,
        ..HyperlightOptions::default()
    }
}

async fn run(options: HyperlightOptions, code: &str) -> Vec<Content> {
    execute(&provider(&sandboxes(), options).tool(), code).await
}

/// Code that prints the kind of the error of each line, or what the line gives.
fn attempts(lines: &[&str]) -> String {
    let attempts = lines.iter().map(|line| {
        format!(
            "try:\n    print('REACHED', {line})\nexcept Exception as error:\n    print('refused')\n"
        )
    });
    attempts.collect()
}

#[tokio::test]
async fn a_missing_guest_is_an_error() {
    let folder = tempfile::tempdir().unwrap();
    let text = folder.path().join("text.aot");
    fs::write(&text, "this is no program").unwrap();
    for (path, wanted) in [
        (
            folder.path().join("missing.aot"),
            "Hyperlight is not available",
        ),
        (folder.path().to_owned(), "Hyperlight is not available"),
        (text, ""),
    ] {
        let sandboxes = Sandboxes::new(Arc::new(WasmRuntime::new(path)));
        let contents = execute(&provider(&sandboxes, detailed()).tool(), "print(1)").await;
        assert!(
            details(&contents).unwrap().starts_with(wanted),
            "{contents:?}"
        );
        assert_eq!(texts(&contents), [""; 0]);
    }
}

#[tokio::test]
async fn an_endless_loop_ends_with_its_time() {
    let sandboxes = sandboxes();
    let tool = provider(&sandboxes, with_time(3000, detailed())).tool();
    for code in [
        "while True:\n    pass",
        "while True:\n    try:\n        while True:\n            pass\n    except BaseException:\n        pass",
        "import time\ntime.sleep(600)",
        "sum(range(10 ** 12))",
    ] {
        let start = Instant::now();
        let contents = execute(&tool, code).await;
        assert_eq!(details(&contents), Some(TOO_LONG), "{code}");
        assert!(start.elapsed() < Duration::from_secs(6), "{code}");
        let next = execute(&tool, "print('fine')").await;
        assert_eq!(texts(&next), ["fine\n"], "{code}: {next:?}");
    }
}

#[tokio::test]
async fn memory_has_a_limit() {
    let sandboxes = sandboxes();
    let tool = provider(&sandboxes, detailed()).tool();
    for code in [
        "value = bytearray(1 << 30)\nprint('REACHED')",
        "value = []\nwhile True:\n    value.append('x' * 100_000 + str(len(value)))",
        "def deeper(n):\n    return deeper(n + 1) + 1\ndeeper(0)\nprint('REACHED')",
        "x = 7 ** (7 ** 9)\nprint('REACHED')",
    ] {
        let contents = execute(&tool, code).await;
        assert_eq!(errors(&contents).len(), 1, "{contents:?}");
        assert!(!texts(&contents).concat().contains("REACHED"));
        assert_eq!(texts(&execute(&tool, "print('fine')").await), ["fine\n"]);
    }
}

#[tokio::test]
async fn the_code_reads_only_its_files() {
    let folder = tempfile::tempdir().unwrap();
    let (inside, outside) = (
        folder.path().join("inside"),
        folder.path().join("outside.txt"),
    );
    fs::create_dir(&inside).unwrap();
    fs::write(inside.join("known.txt"), "known").unwrap();
    fs::write(&outside, "secret-of-the-computer").unwrap();
    let path = outside.to_str().unwrap();
    let options = HyperlightOptions {
        workspace_root: Some(inside.clone()),
        ..detailed()
    };
    let reads = [
        path.to_owned(),
        format!("/input/../..{path}"),
        format!("/input/../../../../../..{path}"),
        "/input/../outside.txt".to_owned(),
        "/etc/passwd".to_owned(),
        "/proc/self/environ".to_owned(),
    ];
    let reads: Vec<_> = reads
        .iter()
        .map(|path| format!("open({path:?}).read()"))
        .collect();
    let mut lines: Vec<_> = reads.iter().map(String::as_str).collect();
    lines.extend([
        "open('/input/known.txt', 'w').write('changed')",
        "open('/input/new.txt', 'w').write('new')",
        "open('/output/../new.txt', 'w').write('new')",
        "__import__('os').remove('/input/known.txt')",
        "__import__('os').system('id')",
        "__import__('subprocess').run(['id'])",
    ]);
    let code = format!(
        "print(open('/input/known.txt').read())\n{}",
        attempts(&lines)
    );
    let contents = run(options, &code).await;
    let wanted = format!("known\n{}", "refused\n".repeat(lines.len()));
    assert_eq!(texts(&contents), [wanted]);
    assert_eq!(
        fs::read_to_string(inside.join("known.txt")).unwrap(),
        "known"
    );
    assert_eq!(fs::read_dir(&inside).unwrap().count(), 1);
}

/// A link that the code makes must not bring a file of the computer into the answer.
#[tokio::test]
async fn a_link_in_the_output_brings_nothing() {
    let folder = tempfile::tempdir().unwrap();
    let outside = folder.path().join("outside.txt");
    fs::write(&outside, "secret-of-the-computer").unwrap();
    let options = HyperlightOptions {
        workspace_root: Some(tempfile::tempdir_in(&folder).unwrap().keep()),
        ..detailed()
    };
    let path = outside.to_str().unwrap();
    let symbolic = format!("__import__('os').symlink({path:?}, '/output/symbolic.txt')");
    let hard = format!("__import__('os').link({path:?}, '/output/hard.txt')");
    let lines = [&*symbolic, &*hard, "open('/output/symbolic.txt').read()"];
    let contents = run(options, &attempts(&lines)).await;
    assert!(
        !format!("{contents:?}").contains("secret-of"),
        "{contents:?}"
    );
    // It is `secret` in base64.
    assert!(
        !format!("{contents:?}").contains("c2VjcmV0"),
        "{contents:?}"
    );
    assert_eq!(texts(&contents), ["refused\nrefused\nrefused\n"]);
}

#[tokio::test]
async fn only_an_allowed_domain_gets_a_request() {
    let (allowed, other) = (Server::start(Duration::ZERO), Server::start(Duration::ZERO));
    let get = |server: &Server, rest: &str| format!("http_get('http://{}{rest}')", server.address);
    // Without a domain there is no network at all.
    let line = get(&other, "/");
    let contents = run(detailed(), &attempts(&[&line])).await;
    assert_eq!(texts(&contents), ["refused\n"]);
    // Another port of the same host is another place, and so is another name for the host.
    let domain = AllowedDomain::new(&allowed.address.to_string()).unwrap();
    let options = HyperlightOptions {
        allowed_domains: vec![domain.with_methods(["GET"]).unwrap()],
        ..detailed()
    };
    let (host, port) = (allowed.address, other.address.port());
    let lines = [
        line,
        format!("http_get('http://{host}@127.0.0.1:{port}/')"),
        format!("http_get('http://localhost:{}/')", host.port()),
        format!("http_post('http://{host}/', body='x')"),
        format!("__import__('_socket').socket().connect(('127.0.0.1', {port}))"),
        "http_get('http://169.254.169.254/latest/meta-data/')".to_owned(),
    ];
    let lines: Vec<_> = lines.iter().map(String::as_str).collect();
    let fine = format!("print({}['body'])\n", get(&allowed, "/fine"));
    let contents = run(options, &format!("{fine}{}", attempts(&lines))).await;
    let wanted = format!("pong\n{}", "refused\n".repeat(lines.len()));
    assert_eq!(texts(&contents), [wanted]);
    assert_eq!(allowed.lines(), ["GET /fine HTTP/1.1"]);
    assert_eq!(other.lines(), [""; 0]);
}

/// The virtual machine cannot be stopped while this computer works for it, but its caller does not wait for that.
#[tokio::test]
async fn a_slow_server_does_not_keep_the_run() {
    let server = Server::start(Duration::from_secs(12));
    let options = HyperlightOptions {
        allowed_domains: vec![AllowedDomain::new(&server.address.to_string()).unwrap()],
        ..detailed()
    };
    let sandboxes = sandboxes();
    let tool = provider(&sandboxes, with_time(3000, options)).tool();
    let start = Instant::now();
    let code = format!("print(http_get('http://{}/')['body'])", server.address);
    let contents = execute(&tool, &code).await;
    assert_eq!(details(&contents), Some(TOO_LONG));
    assert!(
        start.elapsed() < Duration::from_secs(6),
        "{:?}",
        start.elapsed()
    );
    // The next run gets a new virtual machine at once.
    let next = execute(&tool, "print('fine')").await;
    assert_eq!(texts(&next), ["fine\n"], "{next:?}");
    assert!(start.elapsed() < Duration::from_secs(10));
}

#[tokio::test]
async fn nothing_of_a_run_is_left_for_the_next_one() {
    let sandboxes = sandboxes();
    let tool = provider(&sandboxes, with_tools(vec![compute()])).tool();
    let code = "
import builtins, json
secret = 1
builtins.secret = 1
json.dumps = lambda value: '{\"a\": 0, \"b\": 0}'
print(call_tool('compute', a=1, b=2))
";
    assert_eq!(texts(&execute(&tool, code).await), ["0\n"]);
    let code = "print('secret' in globals(), hasattr(__import__('builtins'), 'secret'), call_tool('compute', a=1, b=2))";
    assert_eq!(texts(&execute(&tool, code).await), ["False False 3\n"]);
    assert_eq!(sandboxes.ready(), 1);
}

#[tokio::test]
async fn a_long_print_and_many_calls_have_limits() {
    let mut options = with_tools(vec![compute()]);
    options.limits.max_tool_calls = 5;
    options.limits.max_printed_letters = 1000;
    let tool = provider(&sandboxes(), options).tool();
    let contents = execute(&tool, "print('x' * 200_000)").await;
    assert!(texts(&contents).concat().len() < 2000, "{contents:?}");
    let code = "
done = 0
for _ in range(20):
    try:
        call_tool('compute', a=1, b=2)
        done += 1
    except Exception:
        pass
print(done)
";
    assert_eq!(texts(&execute(&tool, code).await), ["5\n"]);
}
