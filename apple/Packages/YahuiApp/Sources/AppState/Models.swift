import Foundation

// Plain values the stores keep. They mirror the records of the Rust client
// library (core/yahui-ffi) that the app uses; YahuiBridge maps one to the
// other, so nothing above it imports YahuiKit and the stores can be tested
// with a fake client. Ids are opaque strings (architecture §3.1).

/// One configured hub (one invite).
public struct HubInfo: Equatable, Hashable, Sendable {
    public var index: Int
    public var gatewayId: String
    public var connected: Bool
    public var lastError: String?
    /// The address the connection uses now (its route: a LAN or Tailscale
    /// address, or a name), when connected over the network.
    public var address: String?
    /// The hub refuses this device (`device_revoked`, `unauthorized`).
    public var refusal: String?
    /// The hub's display name (the Mac's name; a machine's own hub: its machine's name), when known.
    public var name: String?
    /// The link's route word when connected: `tls`, `relay`, `local_socket`, or `tailnet` (through the
    /// device's own Tailscale node, docs/02-gateway/02.09; `address` is then the plain tailnet address).
    public var route: String?

    public init(index: Int, gatewayId: String, connected: Bool, lastError: String? = nil,
                address: String? = nil, refusal: String? = nil, name: String? = nil, route: String? = nil) {
        self.index = index; self.gatewayId = gatewayId; self.connected = connected; self.lastError = lastError
        self.address = address; self.refusal = refusal; self.name = name; self.route = route
    }

    /// This device was removed on the hub's Mac.
    public var revoked: Bool { refusal == "device_revoked" }
}

/// One machine, merged across hubs.
public struct MachineInfo: Equatable, Hashable, Sendable, Identifiable {
    public var id: String
    /// Yahui's name of the link (the Mac's added machine, a hub's label): shown only through `name`;
    /// the Mac compares it with its added machines (`MachineStore.hubListChanged`) and starts Rename with it.
    public var label: String
    /// The name the Herdr on a hub's machine gives this machine (a saved machine's label there, the
    /// hub's own machine's host name as Herdr names it); nil when no Herdr names it. The Herdr address
    /// prefix; Rename is offered only without it.
    public var herdrName: String?
    /// The one name every screen shows (`AppModel.machineName`): `herdrName`, else `label`, with " (2)"
    /// after a name another machine has too (the client library decides, the same on every device).
    public var name: String
    /// A hub currently reaches it.
    public var reachable: Bool
    /// The link state word of the selected route (`online`, `reconnecting`, …).
    public var link: String?
    /// The catalog protocol is unusable for this machine: show "needs upgrade".
    public var needsUpgrade: Bool
    /// Who is too old, per protocol (`catalog: source`), for display.
    public var upgradeNotices: [String]
    /// This device has read permission only on the hub that reaches the
    /// machine: its catalog is shown, but no command is sent and no terminal
    /// view is opened (the hub refuses both).
    public var readOnly: Bool
    /// The hub's own key of the machine: the app's added machines match it
    /// (`ManagedMachine.hubKey`).
    public var hubKey: String?
    /// What the hub's bridge reports it is doing (`updating`: Yahui's own
    /// gateway on it is being replaced).
    public var activity: String?
    /// Why the link is not online, as the hub says.
    public var lastError: String?
    /// How the machine is reached now (step 2), and the address used.
    public var route: MachineRouteKind?
    public var routeAddress: String?
    /// Its selected route negotiated the `groups` protocol: it can keep Workspace Groups
    /// (Settings › Sidebar › Keep New Groups On lists it).
    public var speaksGroups: Bool
    /// The hub (`HubInfo.index`) its selected route goes through; its link's route word says whether
    /// that is the device's own Tailscale node.
    public var hubIndex: Int?
    /// The version line of the gateway that runs its source (`0.0.8 (1a2b3c4d5e6f)`), as its hub lists it
    /// (the last one while the machine is offline); nil when the hub lists none. Display only.
    public var gatewayVersion: String?
    /// Every party too old for a protocol of this machine (`source`, `hub`, `client`: the union of
    /// `upgrade_required[].too_old`): Settings › Machines says which Yahui to update.
    public var tooOld: [String]

    public init(id: String, label: String, reachable: Bool, link: String? = nil, needsUpgrade: Bool = false,
                upgradeNotices: [String] = [], readOnly: Bool = false, hubKey: String? = nil,
                activity: String? = nil, lastError: String? = nil, route: MachineRouteKind? = nil,
                routeAddress: String? = nil, speaksGroups: Bool = false, hubIndex: Int? = nil,
                herdrName: String? = nil, name: String? = nil, gatewayVersion: String? = nil, tooOld: [String] = []) {
        self.id = id; self.label = label; self.reachable = reachable; self.link = link
        self.herdrName = herdrName; self.name = name ?? herdrName ?? label
        self.needsUpgrade = needsUpgrade; self.upgradeNotices = upgradeNotices; self.readOnly = readOnly
        self.hubKey = hubKey; self.activity = activity; self.lastError = lastError
        self.route = route; self.routeAddress = routeAddress; self.speaksGroups = speaksGroups
        self.hubIndex = hubIndex; self.gatewayVersion = gatewayVersion; self.tooOld = tooOld
    }

