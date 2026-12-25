import Foundation
import Observation

/// The app's state root: the stores, the client, and the one bridge task
/// that pulls the client's change signals and applies them to the stores
/// once per main-actor turn (every signal that arrived in between is folded
/// into one refresh).
@MainActor @Observable public final class AppModel {
    public let connection: ConnectionStore
    public let sidebar: SidebarStore
    public let catalog = CatalogStore()
    public let commands = CommandRunner()
    public let dialogs = DialogStore()
    /// The folder list under the Folder field of the open New Workspace or New Worktree (nil: neither is open).
    public var pathSuggestions: PathSuggestions? { dialogs.pathSuggestions }
    public let shortcuts: ShortcutStore
    public let terminalSettings: TerminalSettings
    /// The app icon chosen in Settings (Cursor by default).
    public let appIcon: AppIconPreference
    public let preferences: AppPreferences
    public let window: WindowState
    /// When this device last showed each workspace (one input of Recent; WorkspaceVisits.swift).
    public let visits: WorkspaceVisits
    /// Chat sessions, pane modes and drafts.
    public let chats: ChatStore
    /// Settings › Agents, launch placeholders and the launch commands' late answers (AgentLaunch.swift).
    public let launches: LaunchStore
    /// Panes shown from the moment a create is confirmed until the catalog lists them (PendingPanes.swift).
    public let pendingPanes = PendingPaneStore()
    /// Maximize and Restore through Herdr's zoom on their way (LayoutChange.swift).
    public let zoomChanges = ZoomChanges()
    /// The last copy a command made for a pane (Copy Herdr Address): the pane's copy pill says it.
    public internal(set) var paneCopy: PaneCopy?
    /// This platform draws the agent choice (New Tab, Split, Start Agent… and the
    /// Agent row of New Workspace / New Worktree). Without it every create opens a shell.
    @ObservationIgnored public var offersAgentPick = false
    /// The Option key is held now: a create inverts Settings › Agents (the platform reads its keyboard),
    /// unless ⌥ is part of the shortcut that ran it (`keyPressed`, `agentChoiceInverted`).
    @ObservationIgnored public var optionKeyHeld: @MainActor () -> Bool = { false }
    /// The key being handled now (the platform's current key press), nil while a click runs a command.
    @ObservationIgnored public var keyPressed: @MainActor () -> KeyChord? = { nil }
    /// The file panel: its width state, the rows of file tabs, the tree's side (docs/01-overview/01.04).
    public let filePanel: FilePanelStore
    /// Tests: a files API instead of the client's.
    @ObservationIgnored public var filesOverride: (any FilesAPI)? { didSet { clientReplaced() } }
    /// Tests: a git API instead of the client's.
    @ObservationIgnored public var gitOverride: (any GitAPI)? { didSet { clientReplaced() } }
    /// Reads waiting for a client or for their machine's link (ClientReads.swift).
    @ObservationIgnored var readWaiters: [UUID: CheckedContinuation<Void, Never>] = [:]
    /// When each machine this client shows unreachable was first shown so (ClientReads.swift).
    @ObservationIgnored var linkDown: [String: Date] = [:]
    /// When the client was attached (nil: none).
    @ObservationIgnored var clientSince: Date?
    /// How long after its machine's link went down a read that fails for it waits (tests shorten it).
    @ObservationIgnored public var readLinkWait: TimeInterval = AppModel.readLinkWaitDefault
    /// The Files tab's tree (`fileTree`); one a replaced client made is closed, and the next client's
    /// tree of its root opens the folders it had open.
    @ObservationIgnored var tree: FileTreeModel?
    /// Forwards of localhost links (docs/01-overview/01.06; the sidebar's ⇄).
    public let forwards = ForwardStore()
    /// Where a web link leaves Yahui (`openLink`, Links.swift): set once at launch by each app (the Mac:
    /// the default browser or mail app; iPhone and iPad: `UIApplication.open`). Nothing until then.
    @ObservationIgnored public var openExternal: @MainActor (URL) -> Void = { _ in }
    /// "Don't ask again" of the jump to a Herdr address in a message (HerdrLinks.swift), on this device.
    public let herdrLinks: HerdrLinkPreference
    /// How the platform shows the pane a Herdr address named (to, from: the pane of the message); nil or false: this
    /// window's selection (`jump`). Set by the iPhone's screens.
    @ObservationIgnored public var paneJump: (@MainActor (PaneLocation, PaneLocation?) -> Bool)?
    /// After such a jump the platform offers the way back to the pane before it (the iPhone's Pane menu).
    @ObservationIgnored public var jumpOffersReturn: @MainActor () -> Bool = { false }
    /// Every provider's rate limits and the sidebar footer's meters (Usage.swift).
    public let usage = UsageStore()
    /// Account usage: the assignments, the readings, each machine's tokscale (AccountUsage.swift).
    public let accountUsage = AccountUsageStore()
    /// The preload watches of neighbouring panes' conversations (Preload.swift).
    public let preloads = PreloadStore()
    /// Settings' hidden switches (five taps on the version number): Network debug, Latency debug.
    public let debug: DebugSwitches
    /// The user actions being traced (Latency debug; LatencyTraces.swift).
    public let traces = TraceBook()
    /// The Changes models of the workspaces last shown (`changesModel`).
    @ObservationIgnored var changesModels: [String: ChangesModel] = [:]
    @ObservationIgnored var changesOrder: [String] = []
    /// Back / Forward over focused panes (NavigationHistory.swift). Not persisted.
    public internal(set) var history = NavigationHistory<PaneLocation>()
    @ObservationIgnored var historyRecordPending = false
    @ObservationIgnored var historySkipNext = false
    /// A focused pane the catalog does not list yet, and until when its tab's fallback is not recorded.
    @ObservationIgnored var historyAwaiting: (pane: String, until: Date)?
    /// A pane moved to a new tab or workspace that the window follows once the catalog shows it (PaneMoveFollow.swift).
    @ObservationIgnored var moveFollow: PaneMoveFollow?
    /// Panes moving into another workspace, whose kept state waits for their new id (`PaneHandOver`).
    @ObservationIgnored var paneHandOvers: [PaneHandOver] = []
    /// Where the keyboard focus is (menu-bar targeting). Not persisted.
    public var focusArea: FocusArea = .sidebar
    /// Next / Previous Workspace held on their modifiers (`WorkspaceStepping`): the pending target. Not persisted.
    public internal(set) var workspaceStepping = WorkspaceStepping()
    /// The modifiers the shortcut hints are drawn for (`ShortcutHintActivation`); nil: no hints. The platform's key
    /// handling sets it. Not persisted.
    public var shortcutHintsHeld: KeyChord.Modifiers?
    /// The unplaced terminal shown live over the pane area (`showPeek(terminalId:machineId:)`); nil: none.
    public internal(set) var peek: TerminalPeek?
    /// The Settings page to show when Settings opens (a menu asked for it).
    public var settingsPage: String?
    public private(set) var client: (any ClientAPI)?
    var checkingChatSessions: Set<String> = []
    /// How many refreshes the bridge applied (diagnostics, tests).
    public private(set) var refreshCount = 0
    /// How long the last and the longest refresh took on the main actor, in ms (diagnostics).
    @ObservationIgnored public private(set) var refreshMs: (last: Double, max: Double) = (0, 0)
    @ObservationIgnored private var lastFlushNs: UInt64 = 0
    /// The invite file the client was started from, for display.
    public private(set) var inviteSource: String?
    /// The machines the user added, when the app runs its own hub (the
    /// normal Mac app; nil when started from an invite: tests, the iPad).
    public var machineStore: MachineStore? {
        didSet {
            // A machine removed there leaves the machine list (the client
            // otherwise keeps a machine once seen, as unreachable).
            machineStore?.forgetter = { [weak self] hubKey in
                guard let self, let id = self.connection.machines.first(where: { $0.hubKey == hubKey })?.id else { return nil }
                return { [weak self] in self?.client?.forgetMachine(id) }
            }
            machineStore?.namer = { [weak self] m in self?.machineName(m) ?? m.label }
        }
    }
    /// The app's own hub is starting or could not start (built-in hub only).
    public var hubProblem: SetupProblem?
    /// The hub, its listener and the paired devices (the Mac app only).
    public var deviceStore: DeviceStore?
    /// The relay (Settings › Remote Access; the Mac app only).
    public var remoteAccess: RemoteAccessStore?
    /// The app's own update (Settings › Updates, the Update button; a Mac build that carries the
    /// update key only).
    public var updates: UpdateStore?
    /// Project icons from GitHub (ProjectIcons.swift); set by the app (nil in tests and previews).
    public var projectIcons: ProjectIconStore?
    /// The hub credentials changed (new addresses, a machine's own hub
    /// added or retired): the phone saves them all (a JSON array).
    @ObservationIgnored public var onHubCredentials: ((String) -> Void)?
    /// What the platform draws as chat (OnScreen.swift); nil: this window's plates (`windowOnScreen`).
    /// The iPhone's screens read their pane screen.
    @ObservationIgnored public var onScreenReader: (@MainActor () -> OnScreen)? {
        didSet { followOnScreen() }
    }
    /// What the client was told is on screen (OnScreen.swift); nil: this client was not told yet.
    /// Kept because a follow runs again on every change of the selected machine's catalog.
    @ObservationIgnored public internal(set) var onScreenTold: OnScreen?
    /// The current `followOnScreen`; an earlier one's change notice is ignored.
    @ObservationIgnored var onScreenFollow = 0
    /// Something the current follow read changed, and it has not read it again yet.
    @ObservationIgnored var onScreenChanged = false
    /// The panes the platform shows, for `terminal.seen` (SeenMarks.swift); nil: this window's (`windowSeenScope`).
    /// The iPhone's screens read their pane screen.
    @ObservationIgnored public var seenScopeReader: (@MainActor () -> SeenScope?)? {
        didSet { followSeen() }
    }
    /// The terminals `terminal.seen` was sent for, while their status is still `done` (SeenMarks.swift).
    @ObservationIgnored var seenSent: Set<SeenKey> = []
    /// The current `followSeen`; an earlier one's change notice is ignored.
    @ObservationIgnored var seenFollow = 0

