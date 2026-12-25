import AppState
import Foundation
import Testing
@testable import PhoneState

/// The touch home lists in the Mac sidebar's style: a row's agent coins and its attention dot, line 2 without the
/// agents' words, the one-line row, the machine header's words, All, the iPad's filter chips, the first tab, and the
/// iPad sidebar foot's usage lines and their one reading age.
@MainActor @Suite struct HomeSidebarStyleTests {
    static func mark(_ t: String, _ state: String, kind: String? = "claude") -> SidebarRowAgent {
        SidebarRowAgent(terminalId: t, kind: kind, state: state, title: t)
    }

    /// One machine: yahui (2 tabs) with its linked worktree anchor, meadow (1 tab) with four agents, scratch (1 tab,
    /// a shell). The marks are the library's (`SidebarRow.marks`, rolled up; `ownMarks`, the row's own).
    func model(machineReachable: Bool = true, upgrade: Bool = false, shared: Bool = false) -> AppModel {
        let rt = RuntimeInfo(id: "r1", backend: "herdr")
        let c = CatalogSnapshot(
            machineId: "m1", runtimes: [rt],
            workspaces: [WorkspaceInfo(id: "w1", runtimeId: "r1", label: "yahui", tabIds: ["t1", "t2"]),
                         WorkspaceInfo(id: "w2", runtimeId: "r1", label: "anchor", tabIds: ["t3"], isLinkedWorktree: true),
                         WorkspaceInfo(id: "w3", runtimeId: "r1", label: "meadow", tabIds: ["t4"]),
                         WorkspaceInfo(id: "w4", runtimeId: "r1", label: "scratch", tabIds: ["t5"])],
            tabs: [TabInfo(id: "t1", workspaceId: "w1", runtimeId: "r1", label: "chat", paneIds: ["p1"]),
                   TabInfo(id: "t2", workspaceId: "w1", runtimeId: "r1", label: "notes", paneIds: ["p2"]),
                   TabInfo(id: "t3", workspaceId: "w2", runtimeId: "r1", label: "work", paneIds: ["p3"]),
                   TabInfo(id: "t4", workspaceId: "w3", runtimeId: "r1", label: "bench", paneIds: ["p4"]),
                   TabInfo(id: "t5", workspaceId: "w4", runtimeId: "r1", label: "zsh", paneIds: ["p5"])],
            panes: [PaneInfo(id: "p1", runtimeId: "r1", workspaceId: "w1", tabId: "t1", content: .terminal("x1")),
                    PaneInfo(id: "p2", runtimeId: "r1", workspaceId: "w1", tabId: "t2", content: .terminal("x2")),
                    PaneInfo(id: "p3", runtimeId: "r1", workspaceId: "w2", tabId: "t3", content: .terminal("x3")),
                    PaneInfo(id: "p4", runtimeId: "r1", workspaceId: "w3", tabId: "t4", content: .terminal("x4")),
                    PaneInfo(id: "p5", runtimeId: "r1", workspaceId: "w4", tabId: "t5", content: .terminal("x5"))],
            terminals: [TerminalInfo(id: "x1", runtimeId: "r1", agentKind: "claude", status: "working", paneIds: ["p1"]),
                        TerminalInfo(id: "x2", runtimeId: "r1", paneIds: ["p2"]),
                        TerminalInfo(id: "x3", runtimeId: "r1", agentKind: "pi", status: "blocked", paneIds: ["p3"]),
                        TerminalInfo(id: "x4", runtimeId: "r1", agentKind: "codex", status: "working", paneIds: ["p4"]),
                        TerminalInfo(id: "x5", runtimeId: "r1", paneIds: ["p5"])])
        let meadow = [Self.mark("m-a", "blocked", kind: "codex"), Self.mark("m-b", "idle"), Self.mark("m-c", "done"),
                      Self.mark("m-d", "working", kind: "pi"), Self.mark("m-e", "working")]
        let machine = SidebarRow(id: "m", kind: .machine, title: "machine-a", machineId: "m1", reachable: machineReachable,
                                 upgradeRequired: upgrade, children: [
            SidebarRow(id: "w1", kind: .workspace, title: "yahui", machineId: "m1", runtimeId: "r1", workspaceId: "w1",
                       attentionCount: 1, ownAttentionCount: 0,
                       marks: [Self.mark("x3", "blocked", kind: "pi"), Self.mark("x1", "working")],
                       ownMarks: [Self.mark("x1", "working")], children: [
                SidebarRow(id: "w2", kind: .workspace, title: "anchor", machineId: "m1", runtimeId: "r1", workspaceId: "w2",
                           linkedWorktree: true, attentionCount: 1, marks: [Self.mark("x3", "blocked", kind: "pi")])
            ]),
            SidebarRow(id: "w3", kind: .workspace, title: "meadow", machineId: "m1", runtimeId: "r1", workspaceId: "w3",
                       attentionCount: 1, marks: meadow),
            SidebarRow(id: "w4", kind: .workspace, title: "scratch", machineId: "m1", runtimeId: "r1", workspaceId: "w4")
        ])
        let project = SidebarRow(id: "project:shared", kind: .project, title: "shared", marks: [Self.mark("y1", "done", kind: "codex")],
                                 children: [SidebarRow(id: "project:shared/m1", kind: .machine, title: "machine-a", machineId: "m1",
                                                       marks: [Self.mark("y1", "done", kind: "codex")], children: [
                                     SidebarRow(id: "w5", kind: .workspace, title: "shared", machineId: "m1", runtimeId: "r1",
                                                workspaceId: "w5", marks: [Self.mark("y1", "done", kind: "codex")])])])
        let tree = SidebarTree(sharedProjects: shared ? [project] : [], machines: [machine],
                               agents: [SidebarRow(id: "a3", kind: .agent, title: "pi", machineId: "m1", runtimeId: "r1", terminalId: "x3",
                                                   status: SidebarRowStatus(state: "blocked", attention: true, terminalId: "x3"))])
        let m = AppModel(storage: MemoryStorage())
        m.attach(StaticClient(catalogs: ["m1": c], tree: tree,
                              machines: [MachineInfo(id: "m1", label: "machine-a", reachable: machineReachable)]))
        m.flushNow()
        return m
    }