    /// Yahui's gateway on it is being updated (a quiet note, not an error).
    public var isUpdating: Bool { activity == "updating" || activity == "installing" }
}

/// A machine a hub keeps a link to that never reached its source, so it is
/// not in the machine list yet (`machines.watch` `unresolved`): what the
/// link is doing, as the hub pushes it. Never online (online gives it an id).
public struct UnresolvedMachineInfo: Equatable, Hashable, Sendable {
    /// The hub's own key of the link (`ManagedMachine.hubKey`).
    public var hubKey: String?
    public var label: String
    /// The name the Herdr on the hub's machine gives it (`MachineInfo.herdrName`).
    public var herdrName: String?
    /// Why the link is not online, as the hub says.
    public var lastError: String?
    /// What the hub's bridge reports (`installing`, `updating`).
    public var activity: String?

    public init(hubKey: String?, label: String, lastError: String? = nil, activity: String? = nil, herdrName: String? = nil) {
        self.hubKey = hubKey; self.label = label; self.lastError = lastError; self.activity = activity
        self.herdrName = herdrName
    }

    /// The name its row shows until the machine is listed: Herdr's, else the hub's label.
    public var name: String { herdrName ?? label }

    public var isUpdating: Bool { activity == "updating" || activity == "installing" }
}

/// One backend instance on a machine.
public struct RuntimeInfo: Equatable, Hashable, Sendable, Identifiable {
    public var id: String
    /// Display only (`herdr`, `herdr-core`); never branch on it.
    public var backend: String
    public var sessionName: String
    public var epoch: String
    public var live: Bool
    /// Supported command kinds, optionally with an `:option` suffix.
    public var capabilities: [String]
    /// An empty workspace or tab label means "automatic name" (herdr-core)
    /// rather than a truly empty label (Herdr). nil: not reported, so
    /// an empty rename reverts.
    public var emptyLabelIsAutomatic: Bool?
    /// The agents `agent.launch` can start here (installed on the machine), in the source's order.
    public var launchers: [LauncherInfo] = []
    /// The ratios the runtime keeps for `layout.set_ratio`: a divider is dragged only inside them
    /// (`PaneGeometry.Gap.limits`). nil: any ratio in (0, 1).
    public var ratioRange: ClosedRange<Double>?
    /// The version the backend reports of itself (`0.9.5`); while the runtime is stale, the last one it
    /// reported; nil until it has reported one. Display only.
    public var backendVersion: String?

    public init(id: String, backend: String, sessionName: String = "", epoch: String = "", live: Bool = true,
                capabilities: [String] = [], emptyLabelIsAutomatic: Bool? = nil, backendVersion: String? = nil) {
        self.id = id; self.backend = backend; self.sessionName = sessionName; self.epoch = epoch
        self.live = live; self.capabilities = capabilities; self.emptyLabelIsAutomatic = emptyLabelIsAutomatic
        self.backendVersion = backendVersion
    }

    /// A short name for a runtime's machine row, the phone's runtime sections and the inspector: backend and session.
    public var displayName: String { sessionName.isEmpty ? backend : "\(backend) · \(sessionName)" }

    /// The runtime lists the command kind (with or without an option suffix).
    public func supports(_ kind: String) -> Bool { capabilities.contains(kind) }
}

public struct WorkspaceInfo: Equatable, Hashable, Sendable, Identifiable {
    public var id: String
    public var runtimeId: String
    public var label: String
    public var order: Int
    public var tabIds: [String]
    /// The source's focus; display information only.
    public var activeTabId: String?
    public var branch: String?
    public var checkoutPath: String?
    public var isLinkedWorktree: Bool
    /// The repository key (the main checkout's identity), shared by its worktrees.
    public var repoKey: String?
    /// The workspace's folder when the catalog reports one (prefills New Workspace).
    public var folder: String?
    /// The repository's main workspace for a linked worktree (Herdr's
    /// `parent_workspace_id`); nil when unknown (then found by `repoKey`).
    public var parentWorkspaceId: String?
    /// Closing this workspace closes its worktree group; nil: not
    /// reported, so the single-workspace dialog is shown.
    public var closesGroup: Bool?
    /// The linked worktrees of the group this workspace leads or belongs to
    /// (`worktree_group.member_workspace_ids`); nil: in no group (or not reported).
    public var groupMemberIds: [String]?
    /// The repository's origin without credentials (`worktree.remote_url`): the project icon's source.
    public var remoteURL: String?
    /// The workspace's Herdr ID (`w1`), the part of its Herdr address after
    /// the machine (`AppModel.herdrAddress(_:workspace:)`); nil on a runtime
    /// that is not Herdr.
    public var herdrAddress: String?
    /// When a device last showed it (`shown_at`, RFC 3339, the source's clock); nil until shown or on an
    /// older source. Not drawn: Recent is the client's projection (`AppModel.recentWorkspaces`), and a
    /// change of it alone changes the catalog, so Recent is read again.
    public var shownAt: String?

