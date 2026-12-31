//! The arguments for the program that runs containers.

use super::DockerShellOptions;
use crate::shell::resolve::Input;

/// The arguments that start the container of a session. It sleeps, and each shell comes in with [`exec_arguments`].
#[must_use]
pub fn run_arguments(options: &DockerShellOptions, name: &str) -> Vec<String> {
    let mut arguments = strings(&[&options.docker_binary, "run", "-d", "--rm"]);
    isolate(&mut arguments, options, name);
    arguments.extend(strings(&[&options.image, "sleep", "infinity"]));
    arguments
}

/// The arguments that run one command in a container of its own.
#[must_use]
pub fn command_arguments(options: &DockerShellOptions, name: &str, command: &str) -> Vec<String> {
    let mut arguments = strings(&[&options.docker_binary, "run", "--rm", "-i"]);
    isolate(&mut arguments, options, name);
    arguments.extend(strings(&[&options.image, &options.shell, "-c", command]));
    arguments
}

/// The arguments that start a shell in a running container. With [`Input::Argument`] the caller adds the command.
#[must_use]
pub fn exec_arguments(binary: &str, name: &str, shell: &str, input: Input) -> Vec<String> {
    let mut arguments = strings(&[binary, "exec", "-i", name, shell]);
    match input {
        Input::Argument => arguments.push("-c".to_owned()),
        Input::Session if shell == "bash" => {
            arguments.extend(strings(&["--noprofile", "--norc"]));
        }
        Input::Session => {}
    }
    arguments
}

fn isolate(arguments: &mut Vec<String>, options: &DockerShellOptions, name: &str) {
    let pids_limit = options.pids_limit.to_string();
    arguments.extend(strings(&[
        "--name",
        name,
        "--user",
        &options.user,
        "--network",
        &options.network,
        "--memory",
        &options.memory,
        "--pids-limit",
        &pids_limit,
        "--cap-drop",
        "ALL",
        "--security-opt",
        "no-new-privileges",
        "--tmpfs",
        "/tmp:rw,nosuid,nodev,size=64m",
        "--workdir",
        &options.workdir,
    ]));
    if options.read_only_root {
        arguments.push("--read-only".to_owned());
    }
    if let Some(folder) = &options.host_workdir {
        let rights = if options.mount_readonly { "ro" } else { "rw" };
        let folder = folder.display();
        arguments.push("-v".to_owned());
        arguments.push(format!("{folder}:{}:{rights}", options.workdir));
    }
    for (name, value) in &options.env {
        arguments.push("-e".to_owned());
        arguments.push(format!("{name}={value}"));
    }
    // The last one of two equal options counts, so the program can change each one of the options above.
    arguments.extend(options.unsafe_extra_run_args.iter().cloned());
}

fn strings(texts: &[&str]) -> Vec<String> {
    texts.iter().map(|&text| text.to_owned()).collect()
}
