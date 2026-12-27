#if os(iOS) && DEBUG
import AppState
import Foundation

/// Debug builds with `YAHUI_UITEST_DEMO` (PhoneTabsTests: Home's tabs and
/// their screenshots without a hub): three machines with projects, a
/// repository with two worktrees, a project on two machines, a Home
/// workspace, agents that wait on the user, an offline machine and two
/// Workspace Groups (one kept on an offline machine). The
/// catalogs and the sidebar projection are made here the way the library
/// makes them (rules 1–5 of `yahui_client::sidebar`, machine order included,
/// so a drag in Settings › Machines reorders the Machines tab). One
/// conversation (DemoConversation: kingfish's agent, fix-sync's Antigravity CLI and studio's carousel Codex) and each repository's
/// checkouts (Open Worktree); Home's workspace commands (create, rename, close, move) change the catalog and
/// the projection follows; other commands and views fail. All names are made up.
final class DemoClient: ClientAPI, @unchecked Sendable {
    /// When this client was made (its account usage reading's time, DemoAccountUsage.swift).
    let made = Date()
    /// `chat`: the pane's terminal is bound to a demo conversation (DemoConversation: the chat page and the
    /// native message box, PhoneComposerTests); `conversation` is its id, each with its own made-up transcript.
    private struct Pane {
        var title: String? = nil; var agent: String? = nil; var status: String? = nil; var chat = false
        var conversation = DemoConversation.id
    }
    private struct Work {
        let label: String
        var repo: String? = nil
        var linked = false
        var home = false
        let tabs: [(String, Pane)]
        /// Tabs (by label) split in two: a second pane beside the first (the iPad's tab overview draws both).
        var split: Set<String> = []
        /// The second pane of a split tab (chat: the iPad's pane drags carry a chat plate and a terminal plate).
        var second = Pane(title: "Scratch")
        /// A third pane under the second (the split tab's right side split in two).
        var third: Pane? = nil
        /// The workspace's id when it is not the fleet's place (`current`).
        var id: String? = nil
        /// Its runtime as the catalog has it (`current`).
        var runtime: String? = nil
        /// Its hue in degrees, as a source reports it (its colour block leads its rows); kingfish and fix-sync have
        /// none, so a row led by the folder and one by the worktree glyph stay in the lists.
        var hue: Int? = nil
    }
    private struct Machine { let id, label: String; let reachable: Bool; let route: MachineRouteKind?; let work: [Work] }

    private static let fleet: [Machine] = [
        Machine(id: "m-studio", label: "studio", reachable: true, route: .direct, work: [
            Work(label: "~", home: true, tabs: [("1", Pane())], hue: 210),
            Work(label: "yahui", repo: "yahui", tabs: [("review", Pane(title: "Tab bar", agent: "claude", status: "blocked")),
                                                       ("2", Pane())], hue: 265),
            Work(label: "tab-bar", repo: "yahui", linked: true, tabs: [("1", Pane(agent: "codex", status: "blocked"))], hue: 30),
            Work(label: "fix-sync", repo: "yahui", linked: true, tabs: [("sync", Pane(title: "Sync", agent: "agy", status: "working", chat: true))]),
            Work(label: "meadow", repo: "meadow", tabs: [("bench", Pane(title: "Compaction", agent: "claude", status: "blocked")),
                                                         ("logs", Pane()), ("notes", Pane()), ("deploy", Pane()),
                                                         ("docs", Pane(title: "Docs", agent: "pi", status: "idle"))],
                 split: ["notes"], second: Pane(title: "Scratch", agent: "claude", status: done ? "done" : nil, chat: true), hue: 140),
            Work(label: "carousel", repo: "carousel", tabs: [("main", Pane(agent: "codex", status: "working", chat: true))], hue: 330),
        ] + (homes ? [Work(label: "notes", home: true, tabs: [("1", Pane())], hue: 95),
                      Work(label: "scratch", home: true, tabs: [("1", Pane())], hue: 20)] : [])),
        Machine(id: "m-build", label: long ? "build-box-in-the-north-rack-beside-the-window" : "build-box", reachable: true, route: .viaHub, work: [
            Work(label: "carousel", repo: "carousel", tabs: [("index", Pane(title: "Index build", agent: "codex", status: "blocked"))], hue: 55),
            Work(label: "kingfish", repo: "kingfish", tabs: [("1", Pane(agent: "claude", status: done ? "done" : "idle", chat: true))],
                 split: chats ? ["1"] : [], second: Pane(title: "Review", agent: "claude", status: "idle", chat: true,
                                                        conversation: DemoConversation.id + "-review"),
                 third: !threeChats ? nil : ticker ? Pane(title: "Ticker")
                     : Pane(title: "Notes", agent: "claude", status: "idle", chat: true, conversation: DemoConversation.id + "-notes")),
        ]),
        Machine(id: "m-pi", label: "pi-lab", reachable: false, route: nil, work: [
            Work(label: "sensors", tabs: [("1", Pane())], hue: 185),
        ]),
    ]

    /// The commands the pane screen and the management dialogs offer (those `submit` does not carry out fail: the
    /// debug state names the last one).
    private static let capabilities = ["tab.create", "tab.rename", "tab.close", "tab.move", "pane.rename", "pane.close", "pane.split",
                                       "workspace.create", "workspace.rename", "workspace.close", "workspace.move", "worktree.list", "worktree.open",
                                       "worktree.create", "worktree.remove", "worktree.remove:path", "pane.swap", "pane.move",
                                       "pane.move:other_workspace", "layout.set_ratio", "tab.mute", "terminal.mute", "terminal.seen"]

    /// The pane drops' entries: Herdr's composed ones, or with `YAHUI_UITEST_DEMO_DIRECT_DROPS` the direct ones. The
    /// demo carries out both in one step, to the final layout.
    private static let dropEntries = ProcessInfo.processInfo.environment["YAHUI_UITEST_DEMO_DIRECT_DROPS"] != nil
        ? ["pane.move:same_tab", "pane.move:left_up", "pane.swap:cross_tab"]
        : ["pane.move:composed_left_up", "pane.move:composed_same_tab", "pane.move:composed_same_tab_left_up"]
    private static func supports(_ entry: String) -> Bool { dropEntries.contains(entry) }

    /// With `YAHUI_UITEST_DEMO_NO_PANE_MOVE` (PadDropTests): the runtime has no `pane.move`, so a plate of another tab
    /// offers nothing.
    private static let noPaneMove = ProcessInfo.processInfo.environment["YAHUI_UITEST_DEMO_NO_PANE_MOVE"] != nil

    /// With `YAHUI_UITEST_DEMO_PART_MOVE` set to a `details.placed` word (`right`, `down`, `own_tab`, `new_tab`;
    /// PadDropTests): a composed move stops part-way, the pane left there, and fails with `layout_conflict`.
    private static let partMove = ProcessInfo.processInfo.environment["YAHUI_UITEST_DEMO_PART_MOVE"]

    /// With `YAHUI_UITEST_DEMO_DROP_ANSWER` (PadDropTests' landings): `pane.swap` and `pane.move` are answered 1.5 s late,
    /// carried out (`slow`) or refused with nothing changed (`refuse`).
    private static let dropAnswer = ProcessInfo.processInfo.environment["YAHUI_UITEST_DEMO_DROP_ANSWER"]