    public init(id: String, runtimeId: String, label: String, order: Int = 0, tabIds: [String] = [],
                activeTabId: String? = nil, branch: String? = nil, checkoutPath: String? = nil,
                isLinkedWorktree: Bool = false, repoKey: String? = nil, folder: String? = nil,
                parentWorkspaceId: String? = nil, closesGroup: Bool? = nil) {
        self.id = id; self.runtimeId = runtimeId; self.label = label; self.order = order; self.tabIds = tabIds
        self.activeTabId = activeTabId; self.branch = branch; self.checkoutPath = checkoutPath
        self.isLinkedWorktree = isLinkedWorktree
        self.repoKey = repoKey; self.folder = folder; self.parentWorkspaceId = parentWorkspaceId
        self.closesGroup = closesGroup
        self.groupMemberIds = nil
    }

    /// A git checkout (main or linked): the catalog's `worktree` says so (the
    /// source decides it for every workspace; the GUI has no other test).
    public var isGit: Bool { repoKey != nil }
}

/// `horizontal`: left/right; `vertical`: top/bottom.
public enum SplitAxis: String, Equatable, Hashable, Sendable, Codable {
    case horizontal, vertical
}

/// A tab's layout tree; `ratio` is the share of `first`, in (0, 1).
public indirect enum LayoutTree: Equatable, Hashable, Sendable {
    case pane(String)
    case split(SplitAxis, ratio: Double, first: LayoutTree, second: LayoutTree)

    /// Leaves in depth-first order.
    public var paneIds: [String] {
        switch self {
        case .pane(let id): [id]
        case .split(_, _, let a, let b): a.paneIds + b.paneIds
        }
    }

    /// How many panes sit side by side at most (left/right splits add up; top/bottom take the wider).
    public var columns: Int {
        switch self {
        case .pane: 1
        case .split(.horizontal, _, let a, let b): a.columns + b.columns
        case .split(.vertical, _, let a, let b): max(a.columns, b.columns)
        }
    }

    /// The split at `path` (`first`/`second` steps from the root).
    public func split(at path: [SplitStep]) -> (axis: SplitAxis, ratio: Double)? {
        guard case let .split(axis, ratio, first, second) = self else { return nil }
        guard let step = path.first else { return (axis, ratio) }
        return (step == .first ? first : second).split(at: Array(path.dropFirst()))
    }

    /// The same tree with the split at `path` set to `ratio` (a local preview).
    public func settingRatio(_ ratio: Double, at path: [SplitStep]) -> LayoutTree {
        guard case let .split(axis, r, first, second) = self else { return self }
        guard let step = path.first else { return .split(axis, ratio: ratio, first: first, second: second) }
        let rest = Array(path.dropFirst())
        return step == .first
            ? .split(axis, ratio: r, first: first.settingRatio(ratio, at: rest), second: second)
            : .split(axis, ratio: r, first: first, second: second.settingRatio(ratio, at: rest))
    }
}

/// One step of a path from the layout root to a split (`layout.set_ratio`).
public enum SplitStep: String, Equatable, Hashable, Sendable, Codable {
    case first, second
}

public struct TabInfo: Equatable, Hashable, Sendable, Identifiable {
    public var id: String
    public var workspaceId: String
    public var runtimeId: String
    public var label: String
    public var order: Int
    public var paneIds: [String]
    /// nil: an empty tab.
    public var layout: LayoutTree?
    /// The paths of `layout`'s splits that are the rest of their parent's row or column (catalog
    /// `continues`): the parent's gap moves only the two parts beside it (`RatioDrag.neighbours`).
    public var continuing: Set<[SplitStep]> = []
    /// The label was set by a user (false: the automatic title); nil: unknown.
    public var customLabel: Bool?
    /// The pane the runtime shows alone (Herdr's zoom, which every client
    /// sees); nil when not zoomed or the runtime has no zoom.
    public var zoomedPaneId: String?
    /// `workspace:tab` in Herdr's own IDs (`w1:t2`), the part of the tab's
    /// Herdr address after the machine (`AppModel.herdrAddress(_:tab:)`);
    /// nil on a runtime that is not Herdr.
    public var herdrAddress: String?
    /// The user muted the tab's status alerts: every terminal its panes show is muted, also panes
    /// added later (their `TerminalInfo.alertsMuted`). The tab's glyph; the tab menu's Unmute Tab.
    public var muted: Bool

    public init(id: String, workspaceId: String, runtimeId: String, label: String, order: Int = 0,
                paneIds: [String] = [], layout: LayoutTree? = nil, customLabel: Bool? = nil, zoomedPaneId: String? = nil,
                muted: Bool = false) {
        self.id = id; self.workspaceId = workspaceId; self.runtimeId = runtimeId; self.label = label
        self.order = order; self.paneIds = paneIds; self.layout = layout; self.customLabel = customLabel
        self.zoomedPaneId = zoomedPaneId; self.muted = muted
    }