    @ObservationIgnored private var bridgeTask: Task<Void, Never>?
    @ObservationIgnored private let inbox = SignalInbox()
    /// Signals of a flush held back after a return to the foreground (`resumed()`).
    @ObservationIgnored private var held = SignalInbox.Dirty()
    /// Until when a connection that turns worse is held back from the screens (nil: no return under way).
    @ObservationIgnored private var resumeUntil: Date?
    /// When the flush now held back was first held back.
    @ObservationIgnored private var heldSince: Date?
    /// The clock of the return's grace (tests set it).
    @ObservationIgnored var now: () -> Date = Date.init

    public init(storage: PreferenceStorage, windowId: String = "main", terminalFontSize: Double? = nil) {
        connection = ConnectionStore(storage: storage)
        sidebar = SidebarStore(storage: storage)
        window = WindowState(id: windowId, storage: storage)
        visits = WorkspaceVisits(storage: storage)
        shortcuts = ShortcutStore(storage: storage)
        terminalSettings = TerminalSettings(storage: storage, defaultFontSize: terminalFontSize)
        appIcon = AppIconPreference(storage: storage)
        preferences = AppPreferences(storage: storage)
        herdrLinks = HerdrLinkPreference(storage: storage)
        chats = ChatStore(storage: storage)
        debug = DebugSwitches(storage: storage)
        launches = LaunchStore(storage: storage)
        filePanel = FilePanelStore(storage: storage, windowId: windowId)
        // "Show right sidebar on launch" decides the inspector at launch, whatever each owner of file tabs remembers.
        window.inspectorVisible = preferences.showInspectorOnLaunch
        filePanel.launch(sidebarShown: window.inspectorVisible)
        // "Show Home first" shapes the sidebar projection (Mac, iPad and iPhone share it).
        sidebar.setHomeFirst(preferences.showHomeFirst)
        preferences.onShowHomeFirst = { [weak self] in self?.sidebar.setHomeFirst($0) }
        // "Group matching projects across machines" shapes it too.
        sidebar.setGroupProjects(preferences.groupProjects)
        preferences.onGroupProjects = { [weak self] in self?.sidebar.setGroupProjects($0) }
        // "Renderer": what draws the chat panes and the file viewer.
        useRenderingEngine(preferences.renderingEngine)
        preferences.onRenderingEngine = { [weak self] in self?.useRenderingEngine($0) }
        sidebar.toasts = commands.toasts
        commands.catalogOf = { [weak self] m in self?.catalog.catalog(m) }
        commands.isShown = { [weak self] m, k, id in self?.isShown(m, k, id) ?? false }
        commands.showObject = { [weak self] m, k, id in self?.showObject(m, k, id) }
        forwards.model = self
        // A visit (a window's or the pane screen's workspace) is told to the workspace's machine.
        visits.send = { [weak self] w in self?.client?.workspaceShown(w) }
        window.onChange = { [weak self] in self?.scheduleHistoryRecord(); self?.preloads.schedule() }
        traces.model = self
        debug.onLatencyTracing = { [weak self] on in self?.traces.setEnabled(on) }
        chats.onHeader = { [weak self] m, conv, caps in
            self?.traces.chatRefreshed(machineId: m, conversationId: conv, capabilitiesJSON: caps)
            self?.preloads.refreshed(machineId: m, conversationId: conv)
        }
        chats.adoptPreload = { [weak self] m, conv, ordinary in self?.preloads.handOver(machineId: m, conversationId: conv, ordinary: ordinary) }
        chats.beforeWatch = { [weak self] in self?.tellOnScreenBeforeWatch() }
        // A pane switched between its chat and its terminal: what preloading plans changed.
        chats.onModeChange = { [weak self] in self?.preloads.schedule() }
        preloads.plan = { [weak self] in self?.planPreloads() }
        preferences.onReducedPreload = { [weak self] in self?.preloads.schedule() }
        preferences.onHiddenUsageGroups = { [weak self] in self?.usageGroupsChanged() }
    }

