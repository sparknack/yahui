<p align="center">
  <img src="design/app-icons/yahui-cursor-mac.png" alt="雅灰 Yahui" width="128">
</p>

<h1 align="center">雅灰 Yahui</h1>

<p align="center">Native <a href="#mac">Mac</a>, <a href="#iphone">iPhone</a> and <a href="#ipad">iPad</a> apps for coding agents that run in Herdr, on all of your machines.</p>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue.svg" alt="License: MIT"></a>
</p>

<p align="center"><b>English</b> | <a href="README.zh-CN.md">简体中文</a></p>

雅灰 Yahui ("Yet Another Herdr UI") is a client for [Herdr](https://github.com/herdrdev/herdr), the terminal multiplexer for coding agents. It shows the workspaces, tabs and panes of Herdr on every machine you use (your Mac, Linux servers, other Macs) in one window, and draws the coding agents in those panes as a structured chat, with a full terminal one click away. The same panes are available on the iPhone and iPad, at home or, through a relay you deploy yourself, from anywhere.

雅灰 Yahui works with the agents you already run. It does not start, wrap or take over agent processes and never modifies or restarts Herdr: it reads the agents' own session records and the pane's screen, and types into the pane the way you would.

雅灰 Yahui is an independent project. It is not affiliated with or endorsed by the Herdr project.

## Demos

https://github.com/user-attachments/assets/acb7e0f3-1097-4e2a-b00d-ed43c05a9ba1

### Mac

Start a supported agent in the terminal and Yahui opens the chat automatically. Switch between chat and terminal in each pane, or drag a pane to another tab.

![Yahui on Mac with projects and machines in the sidebar, a Claude Code chat with a formula and a table on the left, and a Codex chat above a live terminal on the right](design/screenshots/macos-workspace.png)

### iPhone

Swipe left or right on the current tab to switch tabs. Drag from the pane button and release on a pane to switch to it.

<p align="center">
  <a href="design/screenshots/iphone-chat.png"><img src="design/screenshots/iphone-chat.png" width="42%" alt="Claude Code shows a formula and a table in an iPhone chat"></a>
  <a href="design/screenshots/iphone-panes.png"><img src="design/screenshots/iphone-panes.png" width="42%" alt="The iPhone pane switcher shows the three panes of a tab and a recent workspace"></a>
</p>

### iPad

Drag a pane by its header to swap places or move it to another tab. Double-tap the header to maximize the pane or restore the split.

![Yahui on iPad with a lifted pane held over a chat and a Swap label under it, beside a live terminal](design/screenshots/ipad-move-pane.png)

## Features

- **Native apps** for macOS, iPhone and iPad (SwiftUI, macOS 26 / iOS 26 or later), sharing one Rust client library.
- **Your agents stay as they are**: 雅灰 Yahui installs nothing into an agent: no hooks, no plugins, no wrapper scripts, and no change to any agent's settings. It reads what the agent itself writes and shows, and presses the keys you would press. A session you started in a terminal works in the app as it is, and removing 雅灰 Yahui leaves nothing behind in your agents.
- **Zero telemetry**: no analytics, no usage statistics and no crash reports. 雅灰 Yahui has no server of its own: your conversations and terminals travel only between your own machines and devices, and through the relay you run if you set one up. One thing reaches your model provider by way of an agent: when Codex runs on its background server, 雅灰 Yahui connects to that server as a client named `yahui` (it starts no server and changes nothing in it), and Codex then includes that name in the requests it sends to the model provider.
- **All your machines in one sidebar**: machines, Herdr workspaces, tabs and panes. The Mac app adds Linux machines and other Macs over ssh and installs, upgrades and removes its gateway there; Herdr's saved machines can be imported.
- **Copy Herdr Address**: every workspace, tab and pane has its Herdr address (`machine-a:w1:t2:p3`) in its menu on Mac, iPad and iPhone. Paste it into a message to another agent and the two agents can talk to each other across panes and machines. A Herdr address in a chat message is a link that jumps to that pane.
- **Chat view for coding agents**: Claude Code, Codex, pi, oh-my-pi (omp), opencode and the Google Antigravity CLI (agy). Messages, tool calls and live status; send messages, steer or queue while the agent works, interrupt, answer permission requests and question forms, switch model or effort, and use the agent's command menu, as far as each agent allows. What each agent supports: [docs/03-agents/03.04-agent-capabilities.md](docs/03-agents/03.04-agent-capabilities.md).
- **Full terminal** for every pane, rendered with Ghostty's terminal library: shells and any other program get the terminal, and agent panes switch between chat and terminal.
- **Files and changes**: a read-only file tree and viewer, and the Git changes of the pane's checkout with per-file diffs, on local and remote machines. File links in messages open in the viewer.
- **Pairing and devices**: phones and other clients pair with a QR code over mutual TLS 1.3 with pinned keys, with control or read-only access, and can be revoked. The iPhone app can require Face ID.
- **Reachable from anywhere**: clients connect directly (same machine, local network, Tailscale) and fall back to an optional relay that you run, either as a Cloudflare Worker in your own account or on your own server. The relay forwards only end-to-end encrypted bytes. The iPhone and iPad app can also join your tailnet by itself (Settings › Tailscale: a Tailscale node inside the app, no VPN profile), so it reaches and pairs with machines on the tailnet without the Tailscale app running.
- **Command line**: `yahui-gateway` runs the hub, the source and the self-hosted relay; `yahui` is a command-line client of a hub.

## How it works

```mermaid
flowchart LR
    subgraph M1["each machine"]
      H1["Herdr"] --- S1["source<br/>(yahui-gateway)"]
    end
    subgraph MAC["your Mac"]
      APP["Yahui.app"] --- HUB["hub<br/>(yahui-gateway)"]
      HUB --- S0["source"] --- H0["Herdr"]
    end
    HUB -- ssh --- S1
    PHONE["iPhone / iPad"] -- "direct or relay<br/>(end-to-end TLS)" --- HUB
```

- A **source** runs next to Herdr on every machine. It reads Herdr's catalog and terminals through Herdr's own client protocol, and the agents' session records on that machine.
- A **hub** serves clients. The Mac app runs one and reaches the other machines' sources over ssh. Any machine can run a hub.
- **Clients** (the apps, the `yahui` CLI) pair with one or more hubs. Herdr and the agents' records stay the source of truth; everything the gateway keeps is a cache that can be rebuilt.

The design documents start at [docs/00-design-decisions.md](docs/00-design-decisions.md) and [docs/01-overview/01.01-architecture.md](docs/01-overview/01.01-architecture.md).

## Installation and usage

- **Mac**: download `Yahui-<version>.dmg` from [GitHub Releases](https://github.com/zhengbuqian/yahui/releases/latest), open it and drag 雅灰 Yahui to Applications. The image is signed with Developer ID and notarized; the app updates itself from later releases.
- **iPhone and iPad**: install 雅灰 Yahui through TestFlight: [testflight.apple.com/join/d1pdtvuy](https://testflight.apple.com/join/d1pdtvuy).

Or build the apps from source (below).

You need:

- A Mac with Apple silicon and macOS 26 or later for the Mac app.
- [Herdr](https://github.com/herdrdev/herdr) on every machine you want to see. 雅灰 Yahui never installs or starts Herdr.
- For other machines: Linux (x86_64 or aarch64) or Apple-silicon Macs that your Mac reaches over ssh.

Then:

1. Open 雅灰 Yahui. If Herdr runs on this Mac, choose **Add This Mac**.
2. Add other machines from **Settings › Machines › Add Machine…**: pick one of Herdr's saved machines or type `user@host`. The app installs its gateway into `~/.yahui` on that machine over ssh.
3. To use an iPhone or iPad: install the app from TestFlight (or build it: [apple/YahuiPhone/README.md](apple/YahuiPhone/README.md)), then on the Mac open Settings › Devices › **Add Device**, choose Control or Read only, and scan the code in 雅灰 Yahui on the device.
4. Optional, to reach your machines when no direct route works: Settings › Remote Access sets up a relay. Guide: [docs/guides/relay-setup.md](docs/guides/relay-setup.md). If your machines are on a tailnet, the iPhone and iPad app can join it instead: Settings › Tailscale, or the Tailscale row of its pairing screen.

The Mac app's hub keeps running after the app quits; its state is in `~/Library/Application Support/Yahui`. Install, upgrade and removal: [docs/06-release/06.01-mac-release.md](docs/06-release/06.01-mac-release.md).

## Building from source

Clone, then fetch the three Herdr submodules (Herdr's sources are compiled into the gateway):

```sh
git clone <repository URL> yahui && cd yahui
git submodule update --init      # shallow, as .gitmodules asks
```

Don't use `--recurse-submodules` or `--recursive`: they also fetch the submodules' own submodules (Ghostty's full history inside herdr-app), which the build does not use.

Prerequisites: a Mac with Apple silicon; Xcode 26 or later with the macOS SDK and the Metal toolchain (`xcrun metal`), selected as the active developer directory (`xcode-select -p` prints a path inside Xcode.app, not the Command Line Tools; otherwise `sudo xcode-select -s /Applications/Xcode.app` or `export DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer`); Rust through [rustup](https://rustup.rs); Python 3; git and curl. Node.js is needed only for the page tests and the Cloudflare relay.

**Gateway and CLI** (also builds on Linux):

```sh
cd core
cargo build --release -p yahui-gateway -p yahui-cli
ulimit -n 4096       # macOS: the relay's load tests need more open files than the default 256
cargo test --workspace
```

**The Mac app**:

```sh
apple/scripts/build-rust-apple.sh          # Rust client library -> apple/Packages/YahuiKit/YahuiFFI.xcframework
apple/scripts/build-ghosttykit.sh          # pinned Ghostty + Yahui's patches -> apple/build/GhosttyKit.xcframework
ditto apple/build/GhosttyKit.xcframework apple/Packages/YahuiApp/GhosttyKit.xcframework   # again after each rebuild
(cd core && cargo build --release -p yahui-gateway)
python3 scripts/apple-mac-package.py -c release --out build/Yahui.app --gateway core/target/release/yahui-gateway
```

`build-ghosttykit.sh` downloads its pinned zig (checked by SHA-256) and Ghostty's dependencies; it needs no Homebrew and no sudo. The result is an ad-hoc signed `build/Yahui.app` that runs on the Mac that built it.

**Linux machines**: the app uploads static Linux gateways to the Linux machines you add. Build them on Linux or on an Apple-silicon Mac (the script fetches its pinned Rust targets, Zig and cargo-zigbuild) and pass them to the packager:

```sh
scripts/build-linux-gateways.sh build/linux-gateways
python3 scripts/apple-mac-package.py -c release --out build/Yahui.app \
    --gateway core/target/release/yahui-gateway --remote-payloads build/linux-gateways
```

**More**:

- iPhone and iPad app, signed with your own Apple ID: [apple/YahuiPhone/README.md](apple/YahuiPhone/README.md)
- Apple packages, scripts and tests: [apple/README.md](apple/README.md)
- The release dmg, Developer ID signing and notarization with your own team: [docs/06-release/06.01-mac-release.md](docs/06-release/06.01-mac-release.md), [docs/06-release/06.03-apple-signing.md](docs/06-release/06.03-apple-signing.md)
- Relay (Cloudflare Worker or self-hosted): [relay/README.md](relay/README.md)

## Repository layout

| Path | What it is |
| --- | --- |
| [`core/`](core/) | Rust workspace: the gateway (`yahui-gateway`: hub, source, relay server), the `yahui` CLI, the client library and its Swift bindings (`yahui-client`, `yahui-ffi`), the agent adapters (`yahui-agents`), the protocol types, and the Herdr backends |
| [`apple/`](apple/) | Swift packages, the Mac app, the iPhone/iPad app project, Ghostty patches and the Apple build scripts |
| [`relay/`](relay/) | The relay as a Cloudflare Worker, and the kit for running it on your own server |
| [`protocol/`](protocol/) | Wire fields and examples, and the field claims of the agent protocol |
| [`docs/`](docs/) | Design documents (mostly in Chinese) and guides |
| [`scripts/`](scripts/) | Packaging, Linux gateway builds and repository checks |
| [`third_party/`](third_party/) | Herdr, herdr-core and herdr-app as submodules, and the Ghostty pin |

## Documentation

- [docs/README.md](docs/README.md): index and reading order of the design documents
- [protocol/README.md](protocol/README.md): the wire protocol
- [AGENTS.md](AGENTS.md): how the code is organized and verified (for people and coding agents)

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md).

## License

雅灰 Yahui is released under the [MIT License](LICENSE). Third-party components keep their own licenses: see [NOTICE](NOTICE) and [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md). Product names and logos of the supported agents are trademarks of their owners and are used only to identify those agents.

## Acknowledgements

- [Herdr](https://github.com/herdrdev/herdr), [herdr-core](https://github.com/herdrdev/herdr-core) and [herdr-app](https://github.com/herdrdev/herdr-app), whose protocols and sources 雅灰 Yahui builds on.
- [Ghostty](https://github.com/ghostty-org/ghostty), whose terminal library draws every terminal in 雅灰 Yahui.
