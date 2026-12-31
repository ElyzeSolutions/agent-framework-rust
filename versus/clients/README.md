# Official clients

This check lets the official Python packages talk to the servers of this framework. The tests of the crates compare JSON that we wrote
ourselves. Here the reader is the client that other people use.

| Package | Talks to |
| --- | --- |
| `openai` | Responses, Conversations and Chat Completions in `hosting-openai` |
| `mcp` | `hosting-mcp`, over HTTP and over standard input and output, with the new and the old handshake |
| `a2a-sdk` | the server in `a2a`, with both bindings |

The agent of `a2a` also talks to a server that is made with `a2a-sdk`.

All of it runs on this computer, at `127.0.0.1`. It needs no key and no internet: a scripted model is behind the agents. Its first word
says what it does, for example `weather Bern` or `fail`. See `src/model.rs`.

## Run it

It needs [uv](https://docs.astral.sh/uv/). `python/uv.lock` fixes all versions, and uv loads them at the first run. `cargo test` does not
run this check.

```bash
cargo run -p versus-clients                       # all tests
cargo run -p versus-clients -- run -k approval    # the arguments of pytest
cargo run -p versus-clients -- serve              # only start the servers
```

The exit code is 0 when all is good, 1 when a test failed and 2 when the check itself cannot work.

When a test finds a fault of a server, correct the server and write a test in Rust for it.