    /// With `YAHUI_UITEST_DEMO_CHATS` (PadChatPlateTests): kingfish's tab split in two chat panes, each on its own
    /// demo conversation, so the iPad shows two chat plates.
    private static let chats = ProcessInfo.processInfo.environment["YAHUI_UITEST_DEMO_CHATS"] != nil
    /// With `YAHUI_UITEST_DEMO_CHATS=3` (PadZeroKitChatTests): a third chat pane, Notes, under Review.
    private static let threeChats = ProcessInfo.processInfo.environment["YAHUI_UITEST_DEMO_CHATS"] == "3"
    /// With `YAHUI_UITEST_DEMO_TICKER` as well (PadDropTests' landings): that third pane is a shell, Ticker, whose
    /// terminal prints a numbered line every half second (`DemoTicker`), a plate whose content changes while another
    /// is carried. Its view is the only one that opens.
    private static let ticker = threeChats && ProcessInfo.processInfo.environment["YAHUI_UITEST_DEMO_TICKER"] != nil
    /// The ticker's tab and terminal (kingfish's first tab, its third pane).
    private static let tickerTab = "m-build-w1-t0", tickerTerminal = "m-build-w1-t0-x3"

    /// With `YAHUI_UITEST_DEMO_MUTED` (PhoneTabsTests): meadow's bench tab muted, so its waiting agent (Compaction)
    /// is in no Needs you row, badge or dot, and its capsule, tab row and tile draw the muted glyph.
    private static let mutedTab = ProcessInfo.processInfo.environment["YAHUI_UITEST_DEMO_MUTED"] != nil

    /// With `YAHUI_UITEST_DEMO_DONE` (SeenTests): kingfish's agent and meadow's Scratch (the notes tab's second pane)
    /// have finished a turn nobody has looked at (`done`), until a `terminal.seen` turns them `idle`.
    private static let done = ProcessInfo.processInfo.environment["YAHUI_UITEST_DEMO_DONE"] != nil

    /// With `YAHUI_UITEST_DEMO_HOMES` (HomeMarkTests): two more workspaces in studio's home folder, notes and scratch,
    /// beside its home workspace `~`.
    private static let homes = ProcessInfo.processInfo.environment["YAHUI_UITEST_DEMO_HOMES"] != nil

    /// With `YAHUI_UITEST_DEMO_STILL` (HomeFoldTests): no agent works (each working one is idle), so no coin's arc turns
    /// and XCUITest finds the lists at rest.
    private static let still = ProcessInfo.processInfo.environment["YAHUI_UITEST_DEMO_STILL"] != nil
    private static func status(_ s: String?) -> String? { still && s == "working" ? "idle" : s }

    /// With `YAHUI_UITEST_DEMO_RECONNECT` (PadSidebarUsageTests' pictures): the offline machine's route reconnects.
    private static let reconnect = ProcessInfo.processInfo.environment["YAHUI_UITEST_DEMO_RECONNECT"] != nil

    /// With `YAHUI_UITEST_DEMO_LONG` (PadWindowTests' screenshots): build-box has a long name and a second Herdr
    /// instance, `nightly`, which runs its last workspace, so its sections' headers carry the instance.
    private static let long = ProcessInfo.processInfo.environment["YAHUI_UITEST_DEMO_LONG"] != nil
    private static func runtimeId(_ m: Machine, _ workspace: Int) -> String {
        long && m.id == "m-build" && workspace == m.work.count - 1 ? m.id + "-r2" : m.id + "-r"
    }

    /// With `YAHUI_UITEST_DEMO_AGENTS` (PadDialogsTests' screenshots): agents the machines can start, so New Tab
    /// asks which and the create forms offer the tiles. Off by default: New Tab then opens a shell at once.
    private static let agents = ProcessInfo.processInfo.environment["YAHUI_UITEST_DEMO_AGENTS"] != nil
    private static let launchers = [LauncherInfo(agent: "claude", name: "Claude Code"), LauncherInfo(agent: "codex", name: "Codex")]

    /// With `YAHUI_UITEST_DEMO_LAUNCH` set to a launch's state (`starting`, `asking`, `needs_terminal`, `signed_out`;
    /// ZeroKitTouchChatTests): kingfish's agent is being started, no conversation bound yet. `launch.answer` writes the
    /// answer to `answer.out` in `YAHUI_CTL`, and the launch goes on starting.
    private static let launchState = ProcessInfo.processInfo.environment["YAHUI_UITEST_DEMO_LAUNCH"]

    private static func launch(_ state: String) -> TerminalLaunchInfo {
        let json: String
        var reason: String?
        switch state {
        case "asking":
            json = #"{"id":"l1","agent":"claude","name":"Claude Code","state":"asking","ask":{"id":"trust","kind":"question","title":"Trust the files in this folder?","options":[{"id":"yes","label":"Yes, continue","kind":"allow_once"},{"id":"no","label":"No, exit","kind":"reject_once"}]}}"#
        case "needs_terminal":
            reason = "screen_unknown"
            json = #"{"id":"l1","agent":"claude","name":"Claude Code","state":"needs_terminal","reason":"screen_unknown","overridable":true,"detail":"An unfamiliar prompt","diagnosis":{"screen_shape":"rule(─,full)\nprompt(›,bold)\nhint(dim)","agent_version":"2.0.1"}}"#
        case "signed_out":
            reason = "signed_out"
            json = #"{"id":"l1","agent":"claude","name":"Claude Code","state":"needs_terminal","reason":"signed_out","detail":"Run /login in the terminal"}"#
        default:
            json = #"{"id":"l1","agent":"claude","name":"Claude Code","state":"starting"}"#
        }
        let word = state == "signed_out" ? "needs_terminal" : state
        return TerminalLaunchInfo(id: "l1", agent: "claude", name: "Claude Code", state: .init(word: word), reason: reason, json: json)
    }

    /// `launch.answer`: the answer written to `answer.out` in `YAHUI_CTL`; the ask goes, the launch starts on.
    private func answerLaunch(_ machineId: String, _ input: [String: Any]) throws -> SubmitOutcome {
        guard let terminal = input["terminal_id"] as? String else { throw Unavailable() }
        let record: [String: Any] = ["request": input["request_id"] as Any? ?? NSNull(), "option": input["option_id"] as Any? ?? NSNull()]
        if let dir = ProcessInfo.processInfo.environment["YAHUI_CTL"], let data = try? JSONSerialization.data(withJSONObject: record, options: .sortedKeys) {
            try? data.write(to: URL(fileURLWithPath: dir).appendingPathComponent("answer.out"))
        }
        let signal: AsyncStream<ClientSignal>.Continuation? = lock.withLock {
            guard var c = catalogs[machineId], let i = c.terminals.firstIndex(where: { $0.id == terminal }), c.terminals[i].launch != nil else { return nil }
            c.terminals[i].launch = Self.launch("starting")
            c.revision = String((Int(c.revision) ?? 1) + 1)
            catalogs[machineId] = c
            return continuation
        }
        guard let signal else { throw Unavailable() }
        signal.yield(.catalogs([machineId]))
        return SubmitOutcome(commandId: "demo-launch.answer", status: .accepted)
    }

    /// With `YAHUI_UITEST_DEMO_HELD` set to seconds (StartCacheTests): a start as the client library makes it from the
    /// state it kept (01.01 §6.5) while the hubs have not answered yet. For that long the hub is not connected, discovery
    /// has not settled, the machines are listed without a route and every catalog is the kept one (stale: nothing may
    /// act on it); the projection draws the rows as last seen. Then the live state takes over, the same ids, and the
    /// signals say so as the first answers would.
    static let heldFor = ProcessInfo.processInfo.environment["YAHUI_UITEST_DEMO_HELD"].flatMap(TimeInterval.init)

    /// Under `lock`: pane swaps and moves change them.
    private var catalogs: [String: CatalogSnapshot]
    /// Under `lock`: the start's kept state is shown (`heldFor`).
    private var held = DemoClient.heldFor != nil
    private let lock = NSLock()
    private var continuation: AsyncStream<ClientSignal>.Continuation?

