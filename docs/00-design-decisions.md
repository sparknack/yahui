# 方向性决策

这里记录 Yahui 的高层决策。它们约束所有其他文档和实现：与这里冲突的设计要么改掉，要么先改这里。每条只写结论和一句理由，细节在所链接的文档里。

## 项目由五块组成

1. **拓扑**：source、hub、客户端各自是什么，谁连谁。
2. **消息协议**：三份相互独立的协议，见下文。
3. **GUI**：展示与交互。
4. **适配层**：source 把 Herdr、各 agent 的原生记录和 ACP 转成统一协议，并把客户端的意图转回各 agent 的原生动作。
5. **身份、信任与生命周期**：配对、授权、密钥、版本升级、部署、推送。

## 拓扑

```mermaid
flowchart LR
    subgraph 客户端["客户端（只是 GUI）"]
      P["手机"]
      M["桌面 App"]
    end
    subgraph 主机A["主机 A"]
      HA["hub（薄）"] --- SA["source"] --- BA["Herdr / herdr-core"]
    end
    subgraph 主机C["主机 C"]
      HC["hub（薄）"] --- SC["source"] --- BC["Herdr / herdr-core"]
    end
    SD["source @ D"] --- BD["Herdr / herdr-core"]
    P <-->|"配对"| HA
    P <-->|"配对"| HC
    M <-->|"配对"| HA
    HA <-->|"SSH"| SD
    HC <-->|"SSH"| SD
```


- **Source 拥有一台机器的一切。** 每个运行 Herdr 或 herdr-core 的用户账户有一个常驻的 source。它监听后端、解析会话、持有缓存、命令 journal、写门和终端连接。“机器”指一台主机上的一个用户账户。
- **Source 默认同时服务这台机器的 Herdr 和 herdr-core，各一个会话。** Herdr 是它的默认会话，herdr-core 是 `hc` 自己会用的会话（`HC_SESSION`，否则 `default`）。没装或没运行的后端什么都不显示、不报错；之后才启动的，不重启 source 就会出现。用户只添加机器，不选后端：后端是机器上的事实，不是设置。详见 [02.01](02-gateway/02.01-hub-source.md)。
- **Hub 很薄。** Hub 只做设备认证、机器列表和转发，不解析、不缓存业务数据、不记录命令。任意机器都可以运行 hub。
- **客户端只是 GUI；Mac App 自带一个 hub，但 hub 不跟随 App。** App 包里带 gateway。打开 App 时若 hub 未运行就启动它（独立进程，不是 App 的子进程），版本不同就换成 App 自带的版本；退出 App 时 hub 和它的机器连接照常运行。设置里的 Hub 页可以停止/启动，可选“登录时启动”（每用户 LaunchAgent，默认关）。永远没有菜单栏图标。Hub 始终在用户自己目录里的本机 socket 上服务 App（目录 0700、socket 0600）；网络端口只在机主打开“允许设备连接”后才监听。详见 [02.07](02-gateway/02.07-pairing-and-devices.md)。
- **设备凭证是设备自己的密钥对。** 所有路径（局域网、Tailscale，以后的 Relay 字节流）都用同一层端到端通道：TLS 1.3 双向认证，hub 证书按配对时得到的指纹钉住，设备用自己的 P-256 密钥证明身份；hub 只保存设备公钥，取代原来的 bearer token。配对靠 Mac 上显示的二维码：里面只有地址、hub 指纹和一次性配对码（几分钟过期、只能用一次、关闭窗口即作废），没有长期秘密。局域网和 Tailscale 是同一种“可直连地址”，不做特殊处理。
- **手机直连每台机器（第 2 步）。** 每台经 ssh 添加的机器在 `~/.yahui` 里运行自己的 hub（自己的身份指纹），接受 Mac 复制过去的设备注册表（只有公钥、权限和撤销，按 revision 追平）；权限由每台机器自己检查。Mac 把每台机器的直连地址和指纹作为机器目录告诉设备。路由优先级：直连机器，其次经 Mac，然后（第 3 步）经 Relay 的同样两种。设备端口只绑定私有地址和 Tailscale 地址，永不绑定公网地址，也没有这样的设置；未注册的密钥在 TLS 握手内就被拒绝。
- **Relay 由机主部署在自己的 Cloudflare 账号里（第 3 步）。** 先实现 Cloudflare Worker + 单个 Durable Object（以后可自建；“Relay 就是一个地址加一个访问凭证”，普通服务器也能实现同一协议）。一条命令部署，Yahui 从不持有 Cloudflare 凭证；一个 Relay 服务全部机器和设备，可选。Relay 只转发密文：内层仍是同一条钉住指纹的 TLS。访问凭证由 Mac 生成，Worker 只存其 SHA-256，在触碰 Durable Object 之前拒绝陌生请求；凭证只授权使用 Relay，经 ssh 随注册表发给机器，只在设备配对并认证之后经加密通道发给它（claim 结果、hello）；配对码里没有任何长期秘密，所以配对必须走直连（同一网络或 Tailscale），可在 Mac 上轮换。每条设备会话一对 WebSocket（不做多路复用），使用 WebSocket Hibernation；Relay 路径上合并 8 ms 内的写入。见 [02.08](02-gateway/02.08-relay.md)。
- **移动端可以自己加入 tailnet（可选）。** iPhone 和 iPad 的 app 在自己的进程里运行一个 Tailscale 节点（Tailscale 的 `tsnet` 库：用户态的 WireGuard 和网络栈，不装 VPN 配置，不用 Network Extension），只用来拨 hub 已经广播的 tailnet 地址。它是直连层里多一种拨号方式：上面仍是同一条钉住指纹的 TLS，hub 不变，也分不出区别。用户在设置里打开并用自己的 Tailscale 账号登录；节点是 tailnet 里一台独立的设备，不接受任何入站连接，设备上除 Yahui 到 hub 的连接外没有流量经过它，也只拨自己 tailnet 里的节点。库的日志上传和端口映射在编译时去掉。节点的密钥按 Tailscale 自己的格式存在 app 的数据目录里（不进备份），这是设备上唯一不在 Keychain 里的秘密。Mac 没有这个节点，沿用系统的 Tailscale；本项目仍然不安装、登录或修改系统的 Tailscale。理由：机器在 tailnet 里时，移动端不开系统 VPN、不部署 Relay 也能直连。详见 [02.09](02-gateway/02.09-device-tailnet.md)。
- **本机 socket 上的连接就是机主。** 文件权限即凭证：通过它连接、且对端 uid 与 hub 相同的进程得到 control 权限，不需要邀请或密钥，也只有它能配对、撤销设备和开关网络监听；TCP 连接永远拿不到这份信任，仍需已配对设备的密钥（iPhone、iPad）。
- **一切按系统用户划分。** Yahui 里的一台机器 = 主机 + 系统用户；“这台 Mac”就是当前登录用户的 Herdr。每个用户只支持 Herdr 的默认 session（`<config dir>/herdr.sock`），没有 session 界面。
- **App 的 hub 能看到的机器，是用户在 App 里添加的机器。** 这台 Mac（本地 bridge）和经用户自己的 ssh 添加的机器（BatchMode，从不询问或保存密码、密钥；gateway 上传到远端 `~/.yahui/` 并随 App 版本自动更新，只重启 Yahui 自己的进程）。独立运行的 hub 仍沿用 Herdr client 的机器发现。
- **客户端可以配对多个 hub，看到的是并集。** Hub 之间不互相转发。授权以整个 hub 为单位。
- **身份全局且确定。** 机器身份由 source 生成；机器之下的实体 ID 由 source 确定性推导。经任何 hub 看到的同一对象 ID 相同，重启和清缓存不改变 ID。

