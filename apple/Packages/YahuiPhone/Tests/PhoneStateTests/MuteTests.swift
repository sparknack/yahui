import AppState
import Foundation
import Testing
@testable import PhoneState

// Muting a pane or a tab on iPhone and in the iPad's sidebar: the pane menu's and the pane switcher's
// commands, what a pane's tile and capsule draw, Home's lines and the Needs you list.

@MainActor @Suite struct MuteTests {
    /// machine-a (m1): yahui (w1) with the tabs chat (t1: p1, Claude waiting) and work (t2: p2a, Codex waiting;
    /// p2b, Pi working). `mutedTerminals`: muted by their own flag; `mutedTabs`: muted tabs; each terminal's
    /// `alertsMuted` as the client library computes it (its own flag, or a muted tab shows it).
    func model(_ client: MuteClient? = nil, statuses: [String: String] = [:], mutedTerminals: Set<String> = [],
               mutedTabs: Set<String> = [], capabilities: [String] = ["terminal.mute", "tab.mute", "pane.close"],
               reachable: Bool = true) -> AppModel {
        let status = ["x1": "blocked", "x2a": "blocked", "x2b": "working"].merging(statuses) { $1 }
        let kinds = ["x1": "claude", "x2a": "codex", "x2b": "pi"]
        let tabOf = ["x1": "t1", "x2a": "t2", "x2b": "t2"], paneOf = ["x1": "p1", "x2a": "p2a", "x2b": "p2b"]
        let terminals = ["x1", "x2a", "x2b"].map { x in
            TerminalInfo(id: x, runtimeId: "r1", agentKind: kinds[x], status: status[x], paneIds: [paneOf[x]!], workspaceId: "w1",
                         muted: mutedTerminals.contains(x), alertsMuted: mutedTerminals.contains(x) || mutedTabs.contains(tabOf[x]!))
        }
        let c = CatalogSnapshot(
            machineId: "m1", runtimes: [RuntimeInfo(id: "r1", backend: "herdr", capabilities: capabilities)],
            workspaces: [WorkspaceInfo(id: "w1", runtimeId: "r1", label: "yahui", tabIds: ["t1", "t2"])],
            tabs: [TabInfo(id: "t1", workspaceId: "w1", runtimeId: "r1", label: "chat", paneIds: ["p1"], muted: mutedTabs.contains("t1")),
                   TabInfo(id: "t2", workspaceId: "w1", runtimeId: "r1", label: "work", paneIds: ["p2a", "p2b"], muted: mutedTabs.contains("t2"))],
            panes: [PaneInfo(id: "p1", runtimeId: "r1", workspaceId: "w1", tabId: "t1", content: .terminal("x1")),
                    PaneInfo(id: "p2a", runtimeId: "r1", workspaceId: "w1", tabId: "t2", content: .terminal("x2a")),
                    PaneInfo(id: "p2b", runtimeId: "r1", workspaceId: "w1", tabId: "t2", content: .terminal("x2b"))],
            terminals: terminals)
        let tree = SidebarTree(
            machines: [SidebarRow(id: "machine:m1", kind: .machine, title: "machine-a", machineId: "m1", children: [
                SidebarRow(id: "ws:w1", kind: .workspace, title: "yahui", machineId: "m1", runtimeId: "r1", workspaceId: "w1")])],
            // As the library projects them: a muted agent's row has no status.
            agents: ["x1", "x2a", "x2b"].map { x in
                let muted = mutedTerminals.contains(x) || mutedTabs.contains(tabOf[x]!)
                return SidebarRow(id: "agent:\(x)", kind: .agent, title: kinds[x]!, machineId: "m1", runtimeId: "r1", terminalId: x,
                                  status: muted ? nil : status[x].map { SidebarRowStatus(state: $0, attention: $0 == "blocked", terminalId: x) },
                                  muted: muted)
            },
            agentGroups: [SidebarAgentGroupRow(kind: .active, agents: ["agent:x1", "agent:x2a", "agent:x2b"])])
        let client = client ?? MuteClient()
        client.catalog = c
        client.tree = tree
        client.reachable = reachable
        let m = AppModel(storage: MemoryStorage())
        m.attach(client)
        m.flushNow()
        return m
    }