    /// The live state takes over from the kept one (`heldFor`).
    private func goLive() {
        let signal = lock.withLock { () -> AsyncStream<ClientSignal>.Continuation? in
            held = false
            return continuation
        }
        guard let signal else { return }
        let answers: [ClientSignal] = [.hubs, .machines, .discoverySettled, .catalogs(Self.fleet.map(\.id))]
        for s in answers { signal.yield(s) }
    }

    init() {
        var out: [String: CatalogSnapshot] = [:]
        for m in Self.fleet {
            let rt = m.id + "-r"
            var runtime = RuntimeInfo(id: rt, backend: "herdr", sessionName: "default", epoch: "e1", live: m.reachable,
                                      capabilities: (Self.capabilities + Self.dropEntries + (Self.agents ? ["agent.launch"] : []))
                                          .filter { !Self.noPaneMove || $0 != "pane.move" })
            if Self.agents { runtime.launchers = Self.launchers }
            // Settings › Machines' versions line: each machine's Herdr (the offline one's last known).
            runtime.backendVersion = "0.9.5"
            var c = CatalogSnapshot(machineId: m.id, stale: !m.reachable, runtimes: [runtime], home: "/Users/example")
            if Self.long, m.id == "m-build" {
                var nightly = runtime
                nightly.id = m.id + "-r2"
                nightly.sessionName = "nightly"
                c.runtimes.append(nightly)
            }
            for (wi, w) in m.work.enumerated() {
                let wid = Self.workspaceId(m, wi)
                let rt = Self.runtimeId(m, wi)
                var tabIds: [String] = []
                // Herdr's own IDs of the panes, numbered in their workspace (`w1:t2:p3`, as a Herdr runtime's catalog has
                // them after the machine): the pane menus' Copy Herdr Address.
                var herdrPanes = 0
                for (ti, (label, p)) in w.tabs.enumerated() {
                    let tid = "\(wid)-t\(ti)", pid = "\(tid)-p", xid = "\(tid)-x"
                    let herdrTab = "w\(wi + 1):t\(ti + 1)"
                    herdrPanes += 1
                    let herdrPane = "\(herdrTab):p\(herdrPanes)"
                    tabIds.append(tid)
                    if w.split.contains(label) {
                        let pid2 = "\(tid)-p2", xid2 = "\(tid)-x2"
                        herdrPanes += 1
                        let pid3 = "\(tid)-p3", xid3 = "\(tid)-x3"
                        let right: LayoutTree = w.third == nil ? .pane(pid2) : .split(.vertical, ratio: 0.5, first: .pane(pid2), second: .pane(pid3))
                        c.tabs.append(TabInfo(id: tid, workspaceId: wid, runtimeId: rt, label: label, order: ti,
                                              paneIds: w.third == nil ? [pid, pid2] : [pid, pid2, pid3],
                                              layout: .split(.horizontal, ratio: 0.5, first: .pane(pid), second: right)))
                        var pane2 = PaneInfo(id: pid2, runtimeId: rt, workspaceId: wid, tabId: tid, title: w.second.title, content: .terminal(xid2))
                        pane2.herdrAddress = "\(herdrTab):p\(herdrPanes)"
                        c.panes.append(pane2)
                        var t2 = TerminalInfo(id: xid2, runtimeId: rt, label: w.second.agent ?? "zsh", cwd: "/Users/example/src/\(w.label)",
                                              agentKind: w.second.agent, status: Self.status(w.second.status), paneIds: [pid2], workspaceId: wid)
                        if w.second.chat, let kind = w.second.agent {
                            t2.chatBinding = .bound(conversationId: w.second.conversation, token: "demo", agentKind: kind, agentName: nil)
                        }
                        c.terminals.append(t2)
                        if let p3 = w.third {
                            herdrPanes += 1
                            var pane3 = PaneInfo(id: pid3, runtimeId: rt, workspaceId: wid, tabId: tid, title: p3.title, content: .terminal(xid3))
                            pane3.herdrAddress = "\(herdrTab):p\(herdrPanes)"
                            c.panes.append(pane3)
                            var t3 = TerminalInfo(id: xid3, runtimeId: rt, label: p3.agent ?? "zsh", cwd: "/Users/example/src/\(w.label)",
                                                  agentKind: p3.agent, status: Self.status(p3.status), paneIds: [pid3], workspaceId: wid)
                            if p3.chat, let kind = p3.agent {
                                t3.chatBinding = .bound(conversationId: p3.conversation, token: "demo", agentKind: kind, agentName: nil)
                            }
                            c.terminals.append(t3)
                        }
                    } else {
                        c.tabs.append(TabInfo(id: tid, workspaceId: wid, runtimeId: rt, label: label, order: ti, paneIds: [pid], layout: .pane(pid)))
                    }
                    var pane = PaneInfo(id: pid, runtimeId: rt, workspaceId: wid, tabId: tid, title: p.title, content: .terminal(xid))
                    pane.herdrAddress = herdrPane
                    c.panes.append(pane)
                    var t = TerminalInfo(id: xid, runtimeId: rt, label: p.agent ?? "zsh", cwd: "/Users/example/src/\(w.label)",
                                         agentKind: p.agent, status: Self.status(p.status), paneIds: [pid], workspaceId: wid)
                    if p.chat, let kind = p.agent { t.chatBinding = .bound(conversationId: p.conversation, token: "demo", agentKind: kind, agentName: nil) }
                    if let state = Self.launchState, w.label == "kingfish", ti == 0 {
                        t.chatBinding = nil
                        t.launch = Self.launch(state)
                    }
                    c.terminals.append(t)
                }
                c.workspaces.append(WorkspaceInfo(id: wid, runtimeId: rt, label: w.label, order: wi, tabIds: tabIds,
                                                  activeTabId: tabIds.first, branch: w.repo == nil ? nil : "main",
                                                  checkoutPath: "/Users/example/src/\(w.label)", isLinkedWorktree: w.linked,
                                                  repoKey: w.repo))
            }
            if Self.mutedTab, let i = c.tabs.firstIndex(where: { $0.workspaceId == "m-studio-w4" && $0.label == "bench" }) {
                c.tabs[i].muted = true
            }
            Self.applyMutes(&c)
            out[m.id] = c
        }
        catalogs = out
    }

    private static func workspaceId(_ m: Machine, _ i: Int) -> String { m.work[i].id ?? "\(m.id)-w\(i)" }

    /// A machine's work as its catalog has it now, in its order: a workspace closed here gone, a renamed one
    /// under its new name, one made here after the others, one moved here in its new place.
    private static func current(_ m: Machine, _ c: CatalogSnapshot?) -> Machine {
        guard let c else { return m }
        var work: [Work] = []
        for (i, w) in m.work.enumerated() {
            let id = workspaceId(m, i)
            guard let info = c.workspace(id) else { continue }
            // Each pane's status as its terminal has it now (`terminal.seen` turns a `done` idle), so the rows, their
            // agent coins and the agent groups follow it as the library's projection does.
            func live(_ p: Pane, _ terminalId: String) -> Pane {
                guard let t = c.terminal(terminalId) else { return p }
                var p = p
                p.status = t.status
                return p
            }
            let tabs = w.tabs.enumerated().map { ti, t in (t.0, live(t.1, "\(id)-t\(ti)-x")) }
            let splitTab = w.tabs.firstIndex { w.split.contains($0.0) }
            let second = splitTab.map { live(w.second, "\(id)-t\($0)-x2") } ?? w.second
            let third = w.third.map { p in splitTab.map { live(p, "\(id)-t\($0)-x3") } ?? p }
            work.append(Work(label: info.label, repo: w.repo, linked: w.linked, home: w.home, tabs: tabs, split: w.split,
                             second: second, third: third, id: id, runtime: info.runtimeId, hue: w.hue))
        }
        let fleet = Set(m.work.indices.map { workspaceId(m, $0) })
        for info in c.workspaces where !fleet.contains(info.id) {
            work.append(Work(label: info.label, tabs: [("1", Pane())], id: info.id, runtime: info.runtimeId))
        }
        let order = Dictionary(c.workspaces.map { ($0.id, $0.order) }, uniquingKeysWith: { a, _ in a })
        work = work.enumerated().sorted { a, b in
            (order[a.element.id ?? ""] ?? 0, a.offset) < (order[b.element.id ?? ""] ?? 0, b.offset)
        }.map(\.element)
        return Machine(id: m.id, label: m.label, reachable: m.reachable, route: m.route, work: work)
    }