    // MARK: Coins

    /// A row's coins are the Mac stack's (`AgentCoins.items` of the library's marks): at most three, in the library's
    /// order, a state without a look (idle) left out. A group stands for everything in it; a repository's own line
    /// under it for its own agents.
    @Test func aRowsCoinsAreTheMacStacksRule() {
        let rows = HomeModel.machines(model: model())[0].rows
        let meadow = rows[1]
        #expect(meadow.coins.map(\.id) == ["m-a", "m-c", "m-d"], "idle left out, cut at three, the library's order")
        #expect(meadow.coins.map(\.look) == [.blocked, .done, .working])
        #expect(meadow.coins.map(\.kind) == ["codex", "claude", "pi"])
        let yahui = rows[0]
        #expect(yahui.kind == .group && yahui.coins.map(\.id) == ["x3", "x1"], "the group: its worktree's agent too")
        #expect(yahui.children[0].coins.map(\.id) == ["x1"], "the repository's own line: its own agents")
        #expect(yahui.children[1].coins.map(\.id) == ["x3"])
        #expect(rows[2].coins.isEmpty, "a shell: no coin")
        let project = HomeModel.projects(model: model(shared: true))[0].rows[0]
        #expect(project.coins.map(\.id) == ["y1"] && project.children[0].coins.map(\.id) == ["y1"], "a project and its machine")
    }