    /// Herdr's zoomed pane while it is one of several panes of this tab.
    public var sharedZoom: String? {
        guard paneIds.count > 1, let z = zoomedPaneId, paneIds.contains(z) else { return nil }
        return z
    }
}

/// What a pane shows.
public enum PaneContentKind: Equatable, Hashable, Sendable {
    case terminal(String)
    /// A non-terminal panel (file, diff, preview, …) or an unknown kind.
    case other(String)
}

public struct PaneInfo: Equatable, Hashable, Sendable, Identifiable {
    public var id: String
    public var runtimeId: String
    public var workspaceId: String
    public var tabId: String
    public var title: String?
    public var content: PaneContentKind
    /// The terminal's write gate is held `cleaning` after an unresolved
    /// command: the header offers Check Again. nil: not reported.
    public var writeGateCleaning: Bool?
    /// The part of the pane's address after the machine (`AppModel.herdrAddress`,
    /// `HerdrAddressRules.paneAddress`): Herdr's `workspace:tab:pane` in its own
    /// IDs (`w1:t2:p3`), or herdr-core's terminal ID (`t2w`, no `:`); nil for a
    /// pane without a terminal on herdr-core.
    public var herdrAddress: String?

    public init(id: String, runtimeId: String, workspaceId: String, tabId: String, title: String? = nil,
                content: PaneContentKind, writeGateCleaning: Bool? = nil) {
        self.id = id; self.runtimeId = runtimeId; self.workspaceId = workspaceId; self.tabId = tabId
        self.title = title; self.content = content; self.writeGateCleaning = writeGateCleaning
    }

    public var terminalId: String? {
        if case .terminal(let id) = content { return id }
        return nil
    }
}

public struct TerminalInfo: Equatable, Hashable, Sendable, Identifiable {
    public var id: String
    public var runtimeId: String
    /// Display label from the library (title, else name, else agent, else cwd's last component).
    public var label: String
    /// Which of those `label` is (the library says).
    public var labelSource: LabelSource = .name
    public var title: String?
    public var cwd: String?
    public var live: Bool
    public var agentKind: String?
    public var agentName: String?
    /// The status word (`idle`, `working`, `blocked`, `done`, `error`, …; open vocabulary).
    public var status: String?
    public var statusReason: String?
    /// Panes that show it.
    public var paneIds: [String]
    /// The workspace an unplaced terminal belongs to (its labels), if reported.
    public var workspaceId: String?
    /// The terminal that started this one (a sub-agent), if reported.
    public var parentTerminalId: String?
    /// A process other than the shell is in the foreground (herdr-core); nil: unknown (Herdr).
    public var busy: Bool?
    /// The conversation the terminal's agent process is bound to (`chat_binding`); nil: not reported.
    public var chatBinding: ChatBindingInfo?
    /// The agent's own session id while its session is bound (Copy Session
    /// ID); nil when none is known. Never parsed.
    public var agentSessionId: String?
    /// The agent asks the user right now (a pending request in its
    /// conversation's live state). Not from the catalog: set where a status
    /// is drawn from the watched conversation (`AppModel.withRequests`).
    public var request: RequestNeed?
    /// An agent being started in the terminal's shell (`launch`), until its session is bound.
    public var launch: TerminalLaunchInfo?
    /// The terminal's own mute, what the pane control sets (it follows the terminal from pane to
    /// pane): the pane menu's Mute Pane / Unmute Pane. Not whether its alerts are muted: `alertsMuted`.
    public var muted: Bool
    /// Its status alerts are muted: its own `muted`, or a pane showing it is in a muted tab (the
    /// client library decides). Left out of Needs You, counts, badges and marks summed over several
    /// panes; the pane's own surfaces draw the muted glyph (`StatusMark.pane`).
    public var alertsMuted: Bool

    public init(id: String, runtimeId: String, label: String = "", title: String? = nil, cwd: String? = nil,
                live: Bool = true, agentKind: String? = nil, agentName: String? = nil, status: String? = nil,
                statusReason: String? = nil, paneIds: [String] = [], workspaceId: String? = nil,
                parentTerminalId: String? = nil, muted: Bool = false, alertsMuted: Bool = false) {
        self.id = id; self.runtimeId = runtimeId; self.label = label; self.title = title; self.cwd = cwd
        self.live = live; self.agentKind = agentKind; self.agentName = agentName; self.status = status
        self.statusReason = statusReason; self.paneIds = paneIds; self.workspaceId = workspaceId
        self.parentTerminalId = parentTerminalId
        self.busy = nil
        self.chatBinding = nil
        self.request = nil
        self.launch = nil
        self.muted = muted
        self.alertsMuted = alertsMuted
    }

    public enum LabelSource: Equatable, Hashable, Sendable { case title, name, agent, folder, empty }
    public enum LabelCut: Equatable, Sendable { case middle, end }

    /// Where a row cuts `label` when it does not fit: a title or folder in the middle, so its end
    /// (a shell title's last path components) stays and its start still shows where it is; a name or
    /// an agent's name at its end.
    public var labelCut: LabelCut { labelSource == .title || labelSource == .folder ? .middle : .end }