    // MARK: - The projection

    func sidebar(preferences: SidebarPreferences) -> SidebarTree {
        // Rule 4: the saved order first, the others after them in the fleet's order.
        var machines = preferences.machineOrder.compactMap { id in Self.fleet.first { $0.id == id } }
        machines += Self.fleet.filter { m in !machines.contains { $0.id == m.id } }
        let cats = lock.withLock { catalogs }
        machines = machines.map { Self.current($0, cats[$0.id]) }
        // The terminals whose status alerts are muted: out of the rows' status and attention, as the library leaves them.
        let quiet = Set(cats.values.flatMap { $0.terminals.filter(\.alertsMuted).map(\.id) })
        // Rule 1: a linked worktree is in its main workspace's project.
        func project(_ m: Machine, _ w: Work) -> String {
            guard w.linked else { return w.label }
            return m.work.first { !$0.linked && $0.repo == w.repo }?.label ?? w.label
        }
        // Rule 2: a project on two machines or more is lifted out of them.
        var on: [String: Set<String>] = [:]
        for m in machines { for w in m.work where !w.home { on[project(m, w), default: []].insert(m.id) } }
        // Rule 2 only while projects are grouped across machines.
        let shared = preferences.groupProjects ? Set(on.filter { $0.value.count > 1 }.keys) : []

        // The agents a workspace shows as coins (`SidebarRow.marks`), as the library orders them: waiting on the user
        // first, then done, then working; idle and muted ones none.
        func ordered(_ marks: [SidebarRowAgent]) -> [SidebarRowAgent] {
            let rank = ["blocked": 0, "error": 0, "done": 1, "working": 2]
            return marks.enumerated().sorted { (rank[$0.element.state] ?? 3, $0.offset) < (rank[$1.element.state] ?? 3, $1.offset) }.map(\.element)
        }
        func marks(_ m: Machine, _ i: Int) -> [SidebarRowAgent] {
            let wid = Self.workspaceId(m, i)
            return ordered(Self.panes(m.work[i]).compactMap { ti, _, p, x in
                let xid = "\(wid)-t\(ti)-\(x)"
                guard let kind = p.agent, let st = p.status, ["blocked", "error", "done", "working"].contains(st), !quiet.contains(xid) else { return nil }
                return SidebarRowAgent(terminalId: xid, kind: kind, state: st, title: p.title ?? "")
            })
        }
        func node(_ m: Machine, _ i: Int) -> SidebarRow {
            let w = m.work[i]
            let wid = Self.workspaceId(m, i)
            let heard = w.tabs.indices.filter { !quiet.contains("\(wid)-t\($0)-x") }.map { w.tabs[$0].1 }
            let blocked = heard.filter { $0.status == "blocked" }.count
            let lead = heard.first { $0.status == "blocked" } ?? heard.first { $0.agent != nil }
            let status = lead?.status.map { SidebarRowStatus(state: $0, attention: $0 == "blocked", terminalId: "\(wid)-t0-x") }
            var row = SidebarRow(id: "ws:\(wid)", kind: .workspace, title: w.label, machineId: m.id, runtimeId: w.runtime ?? Self.runtimeId(m, i), workspaceId: wid,
                                 backend: "herdr", reachable: m.reachable, stale: !m.reachable, linkedWorktree: w.linked,
                                 attentionCount: blocked, status: status, ownStatus: status, ownAttentionCount: blocked, hue: w.hue)
            row.marks = marks(m, i)
            row.ownMarks = row.marks
            return row
        }
        // Rule 3: main workspaces with their linked worktrees as children.
        func groups(_ m: Machine, _ indices: [Int]) -> [SidebarRow] {
            indices.filter { !m.work[$0].linked }.map { i in
                var n = node(m, i)
                n.children = indices.filter { m.work[$0].linked && m.work[$0].repo == m.work[i].repo }.map { node(m, $0) }
                n.attentionCount += n.children.reduce(0) { $0 + $1.attentionCount }
                n.marks = ordered(n.ownMarks + n.children.flatMap(\.ownMarks))
                return n
            }
        }
        let sharedRows = shared.sorted { $0.lowercased() < $1.lowercased() }.map { name in
            var p = SidebarRow(id: "project:\(name)", kind: .project, title: name, children: machines.compactMap { m in
                let ws = m.work.indices.filter { !m.work[$0].home && project(m, m.work[$0]) == name }
                guard !ws.isEmpty else { return nil }
                var r = SidebarRow(id: "project:\(name)/machine:\(m.id)", kind: .machine, title: m.label, machineId: m.id,
                                   reachable: m.reachable, stale: !m.reachable, children: groups(m, ws))
                r.marks = ordered(r.children.flatMap(\.marks))
                return r
            })
            p.marks = ordered(p.children.flatMap(\.marks))
            // Rule 9: the mark of its first main workspace.
            p.hue = p.children.lazy.flatMap(\.children).first { !$0.linkedWorktree }?.hue
            return p
        }
        let machineRows = machines.map { m in
            let own = m.work.indices.filter { !m.work[$0].home && !shared.contains(project(m, m.work[$0])) }
            var children = groups(m, own)
            // Rule 5: the Home group of the machine's one runtime, first; rule 10: its first workspace named `~` is the row.
            var home = m.work.indices.filter { m.work[$0].home }
            if !home.isEmpty {
                let id = "machine:\(m.id)/home/\(m.id)-r"
                var row: SidebarRow
                if let at = home.firstIndex(where: { m.work[$0].label == "~" }) {
                    row = node(m, home.remove(at: at))
                    row.children = home.map { node(m, $0) }
                    row.attentionCount += row.children.reduce(0) { $0 + $1.attentionCount }
                    row.marks = ordered(row.ownMarks + row.children.flatMap(\.ownMarks))
                    row.id = id
                    row.title = "Home"
                } else {
                    row = SidebarRow(id: id, kind: .home, title: "Home", machineId: m.id, runtimeId: m.id + "-r",
                                     backend: "herdr", reachable: m.reachable, stale: !m.reachable, children: home.map { node(m, $0) })
                }
                row.home = true
                if preferences.homeFirst { children.insert(row, at: 0) } else { children.append(row) }
            }
            var row = SidebarRow(id: "machine:\(m.id)", kind: .machine, title: m.label, machineId: m.id, runtimeId: m.id + "-r",
                                 backend: "herdr", reachable: m.reachable, stale: !m.reachable, children: children)
            // A machine stands for everything under it, as the library rolls it up (its closed header shows it).
            row.marks = ordered(children.flatMap(\.marks))
            row.attentionCount = children.reduce(0) { $0 + $1.attentionCount }
            return row
        }
        var agents: [SidebarRow] = []
        // The agent groups as the library makes them: Active (waiting on the user, then working), Done, Idle.
        var active: [String] = [], working: [String] = [], finished: [String] = [], idle: [String] = []
        for m in machines {
            for (wi, w) in m.work.enumerated() {
                for (ti, _, p, x) in Self.panes(w) {
                    guard let kind = p.agent else { continue }
                    let xid = "\(Self.workspaceId(m, wi))-t\(ti)-\(x)"
                    // A muted agent's row: no status and no attention, the muted glyph instead.
                    let muted = quiet.contains(xid)
                    switch p.status {
                    case "blocked", "error": active.append("agent:\(xid)")
                    case "working": working.append("agent:\(xid)")
                    case "done": finished.append("agent:\(xid)")
                    default: idle.append("agent:\(xid)")
                    }
                    agents.append(SidebarRow(id: "agent:\(xid)", kind: .agent, title: p.title ?? kind, subtitle: w.label,
                                             machineId: m.id, runtimeId: m.id + "-r", terminalId: xid, backend: "herdr",
                                             reachable: m.reachable, stale: !m.reachable,
                                             attentionCount: !muted && p.status == "blocked" ? 1 : 0,
                                             status: muted ? nil : p.status.map { SidebarRowStatus(state: $0, attention: $0 == "blocked", terminalId: xid) },
                                             muted: muted))
                }
            }
        }
        // Workspace Groups: "Release" kept on studio, members on two machines and one on a machine not in
        // the list; "Lab" kept on pi-lab, which is offline (its last snapshot).
        func member(_ machine: String, _ label: String) -> SidebarRow? {
            guard let m = machines.first(where: { $0.id == machine }), let i = m.work.firstIndex(where: { $0.label == label }) else { return nil }
            return node(m, i)
        }
        let groups = [
            SidebarGroupRow(id: "group:m-studio/grp-release", groupId: "grp-release", storeMachineId: "m-studio", name: "Release",
                            members: [member("m-studio", "yahui"), member("m-build", "carousel"), member("m-studio", "meadow")].compactMap { $0 },
                            unavailable: 1),
            SidebarGroupRow(id: "group:m-pi/grp-lab", groupId: "grp-lab", storeMachineId: "m-pi", name: "Lab", editable: false, offline: true,
                            members: [member("m-pi", "sensors"), member("m-build", "kingfish")].compactMap { $0 }),
        ]
        let agentGroups = [SidebarAgentGroupRow(kind: .active, agents: active + working), SidebarAgentGroupRow(kind: .done, agents: finished),
                           SidebarAgentGroupRow(kind: .idle, agents: idle)].filter { !$0.agents.isEmpty }
        return SidebarTree(sharedProjects: sharedRows, machines: machineRows, agents: agents, agentGroups: agentGroups, groups: groups,
                           groupHome: "m-studio")
    }

