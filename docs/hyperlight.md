# Real virtual machines for Hyperlight

The feature `wasm` of `agent-framework-rust-hyperlight` brings `WasmRuntime`. It runs the code of a model with Python in WebAssembly, in a
virtual machine of Hyperlight. The feature is off by default, because the build and the computer need more than usual.

```rust,ignore
let runtime = WasmRuntime::new("/path/to/python-sandbox.aot");
let sandboxes = Sandboxes::new(Arc::new(runtime));
let provider = HyperlightCodeActProvider::new(sandboxes, HyperlightOptions::default())?;
```

When the file or the hypervisor is missing, the answer is an error, and the code does not run.

## The computer

| System | What it needs |
| --- | --- |
| Linux | The user of the program can open `/dev/kvm` or `/dev/mshv` for reading and writing. |
| Windows | The Windows Hypervisor Platform is on. |
| macOS | Apple silicon, and a program that is signed with the entitlement `com.apple.security.hypervisor`. |

The tests with real virtual machines ran on macOS with Apple silicon only. Linux and Windows are not tested yet.

## The guest

The guest is the file `python-sandbox.aot`. It is not in this repository. It comes from the package `hyperlight-sandbox-python-guest`
0.10.0 on PyPI. A file with the ending `.whl` is a ZIP archive, so take the file out of it and check the hash first. The version must be the
one of the crate `hyperlight-sandbox-wasm`.

| Package | SHA-256 |
| --- | --- |
| `macosx_13_0_arm64` | `94e0462dad0f2ba1397eac42f524998f2b1fe75aa5cca43b24cc7d61d692dd22` |
| `manylinux_2_28_x86_64` | `677c58dc85dfca1429e9cb0482c639139fe5af63d573d330e29572cf6cc2a529` |
| `win_amd64` | `19945bd46e2481b4836d3f89a1aff87434c78b7897d337d61f7c758097ffe326` |

The guest is a program for the processor. Hyperlight does not check where it comes from, so only the program may choose the path.

## The build

The build script of `hyperlight-wasm` builds a small system for the virtual machine. It needs:

- `clang`, and on macOS also `llvm-ar`, for example from the component `llvm-tools` of `rustup`.
- The component `rust-src`. The build script adds it with `rustup` when it is missing.
- `RUSTC_BOOTSTRAP=1`, because stable Rust builds this target only with it.
- `WIT_WORLD`, the path of the interface of the guest in its binary form. `wasm-tools` makes it from a file of the crate
  `hyperlight-sandbox-wasm`. Without the variable the crate does not compile.

On Linux, these commands run all tests with real virtual machines:

```bash
rustup component add rust-src
curl -sSLO "$(curl -s https://pypi.org/pypi/hyperlight-sandbox-python-guest/0.10.0/json | grep -o 'https://[^"]*manylinux_2_28_x86_64.whl' | head -1)"
echo "677c58dc85dfca1429e9cb0482c639139fe5af63d573d330e29572cf6cc2a529  $(ls hyperlight_sandbox_python_guest-*.whl)" | sha256sum -c - &&
  unzip -p hyperlight_sandbox_python_guest-*.whl python_guest/resources/python-sandbox.aot > /tmp/python-sandbox.aot
cargo fetch --locked
export HYPERLIGHT_GUEST=/tmp/python-sandbox.aot
cargo install --locked wasm-tools --version 1.262.0 --no-default-features --features component
export WIT_WORLD=/tmp/hyperlight-sandbox.wasm
wasm-tools component wit "$(ls ~/.cargo/registry/src/*/hyperlight-sandbox-wasm-0.10.0/wit/hyperlight-sandbox.wit | head -1)" --wasm -o "$WIT_WORLD"
RUSTC_BOOTSTRAP=1 cargo test --locked -p agent-framework-rust-hyperlight --features agent-framework-rust-hyperlight/wasm -- --test-threads 2
```

On macOS, each test program also needs a signature. A signature without an account is enough:

```bash
codesign --force --sign - --entitlements entitlements.plist <program>
```

`entitlements.plist` has the key `com.apple.security.hypervisor` with the value `true`. `CARGO_TARGET_AARCH64_APPLE_DARWIN_RUNNER` can name
a script that signs a program and runs it. Use `--test-threads 1` there, because of the first point below.

## What to know before you use it

- **One at a time on macOS.** Hyperlight 0.18 runs only one virtual machine at a moment in each process on macOS. Code in an endless loop
  keeps the other sandboxes of the process waiting until its time is over, and their time runs too. Linux has no such limit in the library.
- **Known problems in `wasmtime`.** `hyperlight-sandbox` 0.10 uses `wasmtime-wasi-http` 44 on this computer, but only to send the HTTP requests
  of the code. `hyperlight-wasm-runtime` 0.16 has `wasmtime` 36.0.18 inside of the virtual machine. Both versions have entries in the
  database of RustSec. `cargo deny check advisories` shows the ones of version 44 when the feature is on, and not the ones inside of the
  machine. Read them before you run code of strangers, and take newer versions when they come.
- **Work of this computer for the code.** While the code waits for an HTTP answer, nobody can stop the virtual machine. After the limit of
  time and 2 more seconds, the caller gets its answer, and the next run gets a new machine. The old one goes away when the request ends.
- **No sockets.** The code has `http_get` and `http_post`. A rule for a domain is for one host and one port.