详见 [架构 §2.4](01-overview/01.01-architecture.md) 和 [Hub 与 Source](02-gateway/02.01-hub-source.md)。

## 消息协议：三份，互不混用

```mermaid
flowchart LR
    C["客户端 GUI"]
    H["hub<br/>认证 · 按机器路由 · 不翻译"]
    S["source"]
    B1["Herdr"]
    B2["herdr-core"]
    A["agent 原生记录 / ACP"]
    C <-->|"目录"| H
    C <-->|"agent 会话"| H
    C <-->|"终端"| H
    H <-->|"同一套消息"| S
    S <-->|"后端自己的协议"| B1
    S <-->|"后端自己的协议"| B2
    S <-->|"适配层"| A
```


| 协议 | 管什么 | 要点 |
| --- | --- | --- |
| **目录** | 机器、runtime、workspace、tab、pane、布局 | 按机器划分，revision 由 source 给出；Herdr 是结构的唯一权威 |
| **Agent 会话** | 一个 terminal 里的 agent 和它绑定的会话：消息、工具、计划、权限请求、配置、用量、输入 | 以 ACP 为基础，加上与 agent 无关的 Yahui 扩展 |
| **终端** | TUI 的画面与输入 | 沿用 Herdr 官方客户端的模型，hub 只转发 |

- **不把一份协议的内容塞进另一份。** 工作区和 tab 布局不属于 agent 会话；终端帧不进目录；聊天内容不走终端。
- **客户端 GUI 只处理这三份协议。** 它不认识 Claude、Codex、Pi 的原生格式，也不直接连 Herdr。
- **Source 直接讲这三份协议，hub 按机器路由，不做翻译。** 客户端到 hub、hub 到 source 是同一套消息。
- **三份协议各自有版本，分别协商。** 加字段和能力不升版本；每个组件支持当前和上一个版本，升级顺序没有要求。

### 目录协议

- **Terminal 是一等实体。** Agent、状态、聊天绑定、写门和 TUI 属于 terminal；pane 只是布局里引用它的一个位置。命令和终端视图以 terminal 为目标。
- **模型对两种后端通用**：workspace → tab → 布局树 → pane，外加 terminal。Herdr 直接提供这些对象；herdr-core 只有 terminal，排布来自 herdr-app 保存在 core 里的文档，source 是它的对等客户端。
- **Pane 可以不含终端，terminal 可以不在 pane 里。** 不认识的面板显示占位；子 agent 归在父终端下，其余进“未放置”。
- **目录只含共享状态。** 焦点、选择、缩放属于每个客户端。用户对 tab 和 terminal 的静音也是共享状态，由 source 加进目录，不来自后端（见下面的“静音”）。
- **Worktree 不是实体**，分组由客户端从仓库信息计算。
- **按能力开放管理操作**，不按后端名称分支。两种后端共用一套[管理命令](02-gateway/02.06-management-commands.md)。
- **命令是意图，结果看目录。** 客户端不根据命令响应自行修改本地目录。

详见 [目录协议](02-gateway/02.05-catalog.md)。

### Agent 会话协议

- **Source 做双向转换。** 原生适配器和 ACP 适配器都在 source 里：向上把各种来源转成统一协议，向下把客户端的统一意图转成对应 agent 的原生动作。
- **按能力开放，不按品牌。** 每个会话带一份精确的能力清单，界面按它开放操作。Provider 名称只是来源信息。
- **观察不等于控制。** 从原生历史读到的审批、队列或子会话记录，不产生对它们的操作权限。
- **会话跟随：已决定，暂缓实现；第一版在进程启动时绑定。** 第一版：聊天绑定 agent 进程启动时的会话，在该进程存活期间不变；退出再启动 agent（新进程）就是新的绑定、新的会话。TUI 内切换会话（`/clear`、`/new`、`/resume`、分叉、回退）第一版不跟随，聊天仍显示进程启动时的会话；唯一的例外是共享后台服务上的 Codex：能归到恰好一个终端的切换跟过去（见下面“共享后台服务上的 agent”）。已决定、等聊天界面跑通后再做的跟随：TUI 内切换后聊天界面换到新会话，所有有原生适配的 agent 都做。除了共享后台服务上的 Codex（切换的跟随和按键匹配的改绑，见下），用户确认会话是第一版里唯一的换绑：绑定进程同时持有别的会话、Yahui 分不清输入进哪一个时（`session_moved`、`session_unclear`），用户可以让 Yahui 用 agent 自己的命令（Codex `/status`）问它当前会话，Yahui 只在它说出的 ID 恰好是该进程持有、有记录的会话时把终端绑到这个会话；这次确认在进程持有的会话不变、终端里没出现菜单或选择器时有效，否则回到按进程持有的会话判断（03.03 §2.1）。
  - 各 agent 的信号：Claude 用它为每个进程写的记录文件（旧实现已有）；Codex 用进程持有的会话文件和锁，可选让用户把会话 ID 放进终端标题作为精确信号；其余 agent 的信号还要逐个补调研。
  - 切换时：换成新会话历史并标分隔；旧会话的草稿留在本地、不投递到新会话；旧会话挂着的请求标为失效。
  - 是否由界面发起切换（列出历史会话、续接、新建）未定；会话列表可从磁盘建出。