    /// A workspace's panes: each tab's, and a split tab's second pane after it (tab index, tab label, pane, terminal suffix).
    private static func panes(_ w: Work) -> [(Int, String, Pane, String)] {
        w.tabs.enumerated().flatMap { ti, t in
            [(ti, t.0, t.1, "x")] + (w.split.contains(t.0) ? [(ti, t.0, w.second, "x2")] : [])
        }
    }

    // MARK: - ClientAPI

    func signals() -> AsyncStream<ClientSignal> {
        let stream = AsyncStream<ClientSignal> { c in lock.withLock { continuation = c } }
        if let wait = Self.heldFor, lock.withLock({ held }) {
            DispatchQueue.global().asyncAfter(deadline: .now() + wait) { [weak self] in self?.goLive() }
        }
        return stream
    }
    func hubs() -> [HubInfo] { [HubInfo(index: 0, gatewayId: "demo", connected: !lock.withLock { held }, name: "studio")] }
    func machines() -> [MachineInfo] {
        let kept = lock.withLock { self.held }
        return Self.fleet.map { m in
            // Kept: listed with its name and nothing else (no route, not reachable) until its hub answers.
            let live = m.reachable && !kept
            return MachineInfo(id: m.id, label: m.label, reachable: live,
                               link: live ? "online" : Self.reconnect && !kept ? "reconnecting" : "offline",
                               route: live ? m.route : nil, routeAddress: live ? "192.168.1.\(m.label.count + 10):7480" : nil,
                               gatewayVersion: "0.0.8 (1a2b3c4d5e6f)")
        }
    }
    func discoverySettled() -> Bool { !lock.withLock { held } }
    func forgetMachine(_ machineId: String) {}
    func catalog(machineId: String) -> CatalogSnapshot? {
        lock.withLock {
            guard var c = catalogs[machineId] else { return nil }
            if held { c.stale = true }
            return c
        }
    }
    func watchCatalog(machineId: String) {}
    func unwatchCatalog(machineId: String) {}
    /// The fleet's search (DemoSearch), over the projection the sidebar shows.
    func search(_ query: String, preferences: SidebarPreferences, own: [WorkspaceRef: Date], limit: Int?) -> [SearchHit] {
        DemoSearch.hits(query, machines: machines(), catalogs: lock.withLock { catalogs }, tree: sidebar(preferences: preferences), limit: limit)
    }

    struct Unavailable: Error {}
    /// How a demo pane command ends: done, stopped part-way with the pane `placed` (`layout_conflict`), refused with
    /// its error code, or failed (a pane or tab it does not know).
    private enum Done { case done, stopped(placed: String), refused(String), failed }

    /// `pane.swap` and `pane.move` change the catalog as far as the runtime's entries (`dropEntries`) allow (the
    /// iPad's pane drags); what they do not allow is refused as a runtime refuses it. `tab.move` reorders the tabs
    /// (the iPad's tab strip); `tab.create` adds a shell tab at the end (the strip's room by touch); `workspace.create`,
    /// `workspace.rename`, `workspace.close` and `workspace.move` change the workspaces (`manageWorkspace`); `tab.mute`
    /// and `terminal.mute` set their flags (`mute`); `terminal.seen` turns a `done` terminal `idle` (`seen`);
    /// `launch.answer` answers a launch's ask (`answerLaunch`); `layout.set_ratio` sets a split's ratio (`setRatio`).
    /// Other commands fail.
    func submit(machineId: String, kind: String, inputJSON: String, runtimeId: String?, timeoutMs: UInt32) async throws -> SubmitOutcome {
        if kind == "pane.rename", let input = (try? JSONSerialization.jsonObject(with: Data(inputJSON.utf8))) as? [String: Any],
           let pane = input["pane_id"] as? String, let title = input["title"] as? String {
            return try renamePane(machineId, pane, title)
        }
        if kind == "tab.move", let input = (try? JSONSerialization.jsonObject(with: Data(inputJSON.utf8))) as? [String: Any],
           let tab = input["tab_id"] as? String {
            return try moveTab(machineId, tab, before: input["before_tab_id"] as? String)
        }
        if kind == "tab.create", let input = (try? JSONSerialization.jsonObject(with: Data(inputJSON.utf8))) as? [String: Any],
           let workspace = input["workspace_id"] as? String {
            return try createTab(machineId, workspace)
        }
        if kind == "tab.mute" || kind == "terminal.mute",
           let input = (try? JSONSerialization.jsonObject(with: Data(inputJSON.utf8))) as? [String: Any],
           let muted = input["muted"] as? Bool {
            return try mute(machineId, kind, input, muted)
        }
        if kind == "layout.set_ratio", let input = (try? JSONSerialization.jsonObject(with: Data(inputJSON.utf8))) as? [String: Any],
           let tab = input["tab_id"] as? String, let path = input["path"] as? [String], let ratio = input["ratio"] as? Double {
            return try setRatio(machineId, tab, path: path.compactMap(SplitStep.init(rawValue:)), ratio: ratio)
        }
        if kind == "launch.answer", let input = (try? JSONSerialization.jsonObject(with: Data(inputJSON.utf8))) as? [String: Any] {
            return try answerLaunch(machineId, input)
        }
        if kind == "terminal.seen", let input = (try? JSONSerialization.jsonObject(with: Data(inputJSON.utf8))) as? [String: Any],
           let terminal = input["terminal_id"] as? String {
            return seen(machineId, terminal)
        }
        if ["workspace.create", "workspace.rename", "workspace.close", "workspace.move"].contains(kind),
           let input = (try? JSONSerialization.jsonObject(with: Data(inputJSON.utf8))) as? [String: Any] {
            return try manageWorkspace(machineId, kind, input)
        }
        guard kind == "pane.swap" || kind == "pane.move",
              let input = (try? JSONSerialization.jsonObject(with: Data(inputJSON.utf8))) as? [String: Any],
              let pane = input["pane_id"] as? String else { throw Unavailable() }
        if let answer = Self.dropAnswer, ["slow", "refuse"].contains(answer) {
            try? await Task.sleep(for: .milliseconds(1500))
            if answer == "refuse" {
                return SubmitOutcome(commandId: "demo-\(kind)", status: .rejected, errorCode: "layout_conflict",
                                     errorMessage: "the layout changed meanwhile")
            }
        }
        let (done, signal): (Done, AsyncStream<ClientSignal>.Continuation?) = lock.withLock {
            guard var c = catalogs[machineId] else { return (.failed, nil) }
            let done = kind == "pane.swap"
                ? Self.swap(&c, pane, with: input["with_pane_id"] as? String)
                : Self.move(&c, pane, to: input["destination"] as? [String: Any] ?? [:])
            switch done {
            case .done, .stopped: break
            case .refused, .failed: return (done, nil)
            }
            c.revision = String((Int(c.revision) ?? 1) + 1)
            catalogs[machineId] = c
            return (done, continuation)
        }
        switch done {
        case .refused(let code):
            return SubmitOutcome(commandId: "demo-\(kind)", status: .rejected, errorCode: code)
        case .failed:
            throw Unavailable()
        case .done, .stopped:
            guard let signal else { throw Unavailable() }
            signal.yield(.catalogs([machineId]))
            guard case let .stopped(placed) = done else { return SubmitOutcome(commandId: "demo-\(kind)", status: .accepted) }
            var o = SubmitOutcome(commandId: "demo-\(kind)", status: .rejected, errorCode: "layout_conflict",
                                  errorMessage: "the pane was moved, but not where it was asked")
            o.errorPlaced = placed
            return o
        }
    }

