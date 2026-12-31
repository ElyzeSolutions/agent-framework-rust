//! Virtual machines from the crate `hyperlight-sandbox-wasm`.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use anyhow::{Context as _, anyhow};
use hyperlight_sandbox::{
    DirPerms, FilePerms, FilesystemLimits, GuestSandbox, HttpMethod, InterruptHandle, MethodFilter,
    SandboxBuilder, Snapshot, ToolRegistry,
};
use hyperlight_sandbox_wasm::{Wasm, WasmComponentSandbox};
use tokio::runtime::{Builder, Handle, Runtime};

use super::{
    AllowedDomain, Guest, HostTools, Interrupt, RunResult, Sandbox, SandboxError, SandboxLimits,
    SandboxRuntime, SandboxSetup,
};

const _: () = assert!(
    option_env!("WIT_WORLD").is_some(),
    "The feature `wasm` needs the variable WIT_WORLD at build time. docs/hyperlight.md says how to set it."
);

/// Runs a component of WebAssembly in a virtual machine of Hyperlight. It needs KVM or MSHV on Linux, the platform for virtual machines of
/// Windows, or macOS on Apple silicon with a program that is signed for `com.apple.security.hypervisor`.
#[derive(Debug, Clone)]
pub struct WasmRuntime {
    guest: Guest,
}

impl WasmRuntime {
    /// Uses this component, for example `python-sandbox.aot`. The file is code that runs in the sandbox, so take it from a place that you
    /// trust. No file is searched for.
    pub fn new(module_path: impl Into<PathBuf>) -> Self {
        let guest = Guest {
            module: None,
            module_path: Some(module_path.into()),
            ..Guest::default()
        };
        Self { guest }
    }

    fn open(&self, setup: &SandboxSetup) -> anyhow::Result<Machine> {
        let module = self.guest.module_path.as_deref();
        let module = module.and_then(|path| path.to_str());
        let mut builder = SandboxBuilder::new()
            .module_path(module.context("the path of the component is no text")?)
            .with_tools(registry(&setup.tools, &setup.host))
            .filesystem_limits(files(&setup.limits)?);
        if let Some(bytes) = setup.limits.heap_bytes {
            builder = builder.heap_size(bytes);
        }
        if let Some(bytes) = setup.limits.stack_bytes {
            builder = builder.stack_size(bytes);
        }
        if let Some(input) = &setup.input {
            builder = builder.input_dir(input);
        }
        if let Some(output) = &setup.output {
            let folders = DirPerms::READ | DirPerms::MUTATE;
            builder = builder.output_dir(output, folders, FilePerms::READ | FilePerms::WRITE);
        }
        let mut sandbox = builder.guest(Wasm).build()?;
        for domain in &setup.domains {
            sandbox.allow_domain(domain.target(), methods(domain)?)?;
        }
        Ok(Machine {
            interrupt: Arc::new(Stop {
                machine: sandbox.interrupt_handle()?,
                timers: Timers::default(),
            }),
            sandbox,
            saved: None,
        })
    }
}

impl SandboxRuntime for WasmRuntime {
    fn guest(&self) -> Guest {
        self.guest.clone()
    }

    fn start(&self, setup: SandboxSetup) -> Result<Box<dyn Sandbox>, SandboxError> {
        let module = self.guest.module_path.as_deref();
        if !module.is_some_and(std::path::Path::is_file) {
            let text = "the component for the sandbox is no file";
            return Err(SandboxError::Unavailable(text.to_owned()));
        }
        // The library reads each rule as an address.
        if let Some(domain) = setup.domains.iter().find(|it| !it.target().contains("://")) {
            let text = format!("the rule for '{}' has no scheme", domain.target());
            return Err(SandboxError::NeedsAddresses(text));
        }
        match self.open(&setup) {
            Ok(machine) => Ok(Box::new(machine)),
            Err(error) => {
                let text = format!("{error:#}");
                Err(if text.contains("No Hypervisor was found") {
                    SandboxError::Unavailable(text)
                } else {
                    SandboxError::Failed(text)
                })
            }
        }
    }
}

