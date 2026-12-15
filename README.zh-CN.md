<p align="center">
  <img src="design/app-icons/yahui-cursor-mac.png" alt="雅灰 Yahui" width="128">
</p>

<h1 align="center">雅灰 Yahui</h1>

<p align="center">面向 Herdr 中运行的 coding agent 的 <a href="#mac">Mac</a>、<a href="#iphone">iPhone</a> 与 <a href="#ipad">iPad</a> 原生应用，覆盖你所有的机器。</p>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue.svg" alt="License: MIT"></a>
</p>

<p align="center"><a href="README.md">English</a> | <b>简体中文</b></p>

雅灰 Yahui（"Yet Another Herdr UI"）是 [Herdr](https://github.com/herdrdev/herdr)（面向 coding agent 的终端复用器）的客户端。它把你用到的每台机器（本机 Mac、Linux 服务器、其他 Mac）上 Herdr 的 workspace、tab 和 pane 放进同一个窗口，把这些 pane 里的 coding agent 显示为结构化聊天，一键即可切到完整终端。同样的 pane 也能在 iPhone 和 iPad 上使用：在家直连，或经由你自己部署的 relay 从任何地方访问。

雅灰 Yahui 接入你已经在运行的 agent。它不启动、不包装、不接管 agent 进程，也从不修改或重启 Herdr：它读取 agent 自己的会话记录和 pane 的屏幕，并像你一样向 pane 输入。

雅灰 Yahui 是独立项目，与 Herdr 项目没有隶属关系，也未获其背书。

## 操作演示

### Mac

在终端启动支持的 Agent 后，Yahui 会自动打开对话。每个窗格都能独立切换对话和终端，也可以拖到另一个标签页。

![Mac 侧栏列出三台机器，左侧窗格显示 Codex 的图片和 SVG 预览，右侧终端显示实时频谱](design/screenshots/macos-workspace.png)

https://github.com/user-attachments/assets/d22c212d-f930-4dd8-be62-fe8a893ee278

### iPhone

在顶部标签上左右滑动，切换标签页。从窗格按钮滑到想看的窗格，松手即可切换。

<p align="center">
  <a href="design/screenshots/iphone-chat.png"><img src="design/screenshots/iphone-chat.png" width="42%" alt="iPhone 上的 Codex 对话显示表格和 Swift 代码"></a>
  <a href="design/screenshots/iphone-panes.png"><img src="design/screenshots/iphone-panes.png" width="42%" alt="iPhone 窗格切换器并排列出 Codex 和 Shell"></a>
</p>

https://github.com/user-attachments/assets/d88a8f35-d284-4a5e-8ab0-e8e1ef6ce600

### iPad

按住窗格标题拖动，可以交换位置或移到另一个标签页。双击标题放大窗格，再双击恢复分屏。

![iPad 分屏显示流程图、公式和终端频谱，右侧窗格已打开「移到标签页」菜单](design/screenshots/ipad-move-pane.png)

https://github.com/user-attachments/assets/1c9e33aa-8eb4-4a64-a526-2a283421767b

## 功能

- **原生应用**：macOS、iPhone 和 iPad（SwiftUI，macOS 26 / iOS 26 及以上），共用一个 Rust 客户端库。
- **不改动你的 agent**：雅灰 Yahui 不往 agent 里装任何东西：没有 hook，没有插件，没有包装脚本，也不改任何 agent 的设置。它读取 agent 自己写下和显示的内容，按你会按的键。你在终端里启动的会话可以直接在应用里使用；卸载雅灰 Yahui 后，agent 里不会留下任何东西。
- **零遥测**：没有统计分析，没有使用数据上报，也不上传崩溃报告。雅灰 Yahui 没有自己的服务器：你的对话和终端内容只在你自己的机器和设备之间传输，设置了 relay 时经过你自己运行的那个 relay。
- **所有机器在同一个侧边栏**：机器、Herdr 的 workspace、tab 和 pane。Mac 应用经 ssh 添加 Linux 机器和其他 Mac，并在那里安装、升级和卸载它的 gateway；可以导入 Herdr 已保存的机器。
- **coding agent 的聊天视图**：Claude Code、Codex、pi、oh-my-pi（omp）、opencode 和 Google Antigravity CLI（agy）。显示消息、工具调用和实时状态；在每个 agent 允许的范围内发送消息、在 agent 工作时 steer 或排队、中断、回答权限请求和问题表单、切换模型或 effort、使用 agent 的命令菜单。各 agent 的支持程度见 [docs/03-agents/03.04-agent-capabilities.md](docs/03-agents/03.04-agent-capabilities.md)。
- **完整终端**：每个 pane 都可以用 Ghostty 的终端库渲染为终端；shell 和其他程序直接显示终端，agent pane 可以在聊天和终端之间切换。
- **文件与变更**：只读的文件树和查看器，以及 pane 所在 checkout 的 Git 变更与逐文件 diff，本机和远程机器都支持。消息中的文件链接在查看器中打开。
- **配对与设备**：手机和其他客户端扫二维码配对，使用钉住密钥的双向 TLS 1.3，可授予控制或只读权限，可撤销。iPhone 应用可以要求 Face ID。
- **随处可达**：客户端优先直连（同一台机器、局域网、Tailscale），直连不可达时使用可选的、由你自己运行的 relay：部署在你自己 Cloudflare 账号里的 Worker，或你自己的服务器。relay 只转发端到端加密的字节。iPhone 和 iPad 应用还可以自己加入你的 tailnet（Settings › Tailscale：应用内置的 Tailscale 节点，不安装 VPN 配置），不开 Tailscale 应用也能连接 tailnet 里的机器并与之配对。
- **命令行**：`yahui-gateway` 运行 hub、source 和自托管 relay；`yahui` 是 hub 的命令行客户端。

## 工作方式

```mermaid
flowchart LR
    subgraph M1["每台机器"]
      H1["Herdr"] --- S1["source<br/>(yahui-gateway)"]
    end
    subgraph MAC["你的 Mac"]
      APP["Yahui.app"] --- HUB["hub<br/>(yahui-gateway)"]
      HUB --- S0["source"] --- H0["Herdr"]
    end
    HUB -- ssh --- S1
    PHONE["iPhone / iPad"] -- "直连或 relay<br/>(端到端 TLS)" --- HUB
```

- **source** 在每台机器上与 Herdr 并排运行。它通过 Herdr 自己的客户端协议读取目录和终端，并读取这台机器上 agent 的会话记录。
- **hub** 为客户端服务。Mac 应用自带一个 hub，经 ssh 连接其他机器上的 source。任何机器都可以运行 hub。
- **客户端**（各应用、`yahui` CLI）可以配对一个或多个 hub。Herdr 和 agent 的记录始终是真相源；gateway 保存的内容都是可以重建的缓存。

设计文档从 [docs/00-design-decisions.md](docs/00-design-decisions.md) 和 [docs/01-overview/01.01-architecture.md](docs/01-overview/01.01-architecture.md) 读起。

## 安装与使用

- **Mac**：从 [GitHub Releases](https://github.com/zhengbuqian/yahui/releases/latest) 下载 `Yahui-<版本>.dmg`，打开后把雅灰 Yahui 拖到“应用程序”。安装包用 Developer ID 签名并经过公证；应用会从之后的版本自动更新。
- **iPhone 和 iPad**：通过 TestFlight 安装雅灰 Yahui：[testflight.apple.com/join/d1pdtvuy](https://testflight.apple.com/join/d1pdtvuy)。

也可以从源码构建（见下文）。

需要：

- 运行 Mac 应用：Apple 芯片的 Mac，macOS 26 或更高版本。
- 每台想看到的机器上都装有 [Herdr](https://github.com/herdrdev/herdr)。雅灰 Yahui 从不安装或启动 Herdr。
- 其他机器：你的 Mac 能经 ssh 访问的 Linux（x86_64 或 aarch64）或 Apple 芯片的 Mac。

然后：

1. 打开雅灰 Yahui。如果这台 Mac 上运行着 Herdr，选择 **Add This Mac**。
2. 在 **Add Machine…**（或 Settings › Machines）添加其他机器：从 Herdr 已保存的机器中选一台，或输入 `user@host`。应用经 ssh 把它的 gateway 安装到那台机器的 `~/.yahui`。
3. 在 iPhone 或 iPad 上使用：先从 TestFlight 安装应用（或自行构建：[apple/YahuiPhone/README.md](apple/YahuiPhone/README.md)），然后在 Mac 上打开 Settings › Devices › **Add Device**，选择 Control 或 Read only，在设备上的雅灰 Yahui 里扫码。
4. 可选：直连不可达时也要访问你的机器，在 Settings › Remote Access 设置 relay。指南：[docs/guides/relay-setup.md](docs/guides/relay-setup.md)。如果你的机器在 tailnet 里，iPhone 和 iPad 应用也可以改为自己加入：Settings › Tailscale，或配对页面上的 Tailscale 一行。

Mac 应用退出后，它的 hub 继续运行；状态保存在 `~/Library/Application Support/Yahui`。安装、升级和卸载见 [docs/06-release/06.01-mac-release.md](docs/06-release/06.01-mac-release.md)。

## 从源码构建

克隆后拉取三个 Herdr submodule（gateway 会编译 Herdr 的源码）：

```sh
git clone <仓库地址> yahui && cd yahui
git submodule update --init      # 按 .gitmodules 的设置浅克隆
```

不要用 `--recurse-submodules` 或 `--recursive`：它们还会拉取这几个 submodule 自己的 submodule（herdr-app 里 Ghostty 的完整历史），构建用不到。

前置条件：Apple 芯片的 Mac；Xcode 26 或更高版本，带 macOS SDK 和 Metal 工具链（`xcrun metal`），并且是当前的开发者目录（`xcode-select -p` 显示的是 Xcode.app 里的路径，而不是 Command Line Tools；否则执行 `sudo xcode-select -s /Applications/Xcode.app`，或 `export DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer`）；通过 [rustup](https://rustup.rs) 安装的 Rust；Python 3；git 和 curl。只有页面测试和 Cloudflare relay 需要 Node.js。

**Gateway 与 CLI**（也可以在 Linux 上构建）：

```sh
cd core
cargo build --release -p yahui-gateway -p yahui-cli
ulimit -n 4096       # macOS：relay 的负载测试需要的打开文件数超过默认的 256
cargo test --workspace
```

**Mac 应用**：

```sh
apple/scripts/build-rust-apple.sh          # Rust 客户端库 -> apple/Packages/YahuiKit/YahuiFFI.xcframework
apple/scripts/build-ghosttykit.sh          # 固定版本的 Ghostty + Yahui 的补丁 -> apple/build/GhosttyKit.xcframework
ditto apple/build/GhosttyKit.xcframework apple/Packages/YahuiApp/GhosttyKit.xcframework   # 每次重新构建后再复制一次
(cd core && cargo build --release -p yahui-gateway)
python3 scripts/apple-mac-package.py -c release --out build/Yahui.app --gateway core/target/release/yahui-gateway
```

`build-ghosttykit.sh` 会下载固定版本的 zig（校验 SHA-256）和 Ghostty 的依赖，不需要 Homebrew，也不需要 sudo。产物是 ad hoc 签名的 `build/Yahui.app`，可以在构建它的 Mac 上运行。

**Linux 机器**：应用会把静态链接的 Linux gateway 上传到你添加的 Linux 机器。在 Linux 或 Apple 芯片的 Mac 上构建它们（脚本自己获取固定版本的 Rust target、Zig 和 cargo-zigbuild），再交给打包脚本：

```sh
scripts/build-linux-gateways.sh build/linux-gateways
python3 scripts/apple-mac-package.py -c release --out build/Yahui.app \
    --gateway core/target/release/yahui-gateway --remote-payloads build/linux-gateways
```

**更多**：

- iPhone 和 iPad 应用，用你自己的 Apple ID 签名：[apple/YahuiPhone/README.md](apple/YahuiPhone/README.md)
- Apple 侧的 package、脚本和测试：[apple/README.md](apple/README.md)
- 发布用的 dmg，以及用你自己的团队做 Developer ID 签名和公证：[docs/06-release/06.01-mac-release.md](docs/06-release/06.01-mac-release.md)、[docs/06-release/06.03-apple-signing.md](docs/06-release/06.03-apple-signing.md)
- Relay（Cloudflare Worker 或自托管）：[relay/README.md](relay/README.md)

## 仓库结构

| 路径 | 内容 |
| --- | --- |
| [`core/`](core/) | Rust workspace：gateway（`yahui-gateway`：hub、source、relay 服务端）、`yahui` CLI、客户端库及其 Swift 绑定（`yahui-client`、`yahui-ffi`）、agent 适配层（`yahui-agents`）、协议类型，以及 Herdr 后端 |
| [`apple/`](apple/) | Swift package、Mac 应用、iPhone/iPad 应用工程、Ghostty 补丁和 Apple 构建脚本 |
| [`relay/`](relay/) | 作为 Cloudflare Worker 的 relay，以及在自己服务器上运行它的套件 |
| [`protocol/`](protocol/) | wire 字段与示例，以及 agent 协议的字段归类 |
| [`docs/`](docs/) | 设计文档（主要是中文）和指南 |
| [`scripts/`](scripts/) | 打包、Linux gateway 构建和仓库检查 |
| [`third_party/`](third_party/) | 作为 submodule 的 Herdr、herdr-core 和 herdr-app，以及 Ghostty 的版本固定 |

## 文档

- [docs/README.md](docs/README.md)：设计文档的索引和阅读顺序
- [protocol/README.md](protocol/README.md)：wire 协议
- [AGENTS.md](AGENTS.md)：代码如何分层、如何验证（写给人和 coding agent）

## 参与贡献

见 [CONTRIBUTING.md](CONTRIBUTING.md)。

## 许可证

雅灰 Yahui 以 [MIT 许可证](LICENSE) 发布。第三方组件保留各自的许可证，见 [NOTICE](NOTICE) 和 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。所支持 agent 的产品名和标志是其所有者的商标，仅用于标识这些 agent。

## 致谢

- [Herdr](https://github.com/herdrdev/herdr)、[herdr-core](https://github.com/herdrdev/herdr-core) 和 [herdr-app](https://github.com/herdrdev/herdr-app)：雅灰 Yahui 建立在它们的协议和源码之上。
- [Ghostty](https://github.com/ghostty-org/ghostty)：雅灰 Yahui 里的每个终端都由它的终端库绘制。