    /// `pane.rename`: refused with `name_taken` when another pane of its tab has that title.
    private func renamePane(_ machineId: String, _ pane: String, _ title: String) throws -> SubmitOutcome {
        let (taken, signal): (Bool, AsyncStream<ClientSignal>.Continuation?) = lock.withLock {
            guard var c = catalogs[machineId], let i = c.panes.firstIndex(where: { $0.id == pane }),
                  let tab = c.tabs.first(where: { $0.paneIds.contains(pane) }) else { return (false, nil) }
            if !title.isEmpty, c.panes.contains(where: { $0.id != pane && tab.paneIds.contains($0.id) && $0.title == title }) {
                return (true, nil)
            }
            c.panes[i].title = title.isEmpty ? nil : title
            c.revision = String((Int(c.revision) ?? 1) + 1)
            catalogs[machineId] = c
            return (false, continuation)
        }
        if taken { return SubmitOutcome(commandId: "demo-pane.rename", status: .rejected, errorCode: "name_taken") }
        guard let signal else { throw Unavailable() }
        signal.yield(.catalogs([machineId]))
        return SubmitOutcome(commandId: "demo-pane.rename", status: .accepted)
    }

    /// `tab.move`: the tab before `before` in its workspace (nil: the end).
    private func moveTab(_ machineId: String, _ tab: String, before: String?) throws -> SubmitOutcome {
        let signal: AsyncStream<ClientSignal>.Continuation? = lock.withLock {
            guard var c = catalogs[machineId], let t = c.tabs.first(where: { $0.id == tab }),
                  let w = c.workspaces.firstIndex(where: { $0.id == t.workspaceId }) else { return nil }
            var ids = c.tabs(of: t.workspaceId).map(\.id).filter { $0 != tab }
            let at = before.flatMap { ids.firstIndex(of: $0) } ?? ids.count
            guard before == nil || at < ids.count else { return nil }
            ids.insert(tab, at: at)
            for (n, id) in ids.enumerated() {
                if let i = c.tabs.firstIndex(where: { $0.id == id }) { c.tabs[i].order = n }
            }
            c.workspaces[w].tabIds = ids
            c.revision = String((Int(c.revision) ?? 1) + 1)
            catalogs[machineId] = c
            return continuation
        }
        guard let signal else { throw Unavailable() }
        signal.yield(.catalogs([machineId]))
        return SubmitOutcome(commandId: "demo-tab.move", status: .accepted)
    }

    /// `terminal.seen`: a `done` terminal is published `idle`, as a source does; any other status is left as it is
    /// (a success all the same).
    private func seen(_ machineId: String, _ terminalId: String) -> SubmitOutcome {
        let signal: AsyncStream<ClientSignal>.Continuation? = lock.withLock {
            guard var c = catalogs[machineId], let i = c.terminals.firstIndex(where: { $0.id == terminalId }),
                  c.terminals[i].status == "done" else { return nil }
            c.terminals[i].status = "idle"
            c.revision = String((Int(c.revision) ?? 1) + 1)
            catalogs[machineId] = c
            return continuation
        }
        signal?.yield(.catalogs([machineId]))
        return SubmitOutcome(commandId: "demo-terminal.seen", status: .accepted)
    }

    /// `tab.mute` and `terminal.mute`: the tab's or the terminal's own flag set to `muted`; the terminals' alerts
    /// muted again from the flags, and the projection follows.
    private func mute(_ machineId: String, _ kind: String, _ input: [String: Any], _ muted: Bool) throws -> SubmitOutcome {
        let signal: AsyncStream<ClientSignal>.Continuation? = lock.withLock {
            guard var c = catalogs[machineId] else { return nil }
            if kind == "tab.mute", let id = input["tab_id"] as? String, let i = c.tabs.firstIndex(where: { $0.id == id }) {
                c.tabs[i].muted = muted
            } else if kind == "terminal.mute", let id = input["terminal_id"] as? String, let i = c.terminals.firstIndex(where: { $0.id == id }) {
                c.terminals[i].muted = muted
            } else {
                return nil
            }
            Self.applyMutes(&c)
            c.revision = String((Int(c.revision) ?? 1) + 1)
            catalogs[machineId] = c
            return continuation
        }
        guard let signal else { throw Unavailable() }
        signal.yield(.catalogs([machineId]))
        return SubmitOutcome(commandId: "demo-\(kind)", status: .accepted)
    }

    /// `layout.set_ratio`: the split at `path` of the tab's layout takes `ratio`, so a dragged gap stays where it was let go.
    private func setRatio(_ machineId: String, _ tab: String, path: [SplitStep], ratio: Double) throws -> SubmitOutcome {
        let signal: AsyncStream<ClientSignal>.Continuation? = lock.withLock {
            guard var c = catalogs[machineId], let i = c.tabs.firstIndex(where: { $0.id == tab }), let layout = c.tabs[i].layout else { return nil }
            c.tabs[i].layout = layout.settingRatio(ratio, at: path)
            c.revision = String((Int(c.revision) ?? 1) + 1)
            catalogs[machineId] = c
            return continuation
        }
        guard let signal else { throw Unavailable() }
        signal.yield(.catalogs([machineId]))
        return SubmitOutcome(commandId: "demo-layout.set_ratio", status: .accepted)
    }

