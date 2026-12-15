# Contributing to Talkty

The active Windows project is the Rust workspace under [talkty2](talkty2). Start with the [build guide](talkty2/README.md). For a substantial feature, describe the intended workflow in an issue before submitting a patch.

## Development

- Use the portable core for audio rules, text, settings and vocabulary. Keep Windows device and UI APIs inside the Windows crate.
- Keep local speech usable without a network or account. Disclose every new network request and any potential charge.
- Keep the capture thread independent of UI, model setup, storage and network waits. Respect manual volume changes. Never send text after focus or the clipboard changes without a new user action.
- Preserve older settings and history. Treat the optional importer as a migration boundary. Do not reorder legacy model identifiers.
- Use synthetic input for tests. Never commit private history, profile files, API keys, model weights, compiler output or real recordings.

## Before opening a pull request

1. Run `cargo fmt --all --check`, `cargo clippy --locked --workspace --all-targets -- -D warnings` and `cargo test --locked --workspace` from `talkty2`.
2. Run the relevant native verification or portable tests from the build guide. Inspect changed screens. Report the OS, model, backend and behavior checked, including any limitations.
3. Update the user guide and changelog for user-facing changes. For changes to native libraries, verify source, archive and member digests, licenses and package contents.
4. Open a focused pull request against `main`. Describe the problem, the change and how you tested it.

The .NET solution is retained for 1.x compatibility. If you change it, also run `dotnet build Talkty.sln -c Release` and `dotnet test Talkty.sln -c Release` with the .NET 8 SDK. Follow the [code of conduct](CODE_OF_CONDUCT.md) and report sensitive findings through the [security policy](SECURITY.md).