    /// The status asks for the user (blocked, error, done), or a request is pending; never while its
    /// alerts are muted.
    public var needsAttention: Bool { !alertsMuted && Attention(self).needed }

    /// Only these fields participate in the live status and the Needs You count.
    struct Attention: Equatable {
        let conversation: String?
        var status: String?
        var request: RequestNeed?

        init(_ terminal: TerminalInfo) {
            conversation = terminal.chatBinding?.conversationId
            status = terminal.status
            request = terminal.request
        }

        var needed: Bool { request != nil || ["blocked", "error", "done"].contains(status ?? "") }
    }

    /// An agent that is working or waiting on the user: stopping it loses work.
    public var agentBusy: Bool { agentKind != nil && live && (request != nil || ["working", "blocked"].contains(status ?? "")) }

    /// Closing it stops work: a working or blocked agent, or a busy shell (herdr-core).
    public var stopsWork: Bool { agentBusy || (live && busy == true) }

    /// Shown in no pane.
    public var unplaced: Bool { paneIds.isEmpty }
}

/// A machine's catalog as kept by the client library.
public struct CatalogSnapshot: Equatable, Sendable {
    public var machineId: String
    public var revision: String
    /// A resync is pending; the state may be behind.
    public var stale: Bool
    public var runtimes: [RuntimeInfo]
    /// By runtime, then order.
    public var workspaces: [WorkspaceInfo]
    /// By workspace, then order.
    public var tabs: [TabInfo]
    public var panes: [PaneInfo]
    public var terminals: [TerminalInfo]
    /// The home directory the machine's source reports (`nil` from an older source).
    public var home: String?

    public init(machineId: String, revision: String = "1", stale: Bool = false, runtimes: [RuntimeInfo] = [],
                workspaces: [WorkspaceInfo] = [], tabs: [TabInfo] = [], panes: [PaneInfo] = [],
                terminals: [TerminalInfo] = [], home: String? = nil) {
        self.machineId = machineId; self.revision = revision; self.stale = stale; self.runtimes = runtimes
        self.workspaces = workspaces; self.tabs = tabs; self.panes = panes; self.terminals = terminals
        self.home = home
    }

    public func runtime(_ id: String) -> RuntimeInfo? { runtimes.first { $0.id == id } }
    public func workspace(_ id: String) -> WorkspaceInfo? { workspaces.first { $0.id == id } }
    public func tab(_ id: String) -> TabInfo? { tabs.first { $0.id == id } }
    public func pane(_ id: String) -> PaneInfo? { panes.first { $0.id == id } }
    public func terminal(_ id: String) -> TerminalInfo? { terminals.first { $0.id == id } }

    /// The workspace's tabs in their order.
    public func tabs(of workspaceId: String) -> [TabInfo] {
        tabs.filter { $0.workspaceId == workspaceId }.sorted { ($0.order, $0.id) < ($1.order, $1.id) }
    }
}

// MARK: - Sidebar

public enum SidebarRowKind: String, Equatable, Hashable, Sendable {
    case project, machine, home, workspace, agent
}

/// The most urgent terminal status below a row.
public struct SidebarRowStatus: Equatable, Hashable, Sendable {
    public var state: String
    public var reason: String?
    public var attention: Bool
    public var terminalId: String

    public init(state: String, reason: String? = nil, attention: Bool, terminalId: String) {
        self.state = state; self.reason = reason; self.attention = attention; self.terminalId = terminalId
    }
}

/// An agent a row shows by its mark (`SidebarRow.marks`).
public struct SidebarRowAgent: Equatable, Hashable, Sendable {
    public var terminalId: String
    /// The agent's kind, the key of its brand mark (`AgentMark`); nil without an agent.
    public var kind: String?
    /// `blocked`, `error`, `done` or `working`.
    public var state: String
    /// The pane's name as its tab strip shows it; empty: Untitled.
    public var title: String

    public init(terminalId: String, kind: String? = nil, state: String, title: String = "") {
        self.terminalId = terminalId; self.kind = kind; self.state = state; self.title = title
    }
}

/// A management command a row allows (capability entry) and its runtime.
public struct SidebarRowAction: Equatable, Hashable, Sendable {
    public var kind: String
    public var runtimeId: String

    public init(kind: String, runtimeId: String) { self.kind = kind; self.runtimeId = runtimeId }
}