- **Yahui 作为第二个客户端连到用户自己的 agent 后台服务，客户端名 `yahui`。** 终端里的 agent 进程用的是本机的后台服务时（Codex），source 为每个这样的 agent home 开一条连接（经服务的 Unix 控制 socket 的 WebSocket），只用来知道哪个终端显示哪个线程、线程在工作还是在等用户、线程名。能调用的只有握手、已加载的线程列表、单个线程和线程最新的一轮；不订阅，不回答服务发来的请求，发消息、停止和回答仍然按键。Yahui 从不启动服务、不改 agent 的配置、不调用任何会写的方法。连接前核对：socket 属于这个用户（或是指向这个用户私有目录里的链接），终端的 agent 进程自己就是这个服务的客户端，服务的版本是认识的；不满足时（TUI 内嵌的服务、连到远端的 TUI、没有服务、不认识的版本）一切照旧。信任边界的变化：服务把最近一个初始化的客户端的名字放进它发往模型 provider 的每个请求的 `user-agent` 里，TUI 自己的回合也一样，直到另一个客户端再初始化；Yahui 连上后，用户的模型请求里就带着 `yahui`，用户文档写明这一点。Yahui 从不第一个初始化：每次初始化前（重连也一样）都确认这个 home 已经有一个 TUI 是这个服务的客户端，所以请求的 originator 和线程记录里的客户端仍是 TUI 的。不采用：用 TUI 自己的客户端名连接（向 provider 谎报客户端）；启动 Yahui 自己的服务，或改 agent 的配置让它说出会话（那不是用户自己的设置）。理由：只有服务知道线程的状态和切换，读它不需要往 agent 里装任何东西。详见 [03.03 §2.1](03-agents/03.03-message-representation.md)。
- **共享后台服务上的 agent：终端显示哪个会话，由服务的证据和 Yahui 自己的按键决定；推断的绑定在下一次按键发送时纠正。** 进程不持有会话记录时（Codex 连到本机的后台服务，记录和锁都在服务进程里），服务加载的线程列表、最新的记录、工作目录单独都不算证据。证明是：TUI 启动参数里的会话 ID（`argv_resume`）；Yahui 按下提交键后恰好一个线程转为工作、它最新一轮的用户消息就是打进去的文字（`keystroke`）；用户在会话面板上的确认（`session_panel`，补救项 `verify_session`，界面按补救项开放，不按 agent 名分支）。推断是：进程的启动时间和目录对上新线程的创建时间和目录，并且在这个服务所有未绑定的 TUI 里只有这一个候选（`server_start`）；TUI 里的 `/new`、`/fork`、`/resume` 能归到恰好一个终端（`fork`、`switch`）。推断的绑定照样显示聊天、照样发消息：发送都经按键进终端，文字只进终端正在显示的会话；Yahui 的每一次按键发送都做按键匹配，匹配出的线程不是绑定的那个时，终端改绑到它，聊天跟过去。两个以上候选时是 `identity_ambiguous`，用面板确认。绑定之后输入前不再打开面板：每次输入前复查要求空输入框，停止、回答和坚持发送都做不成，每条消息还多约 1 秒。Yahui 启动的这种 agent 由 launch 打进去的第一条消息按按键匹配绑定，什么都不多输入；没有服务路径时（服务版本不认识、查不到对端），退回到按记录找以这条消息开头的会话（`launch_prompt`，推断）和这一轮结束后的自动确认。第一条消息是在终端里打的（没经过 launch）时，终端还没绑定、agent 的一轮结束后按记录找一次：启动之后、同一目录、有用户消息、没有绑在别的终端上（有服务路径时还要是服务加载着的线程）的会话恰好一个就绑定（同样是 `launch_prompt`，推断），否则不绑、不输入任何东西，下一轮结束再找。接受的代价：推断错了的绑定在下一次从 Yahui 按键发送之前显示别的会话；归不到一个终端的切换不移动任何东西，也等下一次按键发送纠正；没有服务路径时，TUI 里 `/new`、`/resume` 之后从聊天发的消息进了新会话，聊天仍显示原来的会话，直到用户再确认一次。这些绑定都记在 source 的状态目录里，source 重启后同一进程仍是那个终端的 agent、会话记录还在时恢复，否则丢弃。详见 [会话确认](../protocol/agent-session-verification.md)。
- **在终端里运行的 agent 与协议驱动的 agent 功能一致。** 不论 pane 里的 agent 是原本就有的还是由 Yahui 创建的，聊天界面都可读可写。TUI 里的审批、提问、计划审批没有外部应答通道时，Yahui 代用户向终端按键应答：按键前先读终端屏幕，确认当前对话框与界面显示的请求一致，不一致就不按、提示去终端处理。每个 agent 需要各自的对话框识别逻辑。
- **Yahui 凭自己的判断不发的消息，用户可以坚持发送（Send anyway）。** 打字前的屏幕检查（输入框里有草稿、开着菜单、认不出的画面、Herdr 报告 blocked、状态未知、记录说需要登录）是 Yahui 对屏幕和状态的解读，可能错，也可能落后于 agent 的新版本；被它拦下的消息，界面提供 Send anyway，确认后带 `force` 重发一条新命令：跳过这些检查，直接粘贴文字并按提交键，草稿不清除、文字接在草稿后面。这是用户明确选择绕过一道安全检查，确认框要说清楚。绑定检查永远不绕过：文字只会送到聊天显示的那个会话，否则不输入。对话框的应答、停止、steer、取回排队消息不能强制。界面按字段（`overridable`）判断，不按原因词。详见 [Agent 消息表示 §9](03-agents/03.03-message-representation.md)。
- **Yahui 在新的 shell 里启动 agent，方式和用户自己输入一样。** 新建 workspace、tab、pane 时（或对一个空闲的 shell 选 Start Agent…）选一个 agent，Yahui 在那个 shell 里输入该 agent 自己的命令。
  - Herdr 上用 `agent start`，名字由 Yahui 起：agent 种类名，重名加序号（`claude`、`claude-2`），Herdr 自己的界面里也显示这个名字。herdr-core 上往 shell 里输入同样的命令。
  - 只加单次启动的参数（YOLO 模式的参数、跳过会挡住启动的升级提示的参数）。不设环境变量，不改 agent 的配置文件。
  - 启动状态挂在 terminal 上（`Terminal.launch`），不挂在会话上：启动时还没有会话。所有设备看到同一个状态，一台设备回答了，其他设备上的卡片也消失。会话绑定后启动状态清掉，之后和其他 agent 一样。
  - agent 启动时自己的确认框（信任目录、YOLO 模式的警告）在聊天页面里问用户，Yahui 不替用户同意。每个确认框都带一个退出的选项：agent 退出，terminal 回到 shell。登录、首次运行的设置和认不出的画面交给终端。
  - 能启动哪些 agent，由那台机器的 source 在启动 pane 用的同一种 shell 里查找命令得出（alias 和函数也算）；没装的不出现在选择里。
  - 由 Yahui 启动的 agent，从新建起就显示聊天页面。