    /// Each terminal's `alertsMuted` as the client library computes it: its own flag, or a pane showing it is in a muted tab.
    private static func applyMutes(_ c: inout CatalogSnapshot) {
        let tabs = Set(c.tabs.filter(\.muted).map(\.id))
        let inMutedTab = Set(c.panes.filter { tabs.contains($0.tabId) }.compactMap(\.terminalId))
        for i in c.terminals.indices { c.terminals[i].alertsMuted = c.terminals[i].muted || inMutedTab.contains(c.terminals[i].id) }
    }

    /// `workspace.create`: a workspace with one shell tab in the folder, named by `label` or the folder, after the
    /// others (the ids it made in the result); `workspace.rename`: its new name; `workspace.close`: it goes, with
    /// its tabs, panes and terminals; `workspace.move`: its new place in its runtime's order.
    private func manageWorkspace(_ machineId: String, _ kind: String, _ input: [String: Any]) throws -> SubmitOutcome {
        let made: (String?, AsyncStream<ClientSignal>.Continuation)? = lock.withLock {
            guard var c = catalogs[machineId], let continuation else { return nil }
            var result: String?
            switch kind {
            case "workspace.create":
                guard let folder = input["folder"] as? String, let rt = c.runtimes.first?.id else { return nil }
                var n = 0
                while c.workspaces.contains(where: { $0.id == "\(machineId)-new\(n)" }) { n += 1 }
                let wid = "\(machineId)-new\(n)", tid = "\(wid)-t0", pid = "\(tid)-p", xid = "\(tid)-x"
                let label = input["label"] as? String ?? (folder as NSString).lastPathComponent
                c.tabs.append(TabInfo(id: tid, workspaceId: wid, runtimeId: rt, label: "1", order: 0, paneIds: [pid], layout: .pane(pid)))
                c.panes.append(PaneInfo(id: pid, runtimeId: rt, workspaceId: wid, tabId: tid, title: nil, content: .terminal(xid)))
                c.terminals.append(TerminalInfo(id: xid, runtimeId: rt, label: "zsh", cwd: folder, agentKind: nil, status: nil,
                                                paneIds: [pid], workspaceId: wid))
                c.workspaces.append(WorkspaceInfo(id: wid, runtimeId: rt, label: label, order: c.workspaces.count, tabIds: [tid],
                                                  activeTabId: tid))
                result = #"{"workspace_id":"\#(wid)","tab_id":"\#(tid)","pane_id":"\#(pid)","terminal_id":"\#(xid)"}"#
            case "workspace.rename":
                guard let id = input["workspace_id"] as? String, let label = input["label"] as? String,
                      let i = c.workspaces.firstIndex(where: { $0.id == id }) else { return nil }
                c.workspaces[i].label = label
            case "workspace.move":
                // Before `before_workspace_id` among its runtime's workspaces (none: the end).
                guard let id = input["workspace_id"] as? String, let w = c.workspace(id) else { return nil }
                let before = input["before_workspace_id"] as? String
                var ids = c.workspaces.filter { $0.runtimeId == w.runtimeId && $0.id != id }
                    .sorted { ($0.order, $0.id) < ($1.order, $1.id) }.map(\.id)
                let at = before.flatMap { ids.firstIndex(of: $0) } ?? ids.count
                guard before == nil || at < ids.count else { return nil }
                ids.insert(id, at: at)
                for (n, wid) in ids.enumerated() {
                    if let i = c.workspaces.firstIndex(where: { $0.id == wid }) { c.workspaces[i].order = n }
                }
            default:
                guard let id = input["workspace_id"] as? String, c.workspace(id) != nil else { return nil }
                c.workspaces.removeAll { $0.id == id }
                c.tabs.removeAll { $0.workspaceId == id }
                c.panes.removeAll { $0.workspaceId == id }
                c.terminals.removeAll { $0.workspaceId == id }
            }
            c.revision = String((Int(c.revision) ?? 1) + 1)
            catalogs[machineId] = c
            return (result, continuation)
        }
        guard let (result, signal) = made else { throw Unavailable() }
        signal.yield(.catalogs([machineId]))
        return SubmitOutcome(commandId: "demo-\(kind)", status: .accepted, resultJSON: result)
    }