    // MARK: - Lifecycle

    /// Starts the client from invite text through `makeClient` (YahuiBridge
    /// in the app, a fake in tests).
    public func start(invites: String, source: String?, makeClient: (String) throws -> any ClientAPI) {
        stop()
        inviteSource = source
        do {
            let client = try makeClient(invites)
            attach(client)
        } catch {
            connection.phase = .failed("\(error)")
        }
    }

    /// Uses an already started client.
    public func attach(_ client: any ClientAPI) {
        self.client = client
        clientReplaced()
        sidebar.client = client
        catalog.client = client
        commands.client = client
        chats.client = client
        preloads.open = { [weak client] t in
            guard let client else { throw ChatSendError(code: "offline", message: "the client ended") }
            return try client.preloadConversation(machineId: t.machineId, conversationId: t.conversationId, limit: PreloadPolicy.limit)
        }
        traces.attached(client)
        client.watchAccountUsage()
        // A new client is told what is on screen once, nothing on screen included.
        onScreenTold = nil
        followOnScreen()
        seenSent = []
        followSeen()
        connection.phase = .connecting
        let signals = client.signals()
        let inbox = inbox
        // The reader is not on the main actor: it folds every signal into the
        // inbox and wakes the main actor only when the inbox goes from empty to
        // pending, so all signals that arrive before that turn runs are applied
        // together.
        bridgeTask = Task.detached { [weak self] in
            for await signal in signals {
                if inbox.add(signal) { self?.wake() }
            }
        }
        inbox.addAll()
        scheduleFlush()
    }