- **其他已定。** 推送通知带 agent 名和项目名。请求的结局从会话记录里读出来渲染（允许、拒绝、取消等），不新增跨设备共享状态，不显示是哪台设备回答的；在别处回答的请求在本机就是普通的结局行。暂不做整段对话导出。暂不允许向子 agent 发消息，子 agent 面板只读。
  - 不加 Continue 按钮：停止或达到长度上限后，用户想继续就自己发消息（Herdr 也不处理）。
  - 不提供任何会结束 agent 进程的操作，包括 Force stop。唯一的例外是启动时的确认框：用户选了退出，结束的是刚由 Yahui 启动、还没有会话的 agent。
  - Live Activity 推后。端口转发不在范围内。暂不做"显示隐藏上下文"。
  - 草稿：应用重启后保留草稿文字，不保留排队中的消息。
  - 超大内容按字节分档：≤32 KB 全部显示，≤1 MB 显示头尾，≤10 MB 只给全屏查看器，更大或二进制只给下载。
  - 会话跟随与原生解析的顺序：先 Claude、Codex、pi/omp；其余 agent 在聊天界面跑通后逐个加。
  - [Pane agent 输入](03-agents/03.01-session/03.01.03-pane-agent-input.md) 写的是旧实现持续探测 pane 当前会话（跨 `/clear`、续接、重启）；与本条不一致处已在该文档开头标为被取代，发送以 [Agent 消息表示 §9](03-agents/03.03-message-representation.md) 为准。
  - 待办：herdr-core 后端的后台 tab 视图保持连接（现在只有 Herdr 后端支持；herdr-core 后端不提供隐藏视图，客户端照旧关闭后台 tab 的视图），用到 herdr-core 机器时再做。
- **扩展保持与 agent 无关。** ACP 没有覆盖的语义（送达结果未知、历史分页、compaction、recap、完成记录、context 用量）用通用扩展表达，不出现某个 agent 专用的字段。

详见 [Agent 会话协议](03-agents/03.01-session/03.01.01-agent-session-protocol.md)。统一的消息表示见 [Agent 消息表示](03-agents/03.03-message-representation.md)，启动 agent 见其中 §2.2。

### 终端协议

- **所有 pane 的 TUI 走同一条路径**（Herdr 的 ClientShell），不按 agent 分类区别对待。
- **视图的单位是 tab，每个视图一条原生连接**，由 source 代开；在后端看来每个视图就是一个官方 client。焦点、尺寸和多端共存用后端自己的规则，包括“打开视图就会取得该 tab 的尺寸控制”。
- **两种视图模式，跟随后端。** Herdr 是渲染模式：server 渲染，客户端只显示，输入是语义事件，由 Herdr 编码。herdr-core 是流模式：客户端的仿真器收原始字节流，并自己编码输入。Yahui 不把一种模式硬转成另一种。
- **终端输出里的链接不可信，客户端只做三种打开。** http、https、mailto 交给这台设备的默认浏览器（或邮件 App）；远程机器的回环地址（http、https、ws、wss）经端口转发打开；路径和 `file:` 链接在终端所在机器上按 `files.resolve` 解析，在只读的文件查看器里打开，从不交给系统按文件类型打开。其他 scheme 不打开，只能复制；主机前带用户名的 http、https 链接不打开；含看不见的字符（控制、格式、行和段落分隔符及其他默认可忽略的码位）的链接不打开；超过 2,048 个 Unicode 标量的文字不算链接。打开前目标都能看到，显示的就是打开的：链接只解析一次，显示和打开都用这一次的结果，结果到之前不显示链接的任何文字；显示目标时主机总是完整的。Mac 和 iPad 指针按住 ⌘ 悬停时显示，触摸的链接菜单以目标为标题。理由：链接的文字和目标可以不同（OSC 8），远程终端里的路径和 localhost 指的是那台机器，而 Yahui 的打开发生在另一台设备上。

详见 [架构 §11](01-overview/01.01-architecture.md)。

## 数据与写入