struct Machine {
    interrupt: Arc<Stop>,
    sandbox: hyperlight_sandbox::Sandbox<Wasm>,
    saved: Option<Snapshot<<WasmComponentSandbox as GuestSandbox>::SnapshotData>>,
}

impl Sandbox for Machine {
    fn interrupt(&self) -> Arc<dyn Interrupt> {
        Arc::clone(&self.interrupt) as Arc<dyn Interrupt>
    }

    // An interrupted run is an error of the library too. The caller knows that it asked for the end.
    fn run(&mut self, code: &str) -> Result<RunResult, SandboxError> {
        // The library makes the timers of the code here, and it panics without a runtime.
        let timers = self.interrupt.timers.handle();
        let timers = timers.map_err(|error| SandboxError::Failed(error.to_string()))?;
        let _timers = timers.enter();
        let result = self.sandbox.run(code).map_err(|error| failed(&error))?;
        // The library gives this number when it broke itself.
        if result.exit_code == -1 {
            return Err(SandboxError::Failed(result.stderr));
        }
        Ok(RunResult {
            is_success: result.exit_code == 0,
            stdout: result.stdout,
            stderr: result.stderr,
        })
    }

    fn save(&mut self) -> Result<(), SandboxError> {
        self.saved = Some(self.sandbox.snapshot().map_err(|error| failed(&error))?);
        Ok(())
    }

    fn restore(&mut self) -> Result<(), SandboxError> {
        let saved = self.saved.as_ref();
        let saved = saved.ok_or_else(|| SandboxError::Failed("nothing was saved".to_owned()))?;
        self.sandbox.restore(saved).map_err(|error| failed(&error))
    }
}

struct Stop {
    machine: InterruptHandle,
    timers: Timers,
}

impl Interrupt for Stop {
    fn kill(&self) -> bool {
        let is_ended = self.machine.kill();
        if !is_ended {
            // The code can wait for a timer, and the library waits for it on this computer, where nobody can stop it.
            self.timers.end();
        }
        is_ended
    }
}

/// The timers of one machine. A wait for one of them ends with an error when they end.
#[derive(Default)]
struct Timers(Mutex<Option<Runtime>>);

impl Timers {
    /// New timers when the last ones ended.
    fn handle(&self) -> std::io::Result<Handle> {
        let mut timers = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(runtime) = &*timers {
            return Ok(runtime.handle().clone());
        }
        let mut runtime = Builder::new_multi_thread();
        runtime.worker_threads(1).enable_time();
        let runtime = runtime.thread_name("hyperlight-timers").build()?;
        Ok(timers.insert(runtime).handle().clone())
    }

    fn end(&self) {
        let runtime = self.0.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(runtime) = runtime {
            runtime.shutdown_background();
        }
    }
}

impl Drop for Timers {
    // A normal drop of a runtime is not allowed in an async task.
    fn drop(&mut self) {
        self.end();
    }
}

fn failed(error: &anyhow::Error) -> SandboxError {
    SandboxError::Failed(format!("{error:#}"))
}

fn registry(names: &[String], host: &HostTools) -> ToolRegistry {
    let mut registry = ToolRegistry::new();
    for name in names {
        let (tool, host) = (name.clone(), host.clone());
        // The framework checks the arguments against the schema of the tool.
        registry.register_unvalidated(name, move |arguments| {
            let answer = host.call(&tool, arguments);
            answer.map_err(|failure| anyhow!("{}: {}", failure.kind, failure.message))
        });
    }
    registry
}

fn files(limits: &SandboxLimits) -> anyhow::Result<FilesystemLimits> {
    FilesystemLimits::new(
        limits.max_output_file_bytes,
        limits.max_output_total_bytes,
        limits.max_output_files,
    )
}

fn methods(domain: &AllowedDomain) -> anyhow::Result<MethodFilter> {
    let Some(methods) = domain.methods() else {
        return Ok(MethodFilter::Any);
    };
    let methods = methods.iter().map(|method| method.parse::<HttpMethod>());
    Ok(MethodFilter::Only(methods.collect::<anyhow::Result<_>>()?))
}