    /// Waiting for the app's own hub to start.
    public func connecting() {
        stop()
        connection.phase = .connecting
    }

    public func noInvite() {
        stop()
        connection.phase = .noInvite
    }

    public func failed(_ message: String) {
        stop()
        connection.phase = .failed(message)
    }

    public func stop() {
        bridgeTask?.cancel()
        bridgeTask = nil
        held = SignalInbox.Dirty()
        resumeUntil = nil
        heldSince = nil
        client?.shutdown()
        client = nil
        clientReplaced()
        traces.clientEnded()
        sidebar.client = nil
        catalog.client = nil
        commands.clientEnded()
        commands.client = nil
        preloads.closeAll()
        preloads.open = nil
        chats.closeAll()
        chats.client = nil
        usage.clear()
        accountUsage.clear()
    }

    // MARK: - Bridge

    /// The quota groups this device hides changed: the footer's meters are read and chosen again.
    private func usageGroupsChanged() {
        guard let client else { return }
        usage.refresh(from: client, account: accountUsage.info, hiddenGroups: preferences.hiddenUsageGroups)
        usage.choose(catalogs: catalog.catalogs)
    }

    /// Runs a flush on the main actor soon (from the reader).
    nonisolated func wake() {
        Task { @MainActor [weak self] in self?.flush() }
    }