- **真相源有三个**：结构以 Herdr 为准，对话内容以 agent 的会话记录为准，用户写的数据（Workspace Group、账户用量设置、静音）和 workspace 最近显示的时间以保存它的 source 为准（见下面几节）。Yahui 的一切缓存都可以删除重建，不做归档。
- **不侵入现有运行。** 不替换 agent 的进程和启动方式，不修改或重启 Herdr。不往 agent 里安装 hook、插件或包装脚本，不改 agent 的设置：权限请求和提问靠读 agent 的会话记录和屏幕发现，靠按键回答，agent 改了界面就改读取器，不换成 hook。由 Yahui 启动的 agent 用的也是 agent 自己的命令，和用户在 shell 里输入的一样。
- **Source 在每种后端面前都是一个普通客户端。** 它使用后端自己的协议、约定和冲突规则，不发明第二套机制，也不修改后端：在 Herdr 面前是一个官方 client，在 herdr-core 面前与 herdr-app 并列，读写同一份文档、遵守同样的标签约定。Yahui 的各个客户端在后端眼里只是这一个实例。
- **结果未知就查询，绝不自动重发。** 命令的幂等记录在执行它的 source 上，经任何 hub 都能查。
- **写门只管经 Yahui 提交的命令**，不声称独占 pane；TUI 输入等同于用户直接键入。

### Workspace Group

用户自己建的 workspace 分组（侧边栏的分组按钮），跨机器、跨设备共享。它和账户用量设置、静音（下面两节）是 Yahui 仅有的三份由用户写、不从 Herdr 或会话记录派生的数据。

```mermaid
flowchart LR
    subgraph MA["机器 Mac A"]
      SP["source<br/>state/groups.json"]
    end
    HA["Mac B 的 app hub"] -->|"ssh"| SP
    HP["Mac A 的 app hub"] -->|"本机"| SP
    MH["Mac A 的 machine hub"] -->|"本机"| SP
    AppB["Mac B 上的 App"] --> HA
    AppA["Mac A 上的 App"] --> HP
    Phone["手机"] --> HP
    Phone -.->|"直连"| MH
```

- **分组存在某一台机器的 source 里，不存在 hub 里。** 每台机器的 source 都能保存分组（state store 里的 `groups.json`，不随清缓存删除）。“管理分组的 hub”指的就是保存分组的那台机器。理由：hub 保持很薄、不存业务数据；任何能到达这台机器的路径（这台机器自己的 app hub 和 machine hub、别的 Mac 经 ssh、手机直连或经 Relay）到达的都是同一个 source，所以不需要 Mac 之间互相配对，也不需要 hub 之间转发。
- **每个分组属于一台机器，客户端看到的是并集。** 客户端对每台能到达、支持 `groups` 协议的机器各订阅一份分组，并集显示；一个分组的修改只写到它所在的机器。新建分组放在客户端的“新分组的位置”：默认是能到达的机器里已有分组最多的那台（相同时按机器顺序），一个分组都没有时是第一个 hub 自己所在的机器（Mac 上就是这台 Mac）；可在设置里改。
- **成员是 `machine_id + workspace_id`。** 一个分组可以包含任何机器的 workspace。存分组的 source 不校验成员，ID 对它是不透明的。客户端只显示它能看到的成员（成员所在机器在它的机器列表里、目录里有这个 workspace），点开时走那台机器当前的路由。
- **授权跟随机器。** 能读一台机器目录的设备就能读它上面的分组；只有 control 设备能改，hub 按方法检查，source 再按转发来的权限检查一次。分组里只有名字和不透明的 ID，暴露面与这台机器的目录相同。
- **同步是快照加订阅。** 每次修改后，source 把完整的分组列表推给所有订阅者（经任何 hub）。写操作都是幂等的集合操作；结果未知时不自动重发，以随后到达的快照为准。
- **离线时只读。** 保存分组的机器从所有路径都到不了时，客户端显示最后一次同步的分组（内存里，以及客户端本地的缓存文件，冷启动也能显示）并标为离线，暂停编辑；成员 workspace 照常走各自的路由打开。重新连上后取新快照，恢复编辑。没有离线修改队列。
- **成员不自动清理。** 关掉的 workspace 留在分组里但不显示；用户可以在分组的菜单里一次移除已关闭的成员。

详见 [Workspace Group](01-overview/01.08-workspace-groups.md) 和 [protocol/workspace-groups.md](../protocol/workspace-groups.md)。

### 账户用量

Claude Code、Codex、Antigravity CLI、Grok Build 的订阅额度（账户用量），每个 agent 由用户选定的一台机器读取，读取用第三方 CLI tokscale（MIT）。

- **每个 agent 只在一台机器上读，从不换到别的机器。** 设置里每个 agent 选一台机器（或关闭）和刷新间隔（默认 10 分钟）。那台机器离线、或读取失败时，显示的是那台机器的状态，不拿别的机器的读数顶替；换了机器之后，显示的读数来自新机器。理由：不同机器可能登录不同账户，顶替会让人把别的账户的额度当成自己的。
- **设置是一份文档，每个 source 存一份副本，revision 最高的生效。** 文档写着每个 agent 由哪台机器读、间隔多少，以及 tokscale 的版本。客户端把整份文档写到它能到达的每台机器；看到某台机器的副本比它知道的最新的旧（改设置时那台机器离线），就把最新的写过去。每个 source 只执行指派给自己的那几项。理由：指派要在被指派的机器离线时也能知道，客户端才能显示“离线”而不去找别的机器；source 之间不互相连接，hub 不存业务数据，所以副本由客户端带过去。
- **读取由 source 按间隔自己安排，不由客户端拉。** 没有客户端连着时也照常读，所以连上就看到新的读数，几台设备也不会为同一个间隔各跑一次。tokscale 一次返回所有 provider，一次运行顺带回答 60 秒内也要读的其他 agent；每个 agent 仍按自己的间隔。
- **凭据不离开机器，只有读数离开。** tokscale 读的是这台机器上各 agent 自己 CLI 已经登录的凭据（Codex 的 auth 文件、Claude Code 存在 keychain 里的登录、agy 和 Grok 的本地登录），Yahui 不发起浏览器登录，也不读、不传这些凭据。读数里可以带账户的显示名（e-mail），只用来给用户看。
- **信任边界：source 下载并运行一个第三方程序。** tokscale 不随 Yahui 打包（保持 app 小）。source 只在有 agent 指派给本机时，从 npm registry 下载设置里固定的那个版本的本平台包，下载内容按 registry 元数据里的 SHA-512（`dist.integrity`）校验通过才写盘，以新文件改名覆盖旧文件的方式装到 Yahui 自己的数据目录，不删除任何东西。它以 source 的用户身份运行，能读这个用户能读的一切，所以信任它等于信任 npm 上这个包的发布者和 registry 本身：校验只防传输中被改，不防发布者。版本由用户固定，不自动跟随最新：设置里显示每台机器装的版本和 registry 上最新的版本，由用户点更新，更新就是改设置里的固定版本，各 source 随之下载。
- **代理。** 为此发出的所有请求（registry 元数据、包）和 tokscale 进程都走这台机器的系统代理；tokscale 进程从环境变量 `HTTPS_PROXY`、`HTTP_PROXY`、`ALL_PROXY`、`NO_PROXY` 拿到它。配置了代理而代理失败时就失败，不改走直连。
- **一种显示。** 侧边栏底部的用量条：有指派的 agent 只画这里的读数（每个账户一条），不再画从会话记录读到的限额；没有指派的 agent 照旧画会话记录里的读数。