    /// `tab.create`: a shell tab at the end of the workspace, named by its number; the ids it made in the result.
    private func createTab(_ machineId: String, _ workspace: String) throws -> SubmitOutcome {
        let made: (String, String, String, AsyncStream<ClientSignal>.Continuation)? = lock.withLock {
            guard var c = catalogs[machineId], let w = c.workspaces.firstIndex(where: { $0.id == workspace }),
                  let continuation else { return nil }
            let rt = c.workspaces[w].runtimeId, count = c.tabs(of: workspace).count
            var k = count
            while c.tabs.contains(where: { $0.id == "\(workspace)-t\(k)" }) { k += 1 }
            let tid = "\(workspace)-t\(k)", pid = "\(tid)-p", xid = "\(tid)-x"
            c.tabs.append(TabInfo(id: tid, workspaceId: workspace, runtimeId: rt, label: "\(count + 1)", order: count,
                                  paneIds: [pid], layout: .pane(pid)))
            c.panes.append(PaneInfo(id: pid, runtimeId: rt, workspaceId: workspace, tabId: tid, title: nil, content: .terminal(xid)))
            c.terminals.append(TerminalInfo(id: xid, runtimeId: rt, label: "zsh", cwd: c.workspaces[w].checkoutPath,
                                            agentKind: nil, status: nil, paneIds: [pid], workspaceId: workspace))
            c.workspaces[w].tabIds.append(tid)
            c.revision = String((Int(c.revision) ?? 1) + 1)
            catalogs[machineId] = c
            return (tid, pid, xid, continuation)
        }
        guard let (tid, pid, xid, signal) = made else { throw Unavailable() }
        signal.yield(.catalogs([machineId]))
        return SubmitOutcome(commandId: "demo-tab.create", status: .accepted,
                             resultJSON: #"{"tab_id":"\#(tid)","pane_id":"\#(pid)","terminal_id":"\#(xid)"}"#)
    }

    /// Two panes exchange places: of one tab, or of two tabs with `pane.swap:cross_tab` (each then in the other's tab).
    private static func swap(_ c: inout CatalogSnapshot, _ a: String, with b: String?) -> Done {
        guard let b, a != b, let i = c.tabs.firstIndex(where: { $0.paneIds.contains(a) }),
              let j = c.tabs.firstIndex(where: { $0.paneIds.contains(b) }), let la = c.tabs[i].layout,
              let lb = c.tabs[j].layout, let pa = c.panes.firstIndex(where: { $0.id == a }),
              let pb = c.panes.firstIndex(where: { $0.id == b }) else { return .failed }
        if i == j {
            c.tabs[i].layout = la.swapping(a, b)
            c.tabs[i].paneIds = c.tabs[i].paneIds.map { $0 == a ? b : $0 == b ? a : $0 }
            return .done
        }
        guard supports("pane.swap:cross_tab") else { return .refused("command_not_supported") }
        c.tabs[i].layout = la.swapping(a, b)
        c.tabs[j].layout = lb.swapping(a, b)
        c.tabs[i].paneIds = c.tabs[i].paneIds.map { $0 == a ? b : $0 }
        c.tabs[j].paneIds = c.tabs[j].paneIds.map { $0 == b ? a : $0 }
        let first = c.panes[pa]
        c.panes[pa].tabId = c.panes[pb].tabId
        c.panes[pa].workspaceId = c.panes[pb].workspaceId
        c.panes[pb].tabId = first.tabId
        c.panes[pb].workspaceId = first.workspaceId
        return .done
    }

    /// Into `tab_id` (of any workspace of the runtime: `pane.move:other_workspace`), right of its panes, or beside
    /// `beside_pane_id` on the side `direction` names (default right); or into a new tab of `new_tab_in`. The
    /// pane's own tab only beside another of its panes (`pane.move:same_tab` or a composed entry), and left or
    /// above only with an entry for it. The pane's tab keeps at least one pane; the pane keeps its id.
    private static func move(_ c: inout CatalogSnapshot, _ pane: String, to dest: [String: Any]) -> Done {
        if let w = dest["new_tab_in"] as? String { return moveIntoNewTab(&c, pane, workspace: w) }
        guard let tab = dest["tab_id"] as? String, let from = c.tabs.firstIndex(where: { $0.paneIds.contains(pane) }),
              let to = c.tabs.firstIndex(where: { $0.id == tab }), let rest = c.tabs[from].layout?.removing(pane),
              let p = c.panes.firstIndex(where: { $0.id == pane }) else { return .failed }
        let beside = dest["beside_pane_id"] as? String
        guard var d = PaneDirection(rawValue: dest["direction"] as? String ?? "right") else { return .refused("invalid_input") }
        let leftUp = d == .left || d == .up
        let direct = from == to ? supports("pane.move:same_tab") && (!leftUp || supports("pane.move:left_up"))
                                : !leftUp || supports("pane.move:left_up")
        let composed = beside != nil && supports(from != to ? "pane.move:composed_left_up"
                                                 : leftUp ? "pane.move:composed_same_tab_left_up" : "pane.move:composed_same_tab")
        guard from != to || beside != nil, direct || composed else { return .refused("command_not_supported") }
        // A composed move told to stop part-way: the pane where it would be left.
        let stop = direct ? nil : Self.partMove
        switch stop {
        case "right"?: d = .right
        case "down"?: d = .down
        case "own_tab"?:
            let back: LayoutTree = .split(.horizontal, ratio: 0.5, first: rest, second: .pane(pane))
            c.tabs[from].layout = back
            c.tabs[from].paneIds = back.paneIds
            return .stopped(placed: "own_tab")
        case "new_tab"?:
            let old = c.tabs[from], tid = old.id + "-n"
            c.tabs[from].layout = rest
            c.tabs[from].paneIds.removeAll { $0 == pane }
            c.tabs.append(TabInfo(id: tid, workspaceId: old.workspaceId, runtimeId: old.runtimeId, label: "new",
                                  order: c.tabs.filter { $0.workspaceId == old.workspaceId }.count, paneIds: [pane], layout: .pane(pane)))
            if let w = c.workspaces.firstIndex(where: { $0.id == old.workspaceId }) { c.workspaces[w].tabIds.append(tid) }
            c.panes[p].tabId = tid
            return .stopped(placed: "new_tab")
        default: break
        }
        let done = stop.map { Done.stopped(placed: $0) } ?? .done
        if from == to {
            guard let beside, beside != pane, rest.paneIds.contains(beside) else { return .failed }
            let placed = rest.inserting(pane, beside: beside, d)
            c.tabs[from].layout = placed
            c.tabs[from].paneIds = placed.paneIds
            return done
        }
        let into = c.tabs[to].layout
        let placed: LayoutTree
        if let beside {
            guard let into, into.paneIds.contains(beside) else { return .failed }
            placed = into.inserting(pane, beside: beside, d)
        } else {
            placed = into.map { .split(.horizontal, ratio: 0.5, first: $0, second: .pane(pane)) } ?? .pane(pane)
        }
        c.tabs[from].layout = rest
        c.tabs[from].paneIds.removeAll { $0 == pane }
        c.tabs[to].layout = placed
        c.tabs[to].paneIds.append(pane)
        c.panes[p].tabId = tab
        c.panes[p].workspaceId = c.tabs[to].workspaceId
        return done
    }

    /// Into a new tab at the end of workspace `w` (its own, or another of its runtime), named as New Tab names one.
    private static func moveIntoNewTab(_ c: inout CatalogSnapshot, _ pane: String, workspace w: String) -> Done {
        guard let from = c.tabs.firstIndex(where: { $0.paneIds.contains(pane) }), let rest = c.tabs[from].layout?.removing(pane),
              let p = c.panes.firstIndex(where: { $0.id == pane }), let wi = c.workspaces.firstIndex(where: { $0.id == w })
        else { return .failed }
        guard c.workspaces[wi].runtimeId == c.tabs[from].runtimeId else { return .refused("command_not_supported") }
        let count = c.tabs(of: w).count
        var k = count
        while c.tabs.contains(where: { $0.id == "\(w)-t\(k)" }) { k += 1 }
        let tid = "\(w)-t\(k)"
        c.tabs[from].layout = rest
        c.tabs[from].paneIds.removeAll { $0 == pane }
        c.tabs.append(TabInfo(id: tid, workspaceId: w, runtimeId: c.workspaces[wi].runtimeId, label: "\(count + 1)", order: count,
                              paneIds: [pane], layout: .pane(pane)))
        c.workspaces[wi].tabIds.append(tid)
        c.panes[p].tabId = tid
        c.panes[p].workspaceId = w
        return .done
    }
    /// A repository's checkouts (Open Worktree): its workspaces, then one checkout no workspace shows.
    func worktrees(machineId: String, runtimeId: String, workspaceId: String) async throws -> [WorktreeEntry] {
        guard let m = Self.fleet.first(where: { $0.id == machineId }),
              let repo = m.work.indices.first(where: { Self.workspaceId(m, $0) == workspaceId }).flatMap({ m.work[$0].repo })
        else { throw Unavailable() }
        let open = m.work.indices.filter { m.work[$0].repo == repo }.map { i in
            WorktreeEntry(path: "/Users/example/src/\(m.work[i].label)", branch: m.work[i].linked ? m.work[i].label : "main",
                          workspaceId: Self.workspaceId(m, i), isMain: !m.work[i].linked, dirty: false, changes: 0)
        }
        return open + [WorktreeEntry(path: "/Users/example/src/\(repo)-old-ui", branch: "old-ui", isMain: false, dirty: true, changes: 3)]
    }
    func command(machineId: String, commandId: String) async throws -> CommandRecordInfo { throw Unavailable() }
    func openView(machineId: String, tabId: String, cols: UInt16, rows: UInt16, theme: TerminalThemeValue, terminals: [String: TerminalCells]) async throws -> any TerminalViewHandle {
        guard Self.ticker, machineId == "m-build", tabId == Self.tickerTab else { throw Unavailable() }
        return DemoTicker(terminalId: Self.tickerTerminal, since: made)
    }
    func openTerminalView(machineId: String, terminalId: String, cols: UInt16, rows: UInt16, theme: TerminalThemeValue) async throws -> any TerminalViewHandle {
        guard Self.ticker, machineId == "m-build", terminalId == Self.tickerTerminal else { throw Unavailable() }
        return DemoTicker(terminalId: terminalId, since: made)
    }
    func watchConversation(machineId: String, conversationId: String) throws -> any ConversationHandle {
        guard conversationId.hasPrefix(DemoConversation.id) else { throw Unavailable() }
        return DemoConversation(id: conversationId)
    }
    /// Reading places, kept on this device between starts as the client library keeps them (the app's defaults:
    /// `-YahuiReset` forgets them).
    private static let placesKey = "demo.readingPlaces"
    func setReadingPlace(_ place: String, machineId: String, conversationId: String, anchor: String?) {
        var all = UserDefaults.standard.dictionary(forKey: Self.placesKey) as? [String: String] ?? [:]
        all["\(machineId)/\(conversationId)"] = place
        UserDefaults.standard.set(all, forKey: Self.placesKey)
    }
    func readingPlace(machineId: String, conversationId: String) -> String? {
        (UserDefaults.standard.dictionary(forKey: Self.placesKey) as? [String: String])?["\(machineId)/\(conversationId)"]
    }
    func shutdown() { lock.withLock { continuation?.finish(); continuation = nil } }
}
#endif