    private func scheduleFlush() {
        Task { @MainActor [weak self] in self?.flush() }
    }

    /// Applies everything the inbox holds, in one turn.
    func flush() {
        PerfProbe.interval("flush") { flushInbox() }
    }

    private func flushInbox() {
        var d = held
        held = SignalInbox.Dirty()
        d.merge(inbox.take())
        guard let client, d.any else { return }
        if holdsBack(client) {
            held = d
            return
        }
        if d.usage || d.all {
            accountUsage.refresh(from: client)
            usage.refresh(from: client, account: accountUsage.info, hiddenGroups: preferences.hiddenUsageGroups)
        }
        // Only the rate limits changed: nothing else to read.
        guard d.anyButUsage else {
            usage.choose(catalogs: catalog.catalogs)
            return
        }
        let started = Date()
        defer {
            let ms = Date().timeIntervalSince(started) * 1000
            refreshMs = (ms, max(refreshMs.max, ms))
        }
        refreshCount += 1
        #if DEBUG
        // Flushes and those within a frame (16.7 ms) of the one before (counted for performance runs).
        PerfProbe.count("flush")
        let now = DispatchTime.now().uptimeNanoseconds
        if now &- lastFlushNs < 16_700_000 { PerfProbe.count("flush.sameFrame") }
        lastFlushNs = now
        #endif
        let before = catalog.catalogs
        let beforeOrder = workspaceOrder
        let beforeTab = displayedTab
        let beforeFocus = beforeTab.flatMap { window.focusedPane(in: $0) }
        let beforeTabs = tabs.map(\.id)
        endMoveFollowIfSelectionChanged()
        connection.refresh(from: client)
        followLinks()
        machineStore?.hubListChanged(connection.hubLinks)
        catalog.setHerdrMachines(connection.machines)
        let watchesChanged = catalog.setDisplayed(Set(connection.machines.map(\.id)))
        if watchesChanged || d.all || d.connection {
            catalog.refresh(catalog.watched, from: client)
        } else {
            catalog.refresh(d.machines, from: client)
        }
        // Command outcomes alone do not change the projection. Machine,
        // route, catalog and group events may all affect its contents.
        if d.all || d.connection || !d.machines.isEmpty || d.groups {
            sidebar.refresh(from: client)
        }
        pendingPanes.catalogChanged(catalog.catalogs)
        attachSelectedRow()
        pruneWindow()
        fallBackIfSelectionGone(before: before, order: beforeOrder)
        fallBackIfTabOrPaneGone(tab: beforeTab, tabOrder: beforeTabs, focused: beforeFocus)
        applyPaneHandOvers()
        applyMoveFollow()
        let catalogs = catalog.catalogs
        commands.catalogChanged(catalogs)
        launches.catalogChanged(catalogs)
        usage.choose(catalogs: catalogs)
        pruneChats()
        reconcileDialogs(before: before)
        scheduleHistoryRecord()
        for (_, record) in d.resolved { commands.resolved(record); launches.resolved(record) }
        for id in d.unconfirmed { commands.unconfirmed(commandId: id); launches.unconfirmed(id) }
        if d.lagged, let following = client.followedCommands() { commands.reconcileFollowed(Set(following)) }
        if d.credentials, let text = client.hubCredentials() { onHubCredentials?(text) }
        traces.catalogChanged()
        preloads.schedule()
    }