详见 [protocol/account-usage.md](../protocol/account-usage.md)。

### 静音

用户可以把一个 pane 或整个 tab 静音：里面 agent 的状态不再出现在叫用户处理的地方（Needs You、计数、Dock 角标、汇总多个 pane 的标记）。

- **存在 tab 或 terminal 所在机器的 source 里。** 保存在那台机器 source 的 state store（`mutes.json`，不随清缓存删除），不存在客户端或 hub 里，也不写进 Herdr 或 herdr-app 的文档。理由：一个 pane 或 tab 只在一台机器上，所以它的静音跟着那台机器的目录走，每台设备经每个 hub 都看到同一份，不需要另一份订阅；以后由 source 发的推送读的也是它。
- **随目录发布，用命令设置。** 目录的 `Tab.muted` 和 `Terminal.muted` 由 source 加上；`tab.mute`、`terminal.mute` 由 source 自己执行，不经后端。只有 control 设备能提交命令，所以 read 设备不能改静音。
- **Pane 的静音是它的 terminal 的静音。** Agent 和状态属于 terminal，所以 pane 换 tab、换 workspace（Herdr 会换 pane 的 ID）时静音跟着走。Tab 的静音覆盖它的 pane 显示的每个 terminal，包括之后加进来的。
- **清理只会让提醒回来。** Tab 或 terminal 从它的 runtime 的有效快照里消失、terminal 所在的 runtime 换了运行期（`epoch`）时，source 删掉记录；runtime 暂时 stale 时保留。清错了只多出提醒，用户看得到、能再静音；反过来把静音留给一个新的、不相干的 terminal 会悄悄藏住它的提醒。
- **只影响 Yahui 的提醒。** Agent、Herdr 报告的状态和 Herdr 自己的标记与声音、pane 里的聊天和终端都不变；pane 自己的标题栏照常显示状态词。

