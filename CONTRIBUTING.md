# Contributing

Contributions and suggestions are welcome. There is no contributor license agreement. By sending a pull request, you agree to
license your change under Apache-2.0.

1. For a large change, open an issue first and describe the behavior you want.
2. Follow the [development guide](docs/development.md) to build and test.
3. Add an entry to `CHANGELOG.md` when users can notice the change.
4. Open a pull request and complete its checklist.

The behavior of Microsoft Agent Framework for Python is the reference. When you port a Microsoft test, keep its name, so that the
[parity report](parity/README.md) finds it. When you change a behavior on purpose, write the reason in `docs/differences.md`.

When you adapt code from another project, keep its copyright notice. Add the source and the revision to `NOTICE`.

Follow the [code of conduct](CODE_OF_CONDUCT.md). Report a security problem as [SECURITY.md](SECURITY.md) says, not in an issue.