    /// The selected workspace left a current catalog (closed, a worktree
    /// removed): select its repository's main workspace when there is one,
    /// else the next workspace on the same machine, else the previous, else
    /// the machine's row, never a row that no longer exists.
    private func fallBackIfSelectionGone(before: [String: CatalogSnapshot], order: [WorkspaceRef]) {
        guard let ref = window.selectedWorkspace, let c = catalog.catalog(ref.machineId),
              c.workspace(ref.workspaceId) == nil, !c.stale,
              let gone = before[ref.machineId]?.workspace(ref.workspaceId) else { return }
        if gone.isLinkedWorktree, let key = gone.repoKey,
           let main = c.workspaces.first(where: { $0.repoKey == key && !$0.isLinkedWorktree }) ?? c.workspaces.first(where: { $0.repoKey == key }) {
            select(workspace: WorkspaceRef(machineId: ref.machineId, workspaceId: main.id))
            return
        }
        let sameMachine = order.filter { $0.machineId == ref.machineId }.map(\.workspaceId)
        let alive = Set(c.workspaces.map(\.id))
        if let next = SelectionPolicy.neighbour(of: ref.workspaceId, in: sameMachine, stillThere: alive) {
            select(workspace: WorkspaceRef(machineId: ref.machineId, workspaceId: next))
        } else {
            let machineRow = sidebar.tree.allRows.first { $0.kind == .machine && $0.machineId == ref.machineId }
            window.select(row: machineRow, workspace: nil)
        }
    }

    /// A workspace selected before the sidebar had its row (New Workspace
    /// selects the result as the catalog reports it; the sidebar's tree may
    /// follow a refresh later) gets its row once the row exists. Without it
    /// the list highlighted nothing and Return on the row renamed nothing
    /// (`selectedRow` was nil).
    private func attachSelectedRow() {
        guard let ref = window.selectedWorkspace, selectedRow == nil,
              let row = sidebar.tree.allRows.first(where: { $0.kind == .workspace && $0.machineId == ref.machineId && $0.workspaceId == ref.workspaceId })
        else { return }
        window.select(row: row, workspace: ref)
    }

    /// The displayed tab closed: its right neighbour, else the left.
    /// The focused pane closed: the next pane in the tab's order, else the previous.
    /// Tabs and panes as shown (a pending pane is not gone).
    private func fallBackIfTabOrPaneGone(tab: TabInfo?, tabOrder: [String], focused: String?) {
        guard let tab, let ref = window.selectedWorkspace, ref.workspaceId == tab.workspaceId,
              let c = catalog.catalog(ref.machineId), !c.stale, c.workspace(ref.workspaceId) != nil else { return }
        let shown = shownTabs(ref)
        if !shown.contains(where: { $0.id == tab.id }) {
            if let next = SelectionPolicy.neighbour(of: tab.id, in: tabOrder, stillThere: Set(shown.map(\.id))) {
                window.selectTab(next, in: ref.workspaceId)
            }
        } else if let focused, let now = shown.first(where: { $0.id == tab.id }), !now.paneIds.contains(focused) {
            if let next = SelectionPolicy.neighbour(of: focused, in: tab.paneIds, stillThere: Set(now.paneIds)) {
                window.focusPane(next, in: tab.id)
            }
        }
    }

    /// Runs a pending flush now (tests).
    public func flushNow() { flush() }

    /// Re-reads everything now (the debug control socket after a fault change).
    public func refreshAll() {
        inbox.addAll()
        flush()
    }

    // MARK: - Back in the foreground

    /// How long a connection that turned worse after a return to the
    /// foreground is held back from the screens. A link that died while the
    /// app was suspended is dialled again at once and is usually back within
    /// it: four round trips (TCP, TLS, the hello with the machine list, the
    /// catalog), 0.2–0.6 s at 50–150 ms, about twice that through the relay.
    /// Longer would hide a real outage; shorter would flash "offline" over a
    /// reconnect that is about to succeed.
    public static let resumeGrace: TimeInterval = 1.5
    /// How long after the return a newly worse connection is still held
    /// back: the client's check of the links that look alive (a `hub.ping`
    /// unanswered within 2 s drops the link and dials again) plus a margin.
    public static let resumeWindow: TimeInterval = 3

    /// Back in the foreground (iPhone, iPad): the client checks every link
    /// at once (dials what is down without waiting, pings what is up), and
    /// the screens go on showing what they showed: a worse state (a hub,
    /// machine or catalog that was live and is not) is shown only if it
    /// lasts `resumeGrace`. Everything is re-read now.
    public func resumed() {
        resumeUntil = now().addingTimeInterval(Self.resumeWindow)
        heldSince = nil
        // What is on screen goes first when the links come back: told before they are checked. The
        // caller (the iPhone's and iPad's return to the foreground) has set `windowVisible` already.
        // The Mac does not call this: its window's visibility follows its occlusion (WindowState).
        followOnScreen()
        client?.recheckConnections()
        refreshAll()
    }