    /// The pane menu's Mute Pane and Mute Tab name what they do now, with the bell symbols: a pane muted only by
    /// its tab says Mute Pane (it sets its own flag); a source without the commands leaves them out, a machine
    /// not reachable shows them disabled with the reason.
    @Test func paneMenuNamesWhatItDoesNow() {
        let plain = model()
        let pane = PaneCommands.mutePane(plain, "m1", "p1"), tab = PaneCommands.muteTab(plain, "m1", "t1")
        #expect([pane.id, pane.title, pane.icon] == ["mutePane", "Mute Pane", "bell.slash"])
        #expect([tab.id, tab.title, tab.icon] == ["muteTab", "Mute Tab", "bell.slash"])
        #expect(pane.availability.isEnabled && tab.availability.isEnabled && !pane.destructive && !tab.destructive)

        let own = model(mutedTerminals: ["x1"])
        #expect([PaneCommands.mutePane(own, "m1", "p1").title, PaneCommands.mutePane(own, "m1", "p1").icon] == ["Unmute Pane", "bell"])
        #expect(PaneCommands.muteTab(own, "m1", "t1").title == "Mute Tab")
        let byTab = model(mutedTabs: ["t1"])
        #expect(PaneCommands.mutePane(byTab, "m1", "p1").title == "Mute Pane", "muted by its tab only")
        #expect([PaneCommands.muteTab(byTab, "m1", "t1").title, PaneCommands.muteTab(byTab, "m1", "t1").icon] == ["Unmute Tab", "bell"])

        let none = model(capabilities: ["pane.close"])
        #expect(PaneCommands.mutePane(none, "m1", "p1").availability.isHidden && PaneCommands.muteTab(none, "m1", "t1").availability.isHidden)
        let offline = model(reachable: false)
        for c in [PaneCommands.mutePane(offline, "m1", "p1"), PaneCommands.muteTab(offline, "m1", "t1")] {
            #expect(!c.availability.isEnabled && c.availability.reason != nil, "\(c.id)")
        }
    }

    /// Each sends its command with the flag its title names: Mute sets it, Unmute clears it.
    @Test func paneMenuSendsTheFlagItsTitleNames() async {
        let c1 = MuteClient()
        let plain = model(c1)
        PaneCommands.mutePane(plain, "m1", "p1").run()
        PaneCommands.muteTab(plain, "m1", "t2").run()
        let sent = await c1.submitted(2)
        #expect(sent["terminal.mute"]?["terminal_id"] as? String == "x1" && sent["terminal.mute"]?["muted"] as? Bool == true)
        #expect(sent["tab.mute"]?["tab_id"] as? String == "t2" && sent["tab.mute"]?["muted"] as? Bool == true)

        let c2 = MuteClient()
        let muted = model(c2, mutedTerminals: ["x1"], mutedTabs: ["t2"])
        PaneCommands.mutePane(muted, "m1", "p1").run()
        PaneCommands.muteTab(muted, "m1", "t2").run()
        let back = await c2.submitted(2)
        #expect(back["terminal.mute"]?["muted"] as? Bool == false && back["tab.mute"]?["muted"] as? Bool == false)
    }

    /// The pane switcher's long-press menu: Mute Pane before Close Pane, on any pane of the tab; left out where
    /// the source has no `terminal.mute`.
    @Test func switcherMenuOffersMutePane() {
        let all = model(capabilities: ["pane.split", "pane.rename", "pane.close", "terminal.mute"])
        #expect(PaneCommands.switcherMenu(all, "m1", "p2b").map(\.id) == ["splitRight", "splitDown", "renamePane", "mutePane", "closePane"])
        #expect(PaneCommands.switcherMenu(model(mutedTerminals: ["x2b"]), "m1", "p2b").map(\.title) == ["Unmute Pane", "Close Pane"])
        #expect(PaneCommands.switcherMenu(model(capabilities: ["pane.close"]), "m1", "p2b").map(\.id) == ["closePane"])
    }

    /// A muted pane's tile and capsule keep its words and have no attention: the muted glyph in the dot's place,
    /// by its own flag or by its tab's; a pane of another tab is not muted by that tab.
    @Test func aMutedTileKeepsItsWordsAndHasNoAttention() {
        let plain = PaneFacts(model: model(), machineId: "m1", paneId: "p1")
        #expect(plain.attention && !plain.muted && plain.status == "Claude · needs you")
        for m in [model(mutedTerminals: ["x1"]), model(mutedTabs: ["t1"])] {
            let f = PaneFacts(model: m, machineId: "m1", paneId: "p1")
            #expect(!f.attention && f.muted)
            #expect(f.status == plain.status && f.title == plain.title, "its words kept")
        }
        let tab2 = model(mutedTabs: ["t2"])
        #expect(["p2a", "p2b"].allSatisfy { PaneFacts(model: tab2, machineId: "m1", paneId: $0).muted })
        let p1 = PaneFacts(model: tab2, machineId: "m1", paneId: "p1")
        #expect(p1.attention && !p1.muted, "another tab's pane")
    }

    /// Home's line 2 (a workspace's, a project's) says nothing of its agents, muted or not: they are its coins.
    @Test func homeLinesSayNoAgentsMutedOrNot() {
        func line(_ m: AppModel) -> String? { HomeModel.machines(model: m).first?.rows.first?.subtitle }
        #expect(line(model()) == "2 tabs")
        #expect(line(model(mutedTerminals: ["x1"])) == "2 tabs")
        #expect(line(model(mutedTerminals: ["x1"], mutedTabs: ["t2"])) == "2 tabs")
    }