/// One row of the sidebar tree, projected by the client library.
public struct SidebarRow: Equatable, Hashable, Sendable, Identifiable {
    public var id: String
    public var kind: SidebarRowKind
    public var title: String
    public var subtitle: String?
    public var machineId: String?
    public var runtimeId: String?
    public var workspaceId: String?
    public var terminalId: String?
    public var backend: String?
    public var reachable: Bool
    public var stale: Bool
    public var upgradeRequired: Bool
    public var linkedWorktree: Bool
    /// Terminals asking for attention below and including the row.
    public var attentionCount: Int
    /// The most urgent status below and including the row (what it shows collapsed).
    public var status: SidebarRowStatus?
    /// The row's own agents' status, without its children's (what it shows expanded):
    /// a workspace's terminals, an agent's own; none for projects, machines and Home.
    public var ownStatus: SidebarRowStatus?
    /// Of the row's own terminals, the ones asking for attention.
    public var ownAttentionCount: Int
    /// The agents below and including the row to show by their marks (what it shows collapsed): asking for the
    /// user first, then done, then working, at most three.
    public var marks: [SidebarRowAgent]
    /// The same of the row's own agents (what it shows expanded); none for projects, machines and Home.
    public var ownMarks: [SidebarRowAgent]
    /// An Agents row whose agent's status alerts are muted: no status and no attention, the muted
    /// glyph instead. False on every other row, whose status and attention leave muted agents out.
    public var muted: Bool
    public var actions: [SidebarRowAction]
    public var collapsed: Bool
    public var children: [SidebarRow]
    /// A machine's rows of its runtimes (more than one runtime), id `<machine row id>#<runtime id>`:
    /// each with its runtime's status, attention, staleness and actions, without children.
    public var runtimes: [SidebarRow]
    /// A workspace row's own hue in degrees (catalog `Workspace.hue`, a linked worktree's its own); a project on
    /// several machines: its first main workspace's; nil from an older source and on every other row. The row's
    /// colour block (`SidebarLeading`).
    public var hue: Int?
    /// A project on several machines: the repository remote of its first main workspace (its picture is the row's
    /// project icon, `AppModel.projectIconRemote`); nil on every other row.
    public var remoteURL: String?
    /// A runtime's Home row: the home workspace's own row (kind `.workspace`, titled Home, the other workspaces in
    /// the home folder its children), or, without a home workspace, the row of kind `.home` holding them. It keeps
    /// its place: not moved among its machine's workspaces. The house glyph where it has no mark of its own.
    public var home: Bool
    /// An Agents row: its conversation's title when the client knows it; nil on every other row. The Mac's
    /// Agents section titles the row with it (else `title`).
    public var conversationTitle: String?

    public init(id: String, kind: SidebarRowKind, title: String, subtitle: String? = nil, machineId: String? = nil,
                runtimeId: String? = nil, workspaceId: String? = nil, terminalId: String? = nil, backend: String? = nil,
                reachable: Bool = true, stale: Bool = false, upgradeRequired: Bool = false, linkedWorktree: Bool = false,
                attentionCount: Int = 0, status: SidebarRowStatus? = nil, ownStatus: SidebarRowStatus? = nil,
                ownAttentionCount: Int = 0, marks: [SidebarRowAgent] = [], ownMarks: [SidebarRowAgent] = [],
                muted: Bool = false, actions: [SidebarRowAction] = [],
                collapsed: Bool = false, children: [SidebarRow] = [], runtimes: [SidebarRow] = [], hue: Int? = nil,
                remoteURL: String? = nil, home: Bool = false, conversationTitle: String? = nil) {
        self.id = id; self.kind = kind; self.title = title; self.subtitle = subtitle; self.machineId = machineId
        self.runtimeId = runtimeId; self.workspaceId = workspaceId; self.terminalId = terminalId; self.backend = backend
        self.reachable = reachable; self.stale = stale; self.upgradeRequired = upgradeRequired
        self.linkedWorktree = linkedWorktree; self.attentionCount = attentionCount; self.status = status
        self.ownStatus = ownStatus; self.ownAttentionCount = ownAttentionCount; self.marks = marks; self.ownMarks = ownMarks
        self.muted = muted
        self.actions = actions; self.collapsed = collapsed; self.children = children; self.runtimes = runtimes
        self.hue = hue; self.remoteURL = remoteURL; self.home = home
        self.conversationTitle = conversationTitle
    }

    /// A row that offers no actions: unreachable, stale or needing an upgrade.
    public var disabled: Bool { !reachable || stale || upgradeRequired }

    /// The row with the status, attention and agent marks it shows. `expanded`: its children's lines are
    /// shown below it. Collapsed (or without children), it rolls up everything below and
    /// including it; expanded, only its own agents (none for a project, machine or Home),
    /// since its children show theirs on their own lines. The one rule for every sidebar.
    public func shown(expanded: Bool) -> SidebarRow {
        guard expanded else { return self }
        var r = self
        r.status = ownStatus
        r.attentionCount = ownAttentionCount
        r.marks = ownMarks
        return r
    }

    /// This row and every row below it, depth first.
    public var flattened: [SidebarRow] { [self] + children.flatMap(\.flattened) }
}

/// A member of a Workspace Group (`GroupMember`): a workspace of any machine.
public typealias GroupMemberRef = WorkspaceRef

/// One Workspace Group as the projection shows it (`SidebarGroup`; docs/01-overview/01.08).
public struct SidebarGroupRow: Equatable, Hashable, Sendable, Identifiable {
    /// `group:<store machine>/<group id>`: the filter button's identity and the saved filter.
    public var id: String
    /// Target of writes, with `storeMachineId`.
    public var groupId: String
    /// The machine whose source keeps the group.
    public var storeMachineId: String
    public var name: String
    /// The store is live and this device may write it (control): Rename, Delete, Add/Remove, Remove Closed.
    public var editable: Bool
    /// The store cannot be reached: the last snapshot this client has (the offline mark).
    public var offline: Bool
    /// Workspace rows (the same rows as under All, without children), in the sidebar's order.
    public var members: [SidebarRow]
    /// Members whose machine's current catalog has no such workspace (Remove Closed Workspaces).
    public var closed: [GroupMemberRef]
    /// Members on a machine not in the list or without a catalog yet (the line under the list).
    public var unavailable: Int

