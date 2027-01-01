# Release guide

All public crates have the same version and go out together. `parity`, `versus`, `examples` and `agent-framework-rust-testkit` stay in the
repository (`publish = false`).

## Before each release

1. Set the new version in `Cargo.toml`: once in `[workspace.package]`, and in each entry of our crates in `[workspace.dependencies]`.
   Some crates name another one with `path` and `version` in their own `Cargo.toml`. Change these too:

   ```bash
   grep -rln 'version = "0.1.0"' Cargo.toml crates/*/Cargo.toml | xargs perl -pi -e 's/version = "0\.1\.0"/version = "0.2.0"/ if /^version|path = /'
   cargo update --workspace
   ```

2. Rename `## Unreleased` in `CHANGELOG.md` to `## 0.2.0`, and add a new empty `## Unreleased` above it. The heading has only the
   version, because the workflow looks for this line. The date goes below it: `Released on 2027-01-31.`
3. Run the tests with real servers again, on a machine with Docker and about 30 GB of free disk. Commit the new file in `parity/results`:

   ```bash
   ACCEPT_EULA=Y versus/real-servers.sh    # `Y` accepts the licence of SQL Server; without it, SQL Server is left out
   ```

   A server that fails is named in the last line, and the command ends with an error. Then look at
   [what was never proven for real](development.md#never-proven-for-real), and test what you can.
4. Merge the change into `main` and wait for the workflow `CI`.
5. Start the workflow `Release` by hand on `main` with the version, and without `publish`. It builds each package as a user gets it and
   shows what crates.io has already. It changes nothing.

## The first release

crates.io does not let a workflow make a new crate. So a person uploads the first version of each crate, with a token that has only the
scope `publish-new` and an end date:

```bash
CARGO_REGISTRY_TOKEN=<token> .github/publish.sh upload
```

crates.io takes 5 new crates at once, and then one in 10 minutes. So the first release of 73 crates takes about 11 hours. The script
waits and goes on. You can stop it and start it again: it skips what is there. The team of crates.io can raise the limit for an account
when you ask before (help@crates.io).

Then connect each crate with the workflow, so that no token is necessary any more. One crate takes these values on its page `Settings`,
part `Trusted Publishing`:

| Field | Value |
| --- | --- |
| Repository owner | `ElyzeSolutions` |
| Repository name | `agent-framework-rust` |
| Workflow filename | `release.yml` |
| Environment | `crates-io` |

For all crates, use a token with only the scope `trusted-publishing`:

```bash
.github/publish.sh list | while read -r _ name _; do
  body='{"github_config": {"crate": "'$name'", "repository_owner": "ElyzeSolutions", "repository_name": "agent-framework-rust",
    "workflow_filename": "release.yml", "environment": "crates-io"}}'
  printf 'Authorization: %s' "$TOKEN" |
    curl --fail --silent --show-error --output /dev/null --user-agent "release script" --header @- --json "$body" \
      https://crates.io/api/v1/trusted_publishing/github_configs || echo "$name failed"
  sleep 1
done
```

`curl` reads the token from its standard input. An argument of a program can be seen by the other users of the machine.

After that:

1. Make the environment `crates-io` in the settings of the repository. Give it a person who must allow each run, and the branch `main`
   as the only one.
2. Delete both tokens.
3. Switch on `Require trusted publishing for all new versions` for each crate.

## Each later release

Start the workflow `Release` on `main` with the version and with `publish`. It has three steps with separate rights:

1. `check` builds each package and compares the version with `Cargo.toml` and `CHANGELOG.md`.
2. `publish` waits for the person of the environment, gets a token of crates.io for 30 minutes and uploads the crates. crates.io takes 30
   versions at once, and then one in each minute.
3. `tag` makes the tag `v<version>` and a release on GitHub with the part of the changelog.

When `publish` stops, start the failed step again. It skips what crates.io has.

A version on crates.io stays there. `cargo yank` only stops new projects from using it. So correct a mistake with a new version.

## A new crate

It needs these parts, and a test of `crates/agent-framework-rust` checks them:

- `Cargo.toml` with a description, `documentation`, `readme`, `keywords`, `categories` and `include.workspace = true` (or a list of its own).
- `README.md` with an example. `src/lib.rs` compiles it as a test.
- Links to `LICENSE`, `NOTICE` and `licenses` of this folder. Cargo puts the files into the package.
- Our crates in `[dev-dependencies]` with a `path` and no version. Otherwise two crates can wait for each other on crates.io.
- A feature in `crates/agent-framework-rust`, unless it is a part that every agent has.

A crate that stays private has `publish = false` and a reason in the same test.

The first version of a new crate needs the steps of the first release.