    /// A Needs-you row's long-press menu offers Mute Pane, then Close Pane (no swipe: it is not destructive), enabled
    /// on its agent's pane; once the catalog carries the mute the row stays in its group without its waiting words, its
    /// muted glyph instead, and the tab's badge drops, while the other agents still wait.
    @Test func aMutedPaneStopsWaitingInNeedsYou() {
        func rows(_ m: AppModel) -> [String] { HomeModel.needsYou(model: m).flatMap(\.rows).map(\.id) }
        func waiting(_ m: AppModel) -> [String] { HomeModel.needsYou(model: m).flatMap(\.rows).filter { $0.waits != nil }.map(\.id) }
        let plain = model()
        #expect(rows(plain) == ["needs/agent:x1", "needs/agent:x2a", "needs/agent:x2b"])
        #expect(waiting(plain) == ["needs/agent:x1", "needs/agent:x2a"])
        let row = HomeModel.needsYou(model: plain)[0].rows[0]
        let menu = HomeActions.menu(for: row, sidebar: nil, agentPane: "p1")
        #expect(menu == .agent(rowId: "agent:x1", machineId: "m1", paneId: "p1"))
        #expect(HomeActions.agentCommands == [.toggleMutePane, .closePane])
        #expect(plain.canMutePane("m1", "p1").isEnabled)
        #expect(HomeActions.swipes(menu, close: .enabled, remove: .enabled, sidebar: false).isEmpty)
        #expect(HomeActions.swipes(menu, close: .enabled, remove: .enabled, sidebar: true).isEmpty)

        let muted = model(mutedTerminals: ["x1"])
        #expect(waiting(muted) == ["needs/agent:x2a"])
        #expect(HomeModel.needsYou(model: muted).flatMap(\.rows).first { $0.id == "needs/agent:x1" }?.muted == true, "still listed, muted")
        #expect(NeedsYou.count(model: muted) == 1, "the badge drops")
        #expect(waiting(model(mutedTabs: ["t2"])) == ["needs/agent:x1"], "the muted tab's agents stop waiting, the other tab's waits")
    }

    /// The Needs you tab says its badge's number after its name, as VoiceOver reads it: it drops with a mute, and
    /// nothing is said while no agent waits.
    @Test func theNeedsYouTabSaysItsBadge() {
        func said(_ m: AppModel) -> String? { HomeModel.needsYouValue(NeedsYou.count(model: m)) }
        #expect(said(model()) == "2 waiting")
        #expect(said(model(mutedTerminals: ["x1"])) == "1 waiting", "a muted pane's agent is not counted")
        #expect(said(model(mutedTerminals: ["x1"], mutedTabs: ["t2"])) == nil, "none waits")
    }
}

/// One machine (m1) whose catalog and projection a test sets; records the commands submitted.
final class MuteClient: ClientAPI, @unchecked Sendable {
    var catalog: CatalogSnapshot?
    var tree = SidebarTree()
    var reachable = true
    private let lock = NSLock()
    private var log: [(kind: String, input: [String: Any])] = []

    func signals() -> AsyncStream<ClientSignal> { AsyncStream { _ in } }
    func hubs() -> [HubInfo] { [HubInfo(index: 0, gatewayId: "g1", connected: true)] }
    func machines() -> [MachineInfo] { [MachineInfo(id: "m1", label: "machine-a", reachable: reachable)] }
    func discoverySettled() -> Bool { true }
    func catalog(machineId: String) -> CatalogSnapshot? { machineId == "m1" ? catalog : nil }
    func watchCatalog(machineId: String) {}
    func unwatchCatalog(machineId: String) {}
    func sidebar(preferences: SidebarPreferences) -> SidebarTree { tree }
    func submit(machineId: String, kind: String, inputJSON: String, runtimeId: String?, timeoutMs: UInt32) async throws -> SubmitOutcome {
        let input = (try? JSONSerialization.jsonObject(with: Data(inputJSON.utf8))) as? [String: Any] ?? [:]
        lock.withLock { log.append((kind, input)) }
        return SubmitOutcome(commandId: "c", status: .accepted)
    }
    func worktrees(machineId: String, runtimeId: String, workspaceId: String) async throws -> [WorktreeEntry] { [] }
    func command(machineId: String, commandId: String) async throws -> CommandRecordInfo { CommandRecordInfo(id: commandId, kind: "", state: .dispatching) }
    func openView(machineId: String, tabId: String, cols: UInt16, rows: UInt16, theme: TerminalThemeValue, terminals: [String: TerminalCells]) async throws -> any TerminalViewHandle {
        throw ViewInputError.other("none")
    }
    func openTerminalView(machineId: String, terminalId: String, cols: UInt16, rows: UInt16, theme: TerminalThemeValue) async throws -> any TerminalViewHandle {
        throw ViewInputError.other("none")
    }
    func shutdown() {}

    /// The inputs of the commands submitted by kind, once `n` have been (at most 2 s).
    func submitted(_ n: Int) async -> [String: [String: Any]] {
        for _ in 0..<200 {
            if lock.withLock({ log.count }) >= n { break }
            try? await Task.sleep(for: .milliseconds(10))
        }
        return lock.withLock { Dictionary(log.map { ($0.kind, $0.input) }, uniquingKeysWith: { a, _ in a }) }
    }
}