详见 [目录协议](02-gateway/02.05-catalog.md#tab-与-terminal-的静音)。

### 看过

`done` 是 agent 做完了、还没人看过。用户在 Yahui 里看到它（显示它的 pane 在屏幕上，用户在这个窗口前），它就变回 `idle`。

- **Yahui 有自己的“看过”消息。** 客户端发管理命令 `terminal.seen {terminal_id}`，每个 runtime 都列出这个能力。不复用 terminal 视图的焦点消息：聊天里看到也算看过，而聊天不打开 terminal 视图；焦点消息照旧只管焦点。
- **后端自己记“看过”时记在后端。** herdr-core 的 `herdr.seen` 标签和它的其他客户端共用，所以在 Yahui 里看过，在那些客户端里也是看过。
- **否则由 source 记，和静音一样。** Herdr 没有 Yahui 能写的“看过”。标记存在 terminal 所在机器的 source 里（`seen.json`），随目录发布，所以用户的所有 Yahui 设备看到的一样；Herdr 自己的界面不受影响。后端报告别的状态时标记删掉，所以清错了最多是一个 `done` 早一步变成 `idle`，下一个 `done` 照常出现。
- **由状态和能力决定。** GUI 只看 pane 的状态和 runtime 的 `terminal.seen` 能力，不看 agent 的名字。

详见 [目录协议](02-gateway/02.05-catalog.md#terminal-的状态) 和 [管理命令](02-gateway/02.06-management-commands.md)。

### 最近显示

Recent 列出最近 24 小时在任何一台设备上显示过的 workspace：在电脑上看过的，手机的 Recent 里也有。

- **时间属于 workspace 所在的机器。** 一个 workspace 最后一次被显示的时间由那台机器的 source 记在自己的 state store 里（`shown.json`，不随清缓存删除），不记在 Herdr 或 herdr-core 里，所以两种后端一样；随目录发布为 `Workspace.shown_at`。只记一个时间，不记是哪台设备、显示过几次。workspace 从它的 runtime 的有效快照里消失时删掉；runtime 暂时 stale 时保留。理由：和静音一样，一个 workspace 只在一台机器上，经任何 hub 到达的都是同一个 source，所以每台设备看到同一份，设备之间不同步，hub 也不存业务数据。
- **设备在显示时告诉机器。** workspace 成为一个窗口或 pane 屏幕显示的那一个时，设备发 `workspace.shown`，每台设备每个 workspace 每分钟最多一次；预加载、peek 和后台刷新不发。能读这台机器目录的设备就能发，和显示它的权限相同。source 记下的时间每个 workspace 每分钟最多变一次，经目录的普通 patch 发布，常用不会让目录变吵。
- **设备仍记自己的访问。** 设备上的访问时间留着：刚显示的 workspace 立刻进 Recent，不等往返；runtime 没有 `workspace.shown` 能力的机器（旧的 source）只按它算。Recent 取设备自己的时间和机器的时间中较晚的一个。到不了的机器按它最后同步的目录里的时间算。

详见 [目录协议](02-gateway/02.05-catalog.md#workspace-最近显示的时间)、[协议](../protocol/catalog.md#workspace-keeps-unknown-fields) 和 [产品功能](01-overview/01.03-product-features.md)。

## 网络

- **不看不传输。** 会话只为订阅（`agent.watch`）读取：客户端订阅它要画的会话和预加载的会话，source 只读取被订阅的会话；没有订阅的会话不解析、不读取。
- **会话只传画得出来的部分，展开时再取。** 打开 pane 时只取最近一屏的表层：提示、回复、工作中的文字和事件全文传；连续的工具、思考和 agent 间消息由 source 合成一条 `work`（只有计数和正在跑的那一行）。展开折叠时取工具列表（不带正文），点开某一行再取全文。预加载同 tab 的其他 pane 和其他 tab 的当前 pane（蜂窝网络下只预加载同 tab），只取表层的一屏、一次一个、随时可取消，source 资源紧张时先让掉预加载。断线恢复先恢复正在看的 pane。折叠仍由界面决定，source 只是不传折叠里画不出来的东西。详见 [03.03 §8.1–§8.3](03-agents/03.03-message-representation.md)。
- **零客户端的 hub 保持静默**：保留到 source 的连接，停掉全部会话相关工作。
- **快照加实时订阅，不追历史。** 没有跨连接的事件日志，断线后重新取快照。
- **客户端本地持久缓存用于秒开**，只用于显示，不授予任何输入能力。设备上保存每个已配对 hub 的机器列表和目录，以及用户看过的会话在阅读位置附近的行，有上限；随机器移除、取消配对或设备被撤销一起删除。
- **优先直连，Relay 只是备用的加密转发**，看不到内容。
- **队列有界，但溢出不是错误。** 每个队列都有上限，这是为了不让一个慢的接收方拖垮别人；但“满了”只能触发内部的自动恢复，不能作为错误出现在界面上。

  | 传的是什么 | 接收方跟不上时 | 用户看到的 |
  | --- | --- | --- |
  | 状态（目录、机器列表、渲染模式的画面） | 只保留最新的，旧的直接被替换 | 没有任何提示，画面是最新的 |
  | 有序字节（流模式的终端输出） | 丢弃积压，自动重新取一次完整画面后继续 | 最多一次画面重绘 |
  | 一次性的动作（输入、命令、剪贴板） | 不丢；发送方得到明确的“未送达”或“结果未知” | 只在这条动作真的没送达时提示，并指明是哪条 |

  恢复由 Rust 客户端库和 hub、source 自己完成；界面层不需要处理，也看不到“队列已满”这类事件。
- **延迟追踪只为开发者、只存在 hub 上、默认关闭。** 设置里的 Latency debug 开关和 Network debug 开关一样隐藏（连点设置里的版本号五次才出现），每台设备各自默认关。打开后设备对每个主要用户操作（发消息、建关 tab 和 pane、启动 agent、打开 pane、回到前台等）记一条 trace：自己单调时钟上的时刻，加上 hub、source 和后端各自报告的耗时；推送按同一组往返估出的时钟偏移放到设备的时间线上。trace 结束后交给 hub，追加到 hub 所在机器状态目录里有上限、滚动覆盖的文件，不发往别处，没有第三方遥测。记录里只有毫秒数、状态词、原因码和操作名，没有消息文本、路径、主机名和能认出人或机器的 id；hub 拒收不是短小写词的字符串。开关关着时请求不带 trace id，hub 和 source 也不多记任何东西。理由：要看清手机经 Relay 使用时每个操作的时间花在哪一段，而调试数据不离开用户自己的机器。详见 [02.04](02-gateway/02.04-network-observability.md#latency-traces) 和 [protocol/latency-traces.md](../protocol/latency-traces.md)。

详见 [架构 §6](01-overview/01.01-architecture.md)。

## GUI

- **忠实反映 agent 当前的状态，自己尽量不维护状态。** agent 此刻在请求审批或提问，界面就显示并允许回答；显示着的时候用户在别处回答了，就按最新状态更新界面，不需要"已在别处批准 / 回答"这类说法、提示或确认。队列、计划、工作状态、模式和模型、后台任务、子 agent 同理：界面画的是 agent 现在的样子，不一致时以 agent 为准直接更新。唯一的例外是 Yahui 自己发出去、但不知道 agent 收没收到的东西（一条消息、一次回答的按键），这部分保留"结果未知"。

- **Claude Code、Codex、Pi 默认以聊天展示，可切换到 TUI**；shell 和其他 agent 使用 TUI。
- **一套产品命令**：按钮、菜单和快捷键调用同一套命令。
- **消息自己指名的图片可以作为图片读出，权限与点开指向它的链接相同。** 附件、工具结果看过的图片、回答里 Markdown 图片指名的本地文件，不论是否在工作区里，都按链接解析后在它落到的范围里读：control 设备本来就能经终端读到这台机器上的任何文件，read 设备仍只到各工作区。只读图片（读到的第一块不是图片就停），不读远程资源；SVG 只以 `<img>` 画出，脚本不执行。理由：agent 常把生成的图片写到 `/tmp` 等工作区之外，而点开链接本来就能读到同一个文件，缩略图没有扩大可达范围。详见 [01.04](01-overview/01.04-files.md#client-library-and-swift)。
- **路径输入框列出所选机器上的下一层文件夹，经文件协议读取，可达范围与链接相同。** New Workspace 和 New Worktree 的文件夹输入框下面列出所输入目录的子文件夹：`files.list`（link 范围，不带来源 terminal/conversation），由那台机器自己的 source 读，不经 Herdr，没有单独的管理请求。control 设备本来就能经终端读到整台机器；read 设备仍只到各工作区，也没有这两张表单。理由：读一层目录是文件协议已有的能力，按机器路由、权限和符号链接的规则都已定好，为表单另设一个请求就是第二套同样的规则。详见 [01.04](01-overview/01.04-files.md#path-inputs)。
- **音视频按范围串流，用系统播放器。** `files.stream` 只传按文件头认出的音视频文件；它的可达范围与读文本、图片相同（read 设备只到各工作区），不是任意二进制文件的下载。字节走流帧，在每一跳都排在终端输出之后。播放器经 resource loader 向客户端库要字节，不在 App 里开本地 HTTP 服务，设备上不存盘。理由：音视频文件常比查看器的上限大得多，而系统播放器只需要它正在播的那一段。详见 [01.04](01-overview/01.04-files.md#media-streams)。
- **移动端两套布局，按窗口宽度选择。** 紧凑宽度是单 pane 布局（一个 tab 胶囊、pane 按钮、滑动切换 tab），常规宽度是多 pane 布局（所有 tab 胶囊、可调整的 pane 网格、下拉胶囊显示所有 tab 的布局并可直接切到任一 pane）。选择只看窗口宽度，不看设备。pane 里面的内容在两套布局中是同一份实现；多 pane 布局不复用 Mac 的 pane 内容。详见 [01.03 平台](01-overview/01.03-product-features.md#移动端的两套布局)。
- **侧边栏由客户端计算**，对所有 hub 的机器并集投影一次。机器的排列顺序是客户端自己的偏好。Workspace Group 的成员行也由这份投影给出；侧边栏的筛选（All、Recent、Needs You、Projects、Machines、某个分组）只换列表，不换中间的内容，筛选的选择是每个窗口自己的状态。Recent 依据的显示时间由 workspace 所在机器的 source 记录（见上面“最近显示”）。

详见 [产品功能与交互设计](01-overview/01.03-product-features.md)。

## 实现

- **尚未发布，不考虑兼容旧版本。** source、hub、客户端始终是同一个构建；协议、存储格式和界面都可以推翻重来，不为旧版本保留可选字段或版本协商。对 agent 自身格式变化的容忍（未知记录类型、工具、取值走兜底）不在此列，仍然需要。

- **Gateway（source 与 hub）和 Relay 用 Rust 实现。** 后端与 Herdr、herdr-core 同一种语言，协议类型直接取自上游，不手抄解码器。
- **客户端分三层：Rust 客户端库、原生外壳、内容渲染。**

```mermaid
flowchart TB
    subgraph APP["Apple 客户端（Mac · iPad · iPhone）"]
      SHELL["原生外壳（SwiftUI）<br/>侧边栏 · tab 栏 · 工具栏 · 检查器 · 设置 · 菜单<br/>系统玻璃材质"]
      CHAT["聊天 pane<br/>WKWebView 渲染"]
      TERM["终端 pane<br/>libghostty 原生渲染"]
      BIND["Swift 绑定（自动生成）"]
      LIB["Rust 客户端库<br/>连接 · 多 hub 合并 · 路由 · 目录状态 · 命令 · 终端视图"]
      SHELL --> BIND
      CHAT --> BIND
      TERM --> BIND
      BIND --> LIB
    end
    LIB <-->|"Yahui 三份协议"| HUB["hub"]
```

  | 层 | 实现 | 负责 |
  | --- | --- | --- |
  | 客户端库 | Rust，与参考命令行客户端共用同一份 | 连接与认证、版本协商、多 hub 合并去重、粘性路由、目录状态、命令提交与查询、终端视图与输入序号、慢消费者规则 |
  | 原生外壳 | SwiftUI | 窗口、导航、系统材质、设置、菜单与快捷键、pane 的布局容器 |
  | 聊天内容 | WKWebView | 流式 Markdown、代码、公式、图表 |
  | 终端内容 | Ghostty 的原生渲染器（GhosttyKit，带我们的补丁） | 画面、输入、输入法；不放进 WebView |

  **终端用 Ghostty 自己的渲染器，数据由外部提供。** 标准的 GhosttyKit 只会自己启动命令并接管它的 PTY，而 Yahui 的终端数据来自 Rust 客户端库。因此在固定版本的上游 Ghostty 之上维护一组补丁：增加一种由宿主喂入字节、并把要发回的字节交还宿主的数据来源。上游作为 submodule 固定版本，补丁以文件形式放在本仓库，构建时应用；不另建分叉仓库。选它而不是“libghostty-vt 加自写渲染器”，是为了直接得到 Ghostty 的字体、连字、表情和 Metal 渲染质量。

  Swift 不再自己实现协议。绑定只暴露机器与目录的读取和订阅、侧边栏投影、命令提交、终端视图的打开与输入，以及事件流；终端的画面和字节以二进制缓冲区直接交给 libghostty。
- **与界面无关的应用逻辑下沉到 Rust 客户端库，时机是开始写 iOS 时。** 目前命令跟踪、选择回退、确认规则等逻辑在 Swift 的 `AppState` 里；它们与平台无关，放在 Swift 里就只有 Apple 平台能共用。Mac 打磨完成之前不动；开始写 iOS 时，按侧边栏投影已有的做法把它们移进客户端库，各平台只重写界面本身。

  | 阶段 | 做什么 |
  | --- | --- |
  | 现在 | 打磨 Mac，`AppState` 保持在 Swift |
  | 开始写 iOS 时 | 把 `AppState` 中与界面无关的逻辑移进 Rust 客户端库，经绑定暴露 |

- **界面层继续用 SwiftUI，暂不采用 NSH。** NSH（Rust 原生界面框架）在技术上走得通，但项目太新，在 Mac 上提供的系统界面少于 SwiftUI；做其他平台时重新评估。
- **上游仓库作为 submodule 固定版本**（Herdr、herdr-core、herdr-app）。用途是协议类型、schema、数据文件和契约测试用的真实后端；不依赖它们没有承诺稳定的内部实现。
- **客户端只讲 Yahui 的三份协议**，与后端的实现语言无关。

## 文档

- **只写设计目标和最终状态。** 实现的差距写在文末的 Current Status，未定的问题写在“待设计”。规则见 [文档索引](README.md)。
