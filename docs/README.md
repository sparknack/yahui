# Yahui 文档索引

面向本项目的开发者，以及参与开发的 AI agent。目录和文件的编号就是建议的阅读顺序：新人从 `01.01` 读起，读到自己要改的模块为止。

本目录只描述设计目标和最终状态（end state），见下方[内容规则](#内容规则)。两类内容不在这里：

- **Wire 字段与示例**在 [`protocol/`](../protocol/README.md)，与本目录描述冲突时以 `protocol/` 为准。
- **单个模块的构建、运行和命令**在各模块 README 与 crate 文档：Gateway 是 Rust workspace [`core/`](../core/Cargo.toml)（`yahui-gateway`、`yahui-cli` 等 crate，命令见 [02.01](02-gateway/02.01-hub-source.md)）、[Relay](../relay/README.md)、[Apple 客户端](../apple/README.md)。

- **怎么干活**（分层职责、需求怎么拆、每层怎么验证、边界）在根目录的 [AGENTS.md](../AGENTS.md)；构建、测试和提交 PR 的要求在 [CONTRIBUTING.md](../CONTRIBUTING.md)。

## 先读这个

[00 方向性决策](00-design-decisions.md)：拓扑、三份消息协议、数据与网络的高层约定。其他文档都在它的约束之下。

## 阅读顺序

### 01 总览 — 所有人必读

| 文档 | 内容 |
| --- | --- |
| [01.01 架构与 API 定义](01-overview/01.01-architecture.md) | 组件、数据所有权、标识、传输、快照与订阅、聊天模型、命令、配对。全项目的基准文档。 |
| [01.02 非 UI 补充契约](01-overview/01.02-non-ui-contracts.md) | 架构文档之外新增的服务入口与集成约定。 |
| [01.03 产品功能与交互设计](01-overview/01.03-product-features.md) | Yahui 提供哪些功能、每项功能的交互规则，以及与设计的差距。 |
| [01.04 文件浏览契约](01-overview/01.04-files.md) | 右侧栏文件、消息文件链接与路径输入框的只读协议：范围与根、方法、原因码、上限、客户端树缓存与 FFI、路径输入框的文件夹列表。 |
| [01.05 变更（Git）契约](01-overview/01.05-changes.md) | 右侧栏 Diff 的只读协议：未提交/分支两种比较、状态与计数、两侧文本的版本化读取、补丁、变更通知、客户端 Changes 缓存与 FFI。 |
| [01.06 端口转发契约](01-overview/01.06-forwarding.md) | 消息中 localhost 链接的端口转发：forward 协议与二进制流帧、流控与上限、原因码、本机监听与端口选择、链接改写、生命周期、FFI、测量与 Relay 成本。 |
| [01.07 附件契约](01-overview/01.07-attachments.md) | 输入框附件（文件与图片）：同机引用与上传（流帧、续传、摘要校验）、绑定目标与设备的 attachment ID、各 agent 的路径写法与证据、存储与清理、上限、原因码、客户端库与 FFI、待做的 Codex 实机检查。 |
| [01.08 Workspace Group](01-overview/01.08-workspace-groups.md) | 用户自建的跨机器 workspace 分组：保存在某台机器的 source、选哪台、订阅与同步、离线只读、授权、侧边栏投影与 FFI、Mac 侧边栏筛选与选中胶囊、手机 Groups 页。 |

### 02 Gateway — Hub、Source 与管理

| 文档 | 内容 |
| --- | --- |
| [02.01 Hub 与 Source](02-gateway/02.01-hub-source.md) | 同一二进制的两种角色、同步方式、配置、常驻 native client 与推送。 |
| [02.02 损坏的 JSONL 记录](02-gateway/02.02-source-recovery.md) | 解析器如何跳过损坏记录并在轮次中给出提示。 |
| [02.03 Workspace 管理](02-gateway/02.03-workspace-management.md) | workspace/worktree 操作到 Herdr 的映射、命令与状态。 |
| [02.04 网络可观测性](02-gateway/02.04-network-observability.md) | Network Debug 窗口：各链路的测量边界、流量用途分类、隐藏自身流量与采集生命周期；按用户操作记录的延迟追踪（隐藏开关、各跳耗时、存在 hub 上）。 |
| [02.05 目录协议](02-gateway/02.05-catalog.md) | 中立的目录模型（workspace、tab、pane、terminal），以及 Herdr 与 herdr-core 两种后端的映射。 |
| [02.06 管理命令](02-gateway/02.06-management-commands.md) | 两种后端通用的目录管理命令：workspace、tab、pane、terminal、worktree，以及在 terminal 里启动 agent。 |
| [02.07 配对、设备与 hub 生命周期](02-gateway/02.07-pairing-and-devices.md) | 按钉住密钥的双向 TLS 1.3、二维码配对、设备注册表与撤销、直连地址、独立运行的 hub、手机的 Face ID 锁；每台机器自己的 hub 与直连（第 2 步）、注册表复制、路由优先级；第 3 步如何接上。 |
| [02.08 Relay](02-gateway/02.08-relay.md) | 第 3 步：机主部署在自己 Cloudflare 账号里的 Relay（Worker + Durable Object），协议、只转发密文、Relay 凭证与轮换、配置分发、批量发送、免费额度、威胁模型、部署与检查命令。 |
| [02.09 设备自己的 Tailscale 节点](02-gateway/02.09-device-tailnet.md) | iPhone 和 iPad 的 app 在进程内运行的 Tailscale 节点：它是什么、怎么拨号（`tailnet:` 候选、在竞速里的位置、路由词）、节点状态与登录、存什么发什么、构建与 C 接口、设置页、测试。 |

### 03 Agent — 会话协议与 provider

**03.01 会话**

| 文档 | 内容 |
| --- | --- |
| [03.01.01 Pane agent 协议](03-agents/03.01-session/03.01.01-agent-session-protocol.md) | ACP 覆盖范围、Yahui 扩展、Source/Hub/客户端职责、不变量。 |
| [03.01.02 能力覆盖与验收](03-agents/03.01-session/03.01.02-agent-capability-coverage.md) | 必须实现的能力族、防回归门槛、当前证据与限制。 |
| [03.01.03 实时 pane-agent 输入](03-agents/03.01-session/03.01.03-pane-agent-input.md) | 没有 native 会话记录的 agent 如何接收输入与附件。 |
| [03.01.04 Composer 后端契约](03-agents/03.01-session/03.01.04-composer-backend.md) | 输入框支持的操作、提交意图、附件。 |

**03.02 Provider**

| 文档 | 内容 |
| --- | --- |
| [03.02.01 Provider 消息与展示来源](03-agents/03.02-providers/03.02.01-provider-presentation-sources.md) | Claude、Codex、Pi 的记录类型清单与统一的持久化接口。 |
| [03.02.02 Provider 模型发现](03-agents/03.02-providers/03.02.02-provider-model-discovery.md) | `pane.model_catalog` 的作用域、各 provider 的路径、斜杠命令目录。 |

**03.03 消息表示**

| 文档 | 内容 |
| --- | --- |
| [03.03 Agent 消息表示](03-agents/03.03-message-representation.md) | 统一的时间线条目、工具调用、请求、实时状态、任务、意图与未知内容规则；由 Yahui 启动的 agent 在会话绑定前的状态；K 类型到各 agent 的映射。 |

**03.04 能力表**

| 文档 | 内容 |
| --- | --- |
| [03.04 各 agent 能力表](03-agents/03.04-agent-capabilities.md) | 每项协议能力在每个 agent 上的支持程度（完整 / 部分 / 不支持 / 未知）、实测或推断，以及推断猜错时会怎样。 |

### 04 终端

| 文档 | 内容 |
| --- | --- |
| [04.01 ClientShell 协议覆盖](04-terminal/04.01-herdr-clientshell-protocol.md) | 对照 Herdr 源码的消息清单、网格几何与宽字符、有意保留的限制。 |

### 05 Apple 客户端

| 文档 | 内容 |
| --- | --- |
| [05.04 iOS 适配](05-apple-client/05.04-ios-readiness.md) | 共享 target 在 iOS 上的平台要求，以及仍然只支持 macOS 的位置。 |

### 06 发布

| 文档 | 内容 |
| --- | --- |
| [06.01 Mac 发布](06-release/06.01-mac-release.md) | 可下载的 Mac App：包里有什么、Linux gateway 与 dmg 如何构建、用户从下载到看到 pane 的步骤。 |
| [06.02 发布说明模板](06-release/06.02-release-notes-template.md) | GitHub release 的说明文本：签名并公证的 dmg 的安装步骤，以及 ad-hoc 签名版本在 macOS 26 上的首次打开步骤。 |
| [06.03 Apple 签名](06-release/06.03-apple-signing.md) | 用自己的开发者团队签名：Mac App 的 Developer ID 签名与公证（签名配置、独立的签名 keychain），iPhone App 的开发签名与分发签名，隐私权限为何能跨版本保留。 |
| [06.04 发布流程](06-release/06.04-release-workflow.md) | 打 tag 后的 GitHub 发布：两个 job（无密钥的构建，环境 release 里的签名、公证、Sparkle 签名与 feed），发布说明文件，密钥名称，试运行。 |

## 按任务找文档

- **做新功能**：01.03 的对应小节和它的 Current Status → 该功能所属模块。
- **改聊天界面或视觉设计**：01 总览 → 05 全部 → 03.02.01（消息类型从哪来）。
- **改 Gateway 或同步逻辑**：01 总览 → 02 全部 → `protocol/`。
- **接入或调整一个 agent/provider**：01 总览 → 03 全部。
- **改终端**：01 总览 → 04 全部 → [`protocol/pane-shell.md`](../protocol/pane-shell.md)。

## 内容规则

- **只写设计目标和 end state。** 正文按“设计完成后系统是什么样”来写，不考虑当前实现到了哪一步。
- **不放过程性内容。** 实施记录、开发待办、进度清单、某一轮的交付与验证记录、日期和版本状态都不进本目录。
- **差距只写在文末。** 实现尚未匹配设计时，只允许在对应文档末尾加一个 `## Current Status` 小节，简要列出差距；没有差距就不加。差距消除后删掉对应条目。
- **未定的设计写进“待设计”。** 已确认要解决但方案未定的问题，放在对应文档 Current Status 之前的“待设计”小节；定稿后并入正文并删除该条目。
- **能画图就不写大段文字。** 结构、拓扑、时序、状态和流程用 Mermaid 图表达，文字只补充图里放不下的规则和理由。一段话超过五六行时，先考虑能否换成图、表或列表。
- **限制与非目标属于设计。** 有意不做的范围、上游（Herdr、provider）带来的限制、必须满足的验证要求写在正文里。

## 维护约定

- **方向性决策先记到 `00-design-decisions.md`。** 任何改变拓扑、协议划分、数据所有权或信任边界的决定，先更新那份文档，再改受影响的细节文档。

- **位置**：新文档放进所属模块的文件夹；一个文件夹超过约六篇时再分子文件夹。
- **编号**：编号是分级的，每一级两位数字，只在所在文件夹内连续。文件夹自己占一个编号，里面的条目在它的编号后再加一级：`03-agents/` 下是 `03.01-…`、`03.02-…`，`03.01-session/` 下是 `03.01.01-…`。新文档按它在阅读顺序中的位置取号，必要时给同一文件夹里后面的条目顺延改号。
- **链接**：文档之间用相对链接。移动或改名后，同步更新本索引和全仓库里指向它的链接。
- **索引**：每新增、移动或删除一篇文档，都要更新本文件的表格。
