# Contributing to Yahui

Thanks for helping. Read [AGENTS.md](AGENTS.md) first: it describes the three layers (agent adapters, message protocol, GUI), how each is verified, and the boundaries every change keeps. It applies to people and coding agents alike.

## Build

Building the gateway, the Mac app, the Linux gateways and the iPhone app: [README.md](README.md#building-from-source), [apple/README.md](apple/README.md) and [apple/YahuiPhone/README.md](apple/YahuiPhone/README.md). After cloning, run `git submodule update --init` (not recursive): the gateway compiles sources from the Herdr submodules.

## Test

Run the checks for what you changed:

| Area | Command |
| --- | --- |
| Rust (gateway, client library, agent adapters, protocol) | `cd core && cargo test --workspace` (or `-p <crate>`; on macOS raise the open-file limit first: `ulimit -n 4096`) |
| Swift (Mac and shared modules) | `swift test --package-path apple/Packages/YahuiApp` (needs the two xcframeworks, see [apple/README.md](apple/README.md#building-and-testing)) |
| Chat and file viewer pages | `cd apple/Packages/YahuiApp && node --test Tests/chat/*.test.mjs Tests/viewer/*.test.mjs` with Playwright, in Chromium and WebKit ([apple/README.md](apple/README.md#building-and-testing)) |
| The device's Tailscale node (Go, `core/yahui-tailnet/go`) | `cd core/yahui-tailnet/go && go test -tags "$(grep -v '^#' build-tags.txt \| paste -sd, -)" ./...`; the end-to-end tests start a test network on loopback and run only with `YAHUI_TAILNET_E2E=1`. Building it for the app: `apple/scripts/build-tailnet.sh` (needs Go and Xcode; [apple/README.md](apple/README.md#scripts-applescripts)) |
| Field claims of the agent protocol | `node scripts/check-agent-field-claims.mjs` |
| Packaging scripts | `python3 -m unittest discover -s scripts -p 'test_*.py'` |
| Cloudflare relay Worker | `cd relay/cloudflare && node --test` (no install needed) |
| Design tokens | after editing `tokens.json`: `node scripts/generate-design-tokens.mjs` and `python3 apple/Packages/YahuiApp/Scripts/chat_assets.py`, and commit the generated files |

Tests never need a real agent, a real Herdr session of yours, or your real home directory. Adapter tests use test data under `core/yahui-agents/tests/fixtures` and `core/yahui-testrun/data`; GUI tests use constructed protocol data.

## Pull requests

- **One layer at a time.** A protocol change comes first (types, `protocol/` docs, the field claims in `protocol/agent-field-claims.json`); adapter and GUI changes follow it, preferably as separate PRs.
- **A fix comes with a test that fails before the fix.**
- **Keep the documents true.** A change to a protocol field updates `protocol/` and its field claim. A change to what an agent supports updates [the capability table](docs/03-agents/03.04-agent-capabilities.md), marking a cell "inferred" (with what happens if the guess is wrong) unless it was observed on the real agent. Design documents describe the end state; gaps go into the document's `## Current Status` ([docs/README.md](docs/README.md)).
- **Say what the PR does not prove** (for example: "not checked on the iPhone", "WebKit only").
- **No private data.** No real session content, host names, user names, home paths, addresses, credentials or team ids in code, fixtures, docs, commit messages or PR text. Use `relay.example.com`, `/Users/example`, `machine-a`.
- **No copied third-party code.** Depend on it, or keep a patch file; a bundled library records its license in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
- Keep commits focused and their messages descriptive.

## Sign-off (DCO)

Every commit must be signed off under the [Developer Certificate of Origin](https://developercertificate.org/): by adding the line

```
Signed-off-by: Your Name <you@example.com>
```

you certify that you wrote the change or otherwise have the right to submit it under the project's license. `git commit -s` adds it for you; to add it to commits already made, `git rebase --signoff <base>`.

## License

By contributing, you agree that your contributions are licensed under the [MIT License](LICENSE).