    public init(id: String, groupId: String, storeMachineId: String, name: String, editable: Bool = true,
                offline: Bool = false, members: [SidebarRow] = [], closed: [GroupMemberRef] = [], unavailable: Int = 0) {
        self.id = id; self.groupId = groupId; self.storeMachineId = storeMachineId; self.name = name
        self.editable = editable; self.offline = offline; self.members = members; self.closed = closed
        self.unavailable = unavailable
    }

    /// Whether the group holds this workspace (shown or closed; an unavailable member is not known here).
    public func holds(_ ref: WorkspaceRef) -> Bool {
        closed.contains(ref) || members.contains { $0.machineId == ref.machineId && $0.workspaceId == ref.workspaceId }
    }
}

/// An Agents group of the Mac's Agents section, in this order.
public enum SidebarAgentGroupKind: String, CaseIterable, Equatable, Hashable, Sendable {
    /// In a turn or waiting for the user.
    case active
    /// The turn ended and nobody has seen it.
    case done
    /// Every other agent.
    case idle
}

/// One Agents group and its Agents rows' ids, in order (the client library's).
public struct SidebarAgentGroupRow: Equatable, Hashable, Sendable {
    public var kind: SidebarAgentGroupKind
    public var agents: [String]

    public init(kind: SidebarAgentGroupKind, agents: [String]) { self.kind = kind; self.agents = agents }
}

/// The sidebar: shared projects (top), machines, and the agents list; the
/// user's Workspace Groups.
public struct SidebarTree: Equatable, Sendable {
    public var sharedProjects: [SidebarRow]
    public var machines: [SidebarRow]
    /// In the tree's order (the iPad's and iPhone's lists).
    public var agents: [SidebarRow]
    /// The agents in groups, each only with agents (the Mac's Agents section).
    public var agentGroups: [SidebarAgentGroupRow]
    /// Every store's groups, stores in the machine order, groups in their store's order.
    public var groups: [SidebarGroupRow]
    /// Where a new group goes (the setting, else Automatic); nil: no reachable machine keeps groups.
    public var groupHome: String?

    public init(sharedProjects: [SidebarRow] = [], machines: [SidebarRow] = [], agents: [SidebarRow] = [],
                agentGroups: [SidebarAgentGroupRow] = [], groups: [SidebarGroupRow] = [], groupHome: String? = nil) {
        self.sharedProjects = sharedProjects; self.machines = machines; self.agents = agents; self.agentGroups = agentGroups
        self.groups = groups; self.groupHome = groupHome
    }

    public func group(_ id: String) -> SidebarGroupRow? { groups.first { $0.id == id } }

    public var allRows: [SidebarRow] { (sharedProjects + machines + agents).flatMap(\.flattened) }
    /// The first row with this id in `allRows`' order (depth first), without flattening the tree; else
    /// the Mac sidebar's row of one runtime of a machine (`SidebarGrouping.row(of:_:)`).
    public func row(_ id: String) -> SidebarRow? {
        func find(_ rows: [SidebarRow]) -> SidebarRow? {
            for r in rows {
                if r.id == id { return r }
                if let c = find(r.children) { return c }
            }
            return nil
        }
        return find(sharedProjects) ?? find(machines) ?? find(agents) ?? SidebarGrouping.runtimeRow(id, in: self)
    }

    /// Calls `body` with every row in `allRows`' order (depth first), without flattening the tree.
    public func forEachRow(_ body: (SidebarRow) -> Void) {
        func visit(_ rows: [SidebarRow]) { for r in rows { body(r); visit(r.children) } }
        visit(sharedProjects)
        visit(machines)
        visit(agents)
    }
    public var isEmpty: Bool { sharedProjects.isEmpty && machines.isEmpty && agents.isEmpty }
}

/// Client preferences that shape the sidebar (persisted by the app).
public struct SidebarPreferences: Equatable, Sendable, Codable {
    public var machineOrder: [String]
    public var collapsed: [String]
    /// Each machine's Home group first among its groups. Mirrors
    /// `AppPreferences.showHomeFirst` (Settings › Appearance › Sidebar), which
    /// stores it; not saved with the rest here.
    public var homeFirst = true
    /// A project on several machines is lifted to the shared projects. Mirrors
    /// `AppPreferences.groupProjects`, which stores it; not saved with the rest here.
    public var groupProjects = false
    /// Settings › Sidebar › Keep New Groups On: a machine id; nil: Automatic.
    public var groupHome: String?

    private enum CodingKeys: String, CodingKey { case machineOrder, collapsed, groupHome }