    /// The attention dot goes from a row whose coins say it asks for the user (blocked, error, done); a row whose
    /// attention no coin carries (a terminal in no pane, a request of an agent whose coin says working) keeps it.
    @Test func theDotGoesWhereACoinSaysIt() {
        let rows = HomeModel.machines(model: model())[0].rows
        #expect(rows[1].attention && !rows[1].showsAttentionDot, "meadow's blocked coin says it")
        #expect(rows[0].attention && !rows[0].showsAttentionDot, "yahui's group: the worktree's blocked coin")
        let working = [AgentCoins.Item(id: "t", kind: "claude", look: .working, label: "t")]
        #expect(AgentCoins.showsDot(attention: true, coins: working), "only a working coin: the dot stays")
        #expect(AgentCoins.showsDot(attention: true, coins: []), "no coin (a terminal in no pane, a bell): the dot stays")
        #expect(!AgentCoins.showsDot(attention: false, coins: []))
        for look in [AgentCoins.Look.blocked, .error, .done] {
            #expect(!AgentCoins.showsDot(attention: true, coins: [AgentCoins.Item(id: "t", kind: nil, look: look, label: "t")]), "\(look)")
        }
        #expect(AgentCoins.Look.blocked.waits && AgentCoins.Look.error.waits && !AgentCoins.Look.done.waits && !AgentCoins.Look.working.waits,
                "the waiting mark: blocked and error only")
    }

    // MARK: Line 2

    /// Line 2 carries no agent's words: a workspace its tab count from two tabs (and a linked worktree's branch), a
    /// group how many workspaces; a row left without line 2 is a one-line row in every density.
    @Test func lineTwoHasNoAgentWordsAndAnEmptyOneIsAOneLineRow() {
        let rows = HomeModel.machines(model: model())[0].rows
        #expect(rows[0].subtitle == "2 workspaces")
        #expect(rows[0].children[0].subtitle == "2 tabs")
        #expect(rows[0].children[1].subtitle == nil, "one tab, its agent a coin")
        #expect(rows[1].subtitle == nil && rows[2].subtitle == nil, "no \"Codex working\", no \"Shell\"")
        #expect(rows[1].oneLine(twoLines: true) && rows[1].oneLine(twoLines: false))
        #expect(!rows[0].oneLine(twoLines: true) && rows[0].oneLine(twoLines: false))
    }

    // MARK: Headers

    /// A machine's header says after its name, on the same line, its runtime and its state (offline, upgrade
    /// needed); no footer under its rows says it any more.
    @Test func theHeaderSaysTheMachinesState() {
        let ok = HomeModel.machines(model: model())[0]
        #expect(ok.state == nil && ok.words == nil && ok.footer == nil)
        let offline = HomeModel.machines(model: model(machineReachable: false))[0]
        #expect(offline.state == "Offline" && offline.words == "Offline" && offline.footer == nil)
        let upgrade = HomeModel.machines(model: model(upgrade: true))[0]
        #expect(upgrade.state == "Upgrade needed" && upgrade.footer == nil)
        let runtime = HomeSection(id: "m#r", title: "machine-a", rows: [], machineId: "m1", detail: "herdr · default", state: "Offline")
        #expect(runtime.words == "herdr · default · Offline")
        #expect(HomeModel.headerState(SidebarRow(id: "m", kind: .machine, title: "a", reachable: false), known: false) == nil,
                "not known to the connection yet: not offline")
    }

    // MARK: All

    /// All is the Mac's All without its agents: the projects on several machines, then every machine.
    @Test func allIsProjectsThenMachinesWithoutAgents() {
        let m = model(shared: true)
        let all = HomeModel.sections(.all, model: m)
        #expect(all.map(\.title) == ["Projects", "machine-a"])
        #expect(all == HomeModel.sections(.projects, model: m) + HomeModel.sections(.machines, model: m))
        #expect(!all.flatMap(\.rows).contains { $0.icon == "agent" }, "no agent rows")
        #expect(HomeModel.sections(.all, model: model()).map(\.title) == ["machine-a"], "no project on several machines: no Projects")
    }

    // MARK: Tabs and chips

    /// The first launch opens All; a later one the tab the user was in.
    @Test func allOpensFirstThenTheTabTheUserWasIn() {
        let storage = MemoryStorage()
        #expect(PhoneNavigation(storage: storage).tab == .all)
        PhoneNavigation(storage: storage).tab = .machines
        #expect(PhoneNavigation(storage: storage).tab == .machines)
        #expect(PhoneNavigation(storage: MemoryStorage()).barTabs(grouped: true, groups: []).first == .all)
    }

    /// The iPad's chips: the Mac filter bar's filters in its order, Projects only while grouped, a chip per group;
    /// a chip tapped lists it, and the chip of what is listed is the shown one.
    @Test func theChipsAndTheirOrder() {
        #expect(PhoneNavigation.chips(grouped: true, groups: ["g1", "g2"]) ==
                [.all, .recent, .needsYou, .projects, .machines, .group("g1"), .group("g2")])
        #expect(PhoneNavigation.chips(grouped: false, groups: []) == [.all, .recent, .needsYou, .machines])
        let nav = PhoneNavigation(storage: MemoryStorage())
        func shown() -> HomeChip { nav.chip(grouped: true, groups: ["g1", "g2"], group: nav.group) }
        #expect(shown() == .all)
        nav.choose(.recent)
        #expect(nav.tab == .needsYou && nav.needs == .recent && shown() == .recent)
        nav.choose(.needsYou)
        #expect(nav.tab == .needsYou && nav.needs == .needsYou && shown() == .needsYou)
        nav.choose(.group("g2"))
        #expect(nav.tab == .groups && nav.group == "g2" && shown() == .group("g2"))
        nav.choose(.projects)
        #expect(shown() == .projects)
        #expect(nav.chip(grouped: false, groups: [], group: nil) == .all, "Projects not grouped: not in the bar, All")
        nav.groupPickerOpen = true
        nav.choose(.machines)
        #expect(shown() == .machines && !nav.groupPickerOpen, "the tab columns go down")
    }

    // MARK: Foot

    /// The foot's usage lines are the providers the Mac's footer meters show (only while all is well), each with
    /// its two shortest windows and the lead figure; its one age is the oldest shown reading.
    @Test func theFootsProvidersAndItsOneReadingAge() {
        let now = Date(timeIntervalSinceReferenceDate: 800_000_000)
        let early = now.addingTimeInterval(-720), late = now.addingTimeInterval(-60)
        let claude = ProviderUsageInfo(machineId: "m1", agentKind: "claude", windows: [
            RateLimitWindowInfo(window: "seven_day", usedPercent: 63, resetsAt: now.addingTimeInterval(86_400), period: 604_800),
            RateLimitWindowInfo(window: "five_hour", usedPercent: 42, resetsAt: now.addingTimeInterval(3_600), period: 18_000),
            RateLimitWindowInfo(window: "1440m", usedPercent: 10)], observedAt: late)
        let codex = ProviderUsageInfo(machineId: "m1", agentKind: "codex", windows: [
            RateLimitWindowInfo(window: "300m", usedPercent: 86, resetsAt: now.addingTimeInterval(-10)),
            RateLimitWindowInfo(window: "10080m", usedPercent: 31, resetsAt: now.addingTimeInterval(86_400))], observedAt: early)
        let lines = HomeUsage.lines([claude, codex], slot: .meters, now: now)
        #expect(lines.map(\.kind) == ["claude", "codex"])
        #expect(lines[0].bars.map(\.window) == ["five_hour", "1440m"], "the two shortest windows")
        #expect(lines[0].figure == 42 && lines[0].level == .normal && lines[0].bars[0].elapsed != nil)
        #expect(lines[1].bars[0].reset && lines[1].bars[0].elapsed == nil, "a window whose reset passed reads empty, no mark")
        #expect(lines[1].figure == 31, "the lead is the window nearest its limit that has not reset")
        #expect(HomeUsage.readAt([claude, codex], slot: .meters) == early, "the oldest shown reading")
        for slot in [UsageSlot.ring, .hidden] {
            #expect(HomeUsage.lines([claude], slot: slot, now: now).isEmpty && HomeUsage.readAt([claude], slot: slot) == nil, "\(slot)")
        }
        let hot = ProviderUsageInfo(machineId: "m1", agentKind: "codex", windows: [RateLimitWindowInfo(window: "300m", usedPercent: 86)])
        let h = HomeUsage.lines([hot], slot: .meters, now: now).first
        #expect(h?.figure == 86 && h?.level == .attention, "from 80 %: the warning")
    }
}