    /// Whether this flush is held back (`resumed()`): it would show a worse
    /// connection than the screens show, within the window after the return
    /// and for at most the grace. A held-back flush runs again with the
    /// next signal, and once the grace has passed.
    private func holdsBack(_ client: any ClientAPI) -> Bool {
        guard let until = resumeUntil else { return false }
        let t = now()
        if let since = heldSince, t.timeIntervalSince(since) >= Self.resumeGrace {
            // Still worse after the grace: shown as it is.
            resumeUntil = nil
            heldSince = nil
            return false
        }
        guard isWorse(client) else {
            heldSince = nil
            if t >= until { resumeUntil = nil }
            return false
        }
        if heldSince == nil {
            guard t < until else {
                resumeUntil = nil
                return false
            }
            heldSince = t
            Task { @MainActor [weak self] in
                try? await Task.sleep(for: .seconds(Self.resumeGrace))
                self?.flush()
            }
        }
        return true
    }

    /// The client's state is worse than the screens show: a hub shown
    /// connected is not, a machine shown reachable is not, or a catalog
    /// shown current is stale or gone.
    private func isWorse(_ client: any ClientAPI) -> Bool {
        let hubs = client.hubs()
        for h in connection.hubs where h.connected {
            if !hubs.contains(where: { $0.gatewayId == h.gatewayId && $0.connected }) { return true }
        }
        let machines = client.machines()
        for m in connection.machines where m.reachable {
            if machines.contains(where: { $0.id == m.id && !$0.reachable }) { return true }
        }
        for m in catalog.watched where catalog.catalog(m)?.stale == false {
            if client.catalog(machineId: m)?.stale != false { return true }
        }
        return false
    }

    private func pruneWindow() {
        // Only once every displayed machine has a catalog: a missing catalog is not a deletion.
        guard !catalog.watched.isEmpty, catalog.watched.allSatisfy({ catalog.catalogs[$0] != nil }) else { return }
        let all = catalog.catalogs.values
        window.prune(knownTabs: Set(all.flatMap { $0.tabs.map(\.id) }).union(pendingPanes.tabIds),
                     knownWorkspaces: Set(all.flatMap { $0.workspaces.map(\.id) }).union(pendingPanes.workspaceIds))
        handOverMaximizes()
    }

    // MARK: - Selection

    /// The selected row without its status (from the sidebar's shape): its readers (menus, the
    /// footer, the inspector) are not evaluated again when an agent's status changes.
    public var selectedRow: SidebarRow? { window.selectedRowId.flatMap { sidebar.shape.row($0) } }

    public var selectedWorkspaceRef: WorkspaceRef? { window.selectedWorkspace }

    public var selectedWorkspace: WorkspaceInfo? { window.selectedWorkspace.flatMap { catalog.workspace($0) } }

    public var selectedMachine: MachineInfo? { window.selectedWorkspace.flatMap { connection.machine($0.machineId) } }

    /// The selected workspace's tabs in order, with the panes being created here (`shownTabs`).
    public var tabs: [TabInfo] { window.selectedWorkspace.map { shownTabs($0) } ?? [] }

    /// The tab the window displays.
    public var displayedTab: TabInfo? { window.selectedWorkspace.flatMap { displayedTab(of: $0) } }

    /// The tab the window displays for a workspace: the one it remembers while that exists, else the
    /// source's active tab, else the first (with the panes being created here). The one derivation:
    /// the window, preloading and what is on screen (OnScreen.swift) all read it.
    public func displayedTab(of ref: WorkspaceRef) -> TabInfo? {
        window.displayedTab(in: shownTabs(ref), workspace: catalog.workspace(ref))
    }

    public var displayedCatalog: CatalogSnapshot? { window.selectedWorkspace.flatMap { catalog.catalog($0.machineId) } }

    /// The runtime of the selected workspace.
    public var selectedRuntime: RuntimeInfo? {
        guard let ref = window.selectedWorkspace, let ws = selectedWorkspace else { return nil }
        return catalog.runtime(machineId: ref.machineId, runtimeId: ws.runtimeId)
    }