    public init(machineOrder: [String] = [], collapsed: [String] = [], homeFirst: Bool = true, groupProjects: Bool = false,
                groupHome: String? = nil) {
        self.machineOrder = machineOrder; self.collapsed = collapsed; self.homeFirst = homeFirst
        self.groupProjects = groupProjects; self.groupHome = groupHome
    }
}

// MARK: - Commands

/// One checkout of a workspace's repository (`worktree.list`).
public struct WorktreeEntry: Equatable, Hashable, Sendable {
    public var path: String
    /// nil for a detached checkout.
    public var branch: String?
    /// The workspace already open on this checkout, if any.
    public var workspaceId: String?
    // The richer list; nil while the source does not report it.
    public var isMain: Bool?
    public var detached: Bool?
    public var bare: Bool?
    public var prunable: Bool?
    /// Uncommitted or untracked changes.
    public var dirty: Bool?
    public var changes: Int?
    /// The last commit time (seconds since 1970), for sorting.
    public var lastCommitAt: Double?

    public init(path: String, branch: String? = nil, workspaceId: String? = nil, isMain: Bool? = nil,
                detached: Bool? = nil, bare: Bool? = nil, prunable: Bool? = nil, dirty: Bool? = nil,
                changes: Int? = nil, lastCommitAt: Double? = nil) {
        self.path = path; self.branch = branch; self.workspaceId = workspaceId; self.isMain = isMain
        self.detached = detached; self.bare = bare; self.prunable = prunable; self.dirty = dirty
        self.changes = changes; self.lastCommitAt = lastCommitAt
    }

    /// Bare and prunable checkouts cannot be opened: the list leaves them out.
    public var usable: Bool { bare != true && prunable != true }
}

/// A command's journal record (`command.get`).
public struct CommandRecordInfo: Equatable, Sendable {
    public enum State: Equatable, Sendable {
        case accepted, dispatching, submitted, failed, outcomeUnknown
        case other(String)

        /// Still on its way: neither carried out, failed nor unknown.
        public var inFlight: Bool { self == .accepted || self == .dispatching }
    }

    public var id: String
    public var kind: String
    public var state: State
    public var resultJSON: String?
    public var errorCode: String?
    public var errorMessage: String?
    /// The refusal's word (`error.details.reason`), when the error carries one.
    public var errorReason: String?
    /// A refused message that may be sent anyway (`error.details.overridable`; `launch.send` with `force`).
    public var errorOverridable = false
    /// A refusal for a screen not recognised (`error.details.diagnosis`).
    public var errorDiagnosis: ScreenDiagnosisValue?
    /// Where a composed `pane.move` that stopped part-way left the pane (`error.details.placed`).
    public var errorPlaced: String?
    /// Which name a `worktree.create` `name_taken` is about (`error.details.conflict`: `branch`, `path`).
    public var errorConflict: String?
    /// The objects the command acts on (what is marked pending), when reported.
    public var workspaceId: String?
    public var tabId: String?
    public var paneId: String?
    public var terminalId: String?

    public init(id: String, kind: String, state: State, resultJSON: String? = nil, errorCode: String? = nil,
                errorMessage: String? = nil) {
        self.id = id; self.kind = kind; self.state = state; self.resultJSON = resultJSON
        self.errorCode = errorCode; self.errorMessage = errorMessage
    }
}

public enum SubmitStatus: String, Equatable, Sendable {
    /// The source carried the command out.
    case accepted
    /// Refused, failed, or never delivered (see the error code).
    case rejected
    /// Not known whether it was carried out; never resubmitted.
    case outcomeUnknown
}

public struct SubmitOutcome: Equatable, Sendable {
    public var commandId: String
    public var status: SubmitStatus
    public var errorCode: String?
    public var errorMessage: String?
    /// The command's result (JSON), e.g. ids of created entities.
    public var resultJSON: String?
    /// The refusal's word (`error.details.reason`: `terminal_busy`, `launch_ended`, …), when there is one.
    public var errorReason: String?
    /// The refusal may be overridden (`error.details.overridable`): `launch.send` again with `force` (03.03 §9).
    public var errorOverridable = false
    /// The refusal's diagnosis of a screen not recognised.
    public var errorDiagnosis: ScreenDiagnosisValue?
    /// Where a composed `pane.move` that stopped part-way left the pane (`error.details.placed`: `right`,
    /// `down`, `own_tab`, `new_tab`).
    public var errorPlaced: String?
    /// Which name a `worktree.create` `name_taken` is about (`error.details.conflict`: `branch`, `path`).
    public var errorConflict: String?
    /// No final record yet: the library follows the command and signals
    /// `commandResolved` once it is final.
    public var tracked: Bool

    public init(commandId: String, status: SubmitStatus, errorCode: String? = nil, errorMessage: String? = nil,
                resultJSON: String? = nil, errorReason: String? = nil, tracked: Bool = false) {
        self.commandId = commandId; self.status = status; self.errorCode = errorCode
        self.errorMessage = errorMessage; self.resultJSON = resultJSON; self.errorReason = errorReason; self.tracked = tracked
    }

}