    /// Commands may go to the selected workspace's runtime (reachable, live, current catalog).
    public var selectionWritable: Bool {
        guard let m = selectedMachine, m.reachable, !m.needsUpgrade, !m.readOnly, let rt = selectedRuntime, rt.live,
              let c = displayedCatalog, !c.stale else { return false }
        return true
    }

    public func select(rowId: String?) {
        // A selected row takes the keyboard's place from a terminal's line.
        if sidebar.terminalCursor != nil { sidebar.terminalCursor = nil }
        guard let rowId, let row = sidebar.tree.row(rowId) else {
            window.select(row: nil, workspace: nil)
            return
        }
        switch row.kind {
        case .workspace:
            if let m = row.machineId, let w = row.workspaceId {
                window.select(row: row, workspace: WorkspaceRef(machineId: m, workspaceId: w))
            } else {
                window.select(row: row, workspace: nil)
            }
        case .agent:
            // An agent row shows the workspace and tab of its first pane, focused on it.
            if let m = row.machineId, let t = row.terminalId, let at = agentPane(terminalId: t, machineId: m) {
                window.select(row: row, workspace: WorkspaceRef(machineId: m, workspaceId: at.workspaceId))
                window.selectTab(at.tabId, in: at.workspaceId)
                window.focusPane(at.paneId, in: at.tabId)
            } else {
                window.select(row: row, workspace: nil)
            }
        case .project, .machine, .home:
            window.select(row: row, workspace: nil)
        }
    }

    /// Selects a workspace directly (restoration, the control socket).
    public func select(workspace ref: WorkspaceRef) {
        let row = sidebar.tree.allRows.first { $0.kind == .workspace && $0.machineId == ref.machineId && $0.workspaceId == ref.workspaceId }
        window.select(row: row, workspace: ref)
    }

    public func selectTab(_ tab: TabInfo) { window.selectTab(tab.id, in: tab.workspaceId) }
}

/// Signals folded until the main actor takes them (thread-safe).
final class SignalInbox: @unchecked Sendable {
    struct Dirty {
        var connection = false
        var all = false
        var machines: Set<String> = []
        var resolved: [(String, CommandRecordInfo)] = []
        var unconfirmed: [String] = []
        /// Events were lost (the library's outcomes among them, maybe).
        var lagged = false
        var credentials = false
        /// A provider's rate limits changed.
        var usage = false
        /// A store's Workspace Groups changed (the sidebar is re-read).
        var groups = false
        var anyButUsage: Bool { connection || all || !machines.isEmpty || !resolved.isEmpty || !unconfirmed.isEmpty || credentials || groups }
        var any: Bool { anyButUsage || usage }

        /// Adds what came later (`newer`).
        mutating func merge(_ newer: Dirty) {
            connection = connection || newer.connection
            all = all || newer.all
            machines.formUnion(newer.machines)
            resolved += newer.resolved
            unconfirmed += newer.unconfirmed
            lagged = lagged || newer.lagged
            credentials = credentials || newer.credentials
            usage = usage || newer.usage
            groups = groups || newer.groups
        }
    }

    private let lock = NSLock()
    private var dirty = Dirty()

    /// Adds a signal; true when the inbox was empty (the caller wakes the main actor).
    func add(_ signal: ClientSignal) -> Bool {
        lock.lock(); defer { lock.unlock() }
        let wasEmpty = !dirty.any
        switch signal {
        case .hubs, .discoverySettled, .route: dirty.connection = true
        case .machines: dirty.all = true
        case .lagged: dirty.all = true; dirty.lagged = true
        case .catalogs(let ids): dirty.machines.formUnion(ids)
        case let .commandResolved(m, record): dirty.resolved.append((m, record))
        case let .commandUnconfirmed(_, id, _): dirty.unconfirmed.append(id)
        case .hubCredentials: dirty.credentials = true; dirty.connection = true
        case .usage: dirty.usage = true
        case .groups: dirty.groups = true
        }
        return wasEmpty
    }

    func addAll() {
        lock.lock(); defer { lock.unlock() }
        dirty.all = true
    }

    func take() -> Dirty {
        lock.lock(); defer { lock.unlock() }
        let d = dirty
        dirty = Dirty()
        return d
    }
}
